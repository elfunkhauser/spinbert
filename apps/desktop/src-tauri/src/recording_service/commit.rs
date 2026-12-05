use super::*;
use crate::storage::events;

pub(super) struct CommitTask {
    pub(super) task: tokio::task::JoinHandle<Result<CommittedPosition, StoreError>>,
    pub(super) batch: SampleBatch,
    pub(super) sources: Vec<(String, serde_json::Value)>,
    attempt: usize,
    pub(super) budget_through_ms: u64,
}
fn source_description(key: &SourceKey) -> serde_json::Value {
    serde_json::json!({
        "device": key.id.device_id,
        "channel": format!("{:?}", key.id.channel),
        "generation": key.generation.to_string()
    })
}
pub(super) fn prepared(
    c: &Capture,
    end: Option<i64>,
    start_utc_ms: Option<i64>,
) -> (SampleBatch, Vec<(String, serde_json::Value)>) {
    let snapshot = c.recording().snapshot();
    let events = c
        .events()
        .iter()
        .map(|(sequence, event)| {
            let (elapsed_ms, payload) = match event {
                CaptureEvent::WorkoutBinding { at_ms, binding } => (
                    at_ms.saturating_sub(c.start_ms()),
                    events::workout_binding_events::payload(binding),
                ),
                CaptureEvent::Workout {
                    at_ms,
                    execution_id,
                    fact,
                } => (
                    at_ms.saturating_sub(c.start_ms()),
                    events::workout_events::payload(execution_id, fact, c.start_ms()),
                ),
                CaptureEvent::TrainerBaseline {
                    at_ms,
                    device_id,
                    snapshot,
                    ready,
                } => (
                    at_ms.saturating_sub(c.start_ms()),
                    events::trainer_baseline_events::payload(device_id, *snapshot, *ready),
                ),
                CaptureEvent::TrainerRequest {
                    at_ms,
                    device_id,
                    generation,
                    command,
                } => (
                    at_ms.saturating_sub(c.start_ms()),
                    events::trainer_request_events::payload(device_id, *generation, *command),
                ),
                CaptureEvent::Timer(e) => (
                    e.snapshot.elapsed_ms,
                    serde_json::json!({
                        "version": 1, "kind": "timer", "action": crate::storage::TimerAction(e.kind),
                        "state": state_name(e.snapshot.state).unwrap_or("idle")
                    }),
                ),
                CaptureEvent::DistanceMethod { at_ms, method } => (
                    at_ms.saturating_sub(c.start_ms()),
                    serde_json::json!({ "version": 1, "kind": "source", "metric": "Distance",
                        "distanceMethod": crate::storage::history::DistanceMethod::from(*method) }),
                ),
                CaptureEvent::Source(e) => (
                    e.at_ms.saturating_sub(c.start_ms()),
                    serde_json::json!({
                        "version": 1, "kind": "source", "metric": format!("{:?}", e.metric),
                        "previous": e.previous.as_ref().map(source_description),
                        "next": e.next.as_ref().map(source_description),
                        "reason": format!("{:?}", e.reason)
                    }),
                ),
            };
            StoredEvent {
                sequence: *sequence,
                elapsed_ms,
                payload,
            }
        })
        .collect();
    let finalizing = snapshot.state == RecordingState::Finishing;
    let batch = SampleBatch {
        start_utc_ms,
        samples: c.samples().iter().cloned().collect(),
        events,
        elapsed_ms: snapshot.elapsed_ms,
        active_ms: snapshot.active_ms,
        state: if finalizing {
            RecordingState::Completed
        } else {
            snapshot.state
        },
        end_utc_ms: if finalizing { end } else { None },
    };
    let sources = c
        .source_ids()
        .iter()
        .map(|(key, id)| {
            let mut description = source_description(key);
            description["version"] = 1.into();
            (id.clone(), description)
        })
        .collect();
    (batch, sources)
}
pub(super) fn launch(
    store: Arc<ActivityStore>,
    id: String,
    batch: SampleBatch,
    sources: Vec<(String, serde_json::Value)>,
    budget_through_ms: u64,
    attempt: usize,
) -> CommitTask {
    let saved_batch = batch.clone();
    let saved_sources = sources.clone();
    let task = tokio::spawn(async move {
        if attempt > 0 {
            let delay = [250, 500, 1000][attempt - 1];
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        for (source, metadata) in sources {
            store.source_metadata(id.clone(), source, metadata).await?;
        }
        store.append(id, batch).await
    });
    CommitTask {
        task,
        batch: saved_batch,
        sources: saved_sources,
        budget_through_ms,
        attempt,
    }
}

impl Actor {
    pub(super) async fn poll_commit(&mut self, mut now: u64) -> (u64, bool) {
        let mut storage_failed = false;
        if let Some(mut completed) = self.flight.take_if(|f| f.task.is_finished()) {
            let (result, _) = self.complete_task(&mut completed.task, &mut now).await;
            match result {
                Ok(position) => {
                    let final_ack = position.state == "completed";
                    if self
                        .capture
                        .acknowledge(
                            &position.activity_id,
                            position.sample_sequence,
                            position.event_sequence,
                            position.elapsed_ms,
                            completed.budget_through_ms,
                            final_ack,
                        )
                        .is_err()
                    {
                        self.error = Some((
                            ErrorKind::Storage,
                            "Recording commit acknowledgement was inconsistent.".into(),
                        ));
                        self.blocked = true;
                        storage_failed = true;
                    } else {
                        if completed.batch.start_utc_ms.is_some() {
                            self.start_utc_patch = None;
                        }
                        self.last_commit = now;
                        if self.capture.recording().state() != RecordingState::Interrupted {
                            self.error = None;
                        }
                    }
                    if final_ack || position.state == "interrupted" {
                        let snapshot = self.projected();
                        publish_status(&self.status, snapshot.clone());
                        let saved = self.capture.recording().state() == RecordingState::Completed
                            && self.error.is_none();
                        let interrupted_saved = self.capture.recording().state()
                            == RecordingState::Interrupted
                            && self.capture.samples().is_empty()
                            && self.capture.events().is_empty()
                            && !self.blocked;
                        let result = if saved || interrupted_saved {
                            Ok(snapshot)
                        } else {
                            Err(self
                                .error
                                .as_ref()
                                .map(|(_, message)| message.clone())
                                .unwrap_or_else(|| "Finalization not acknowledged.".into()))
                        };
                        for reply in self.finish_replies.drain(..) {
                            let _ = reply.send(result.clone());
                        }
                    }
                }
                Err(e) => {
                    let message = format!("Recording unsaved: {e:?}. Confirmed data is retained.");
                    self.error = Some((ErrorKind::Storage, message.clone()));
                    if e == StoreError::Busy && completed.attempt < 3 {
                        self.flight = Some(launch(
                            self.store
                                .as_ref()
                                .expect("in-flight batch has a writer")
                                .clone(),
                            self.capture.recording().snapshot().activity_id.unwrap(),
                            completed.batch,
                            completed.sources,
                            completed.budget_through_ms,
                            completed.attempt + 1,
                        ));
                    } else {
                        self.blocked = true;
                        storage_failed = true;
                        let snapshot = self.projected();
                        publish_status(&self.status, snapshot);
                        for reply in self.finish_replies.drain(..) {
                            let _ = reply.send(Err(message.clone()));
                        }
                    }
                }
            }
        }
        (now, storage_failed)
    }

    pub(super) fn checkpoint_for_commit(&mut self, now: u64) -> Option<String> {
        if self.wake.sleeping() || self.flight.is_some() || self.blocked || self.discard_pending() {
            return None;
        }
        let due = match self.capture.recording().state() {
            RecordingState::Recording | RecordingState::Paused => {
                now.saturating_sub(self.last_commit) >= 1000
            }
            RecordingState::Finishing => true,
            RecordingState::Interrupted => {
                !self.capture.samples().is_empty() || !self.capture.events().is_empty()
            }
            RecordingState::Idle | RecordingState::Completed => false,
        };
        let id = due
            .then(|| self.capture.recording().snapshot().activity_id)
            .flatten()?;
        if self.capture.checkpoint(self.capture.now_ms()).is_err() {
            let _ = self.capture.interrupt(now);
            self.error = Some((
                ErrorKind::Internal,
                "Recording interrupted while sealing a checkpoint.".into(),
            ));
        }
        Some(id)
    }

    pub(super) fn launch_commit(&mut self, id: String) {
        let (batch, sources) = prepared(&self.capture, self.finish_utc, self.start_utc_patch);
        self.flight = Some(launch(
            self.store.as_ref().expect("recording has a writer").clone(),
            id,
            batch,
            sources,
            self.capture.budget_elapsed_ms(),
            0,
        ));
    }
}
