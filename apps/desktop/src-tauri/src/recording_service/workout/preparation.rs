use super::*;
use futures::FutureExt;

fn check_test_control(context: &PreparedContext, input: &Shared) -> Result<(), &'static str> {
    if crate::storage::workouts::twenty_minute_block(context.plan()).is_some()
        && (context.mode() == ExecutionMode::Erg
            || input
                .control
                .lock()
                .map_err(|_| "Trainer control unavailable.")?
                .snapshot()
                .erg_stop_required)
    {
        return Err("Stop ERG before starting the self-paced 20-minute test.");
    }
    Ok(())
}

impl Owner {
    pub(in crate::recording_service) fn start(
        &mut self,
        request: Request,
        store: Option<&Arc<ActivityStore>>,
        capture: &Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
    ) {
        let Request::Start {
            context,
            association,
            revision,
            at_ms,
            reply,
        } = request
        else {
            unreachable!()
        };
        let check = (|| {
            if reply.is_closed()
                || self.busy()
                || at_ms > now
                || !wake.accepts(at_ms)
                || input.exiting.load(Ordering::SeqCst)
                || input.fence.revision() != Some(revision)
            {
                return Err("Workout start is no longer available. Retry when ready.");
            }
            if self.snapshot().is_some_and(|snapshot|snapshot.cursor.execution_id()==context.execution_id())
                || capture.events().iter().any(|(_,event)|matches!(event,CaptureEvent::Workout {execution_id,fact:ExecutionFact::Started {..},..} if execution_id==context.execution_id())) {
                return Err("This execution has already started. Prepare a new execution ID.");
            }
            let snapshot = capture.recording().snapshot();
            match association {
                ActivityAssociation::Create { .. } => {
                    if !capture.samples().is_empty()
                        || !capture.events().is_empty()
                        || capture
                            .recording()
                            .validate_start(context.activity_id(), now)
                            .is_err()
                    {
                        return Err("Finish saving the current ride before starting this workout.");
                    }
                }
                ActivityAssociation::Existing => {
                    if snapshot.state != RecordingState::Recording
                        || snapshot.activity_id.as_deref() != Some(context.activity_id())
                    {
                        return Err("Resume the matching recording before starting this workout.");
                    }
                }
            }
            check_test_control(&context, input)?;
            if let Some(binding) = context.erg_preview() {
                let control = input
                    .control
                    .lock()
                    .map_err(|_| "Trainer control unavailable.")?;
                if !binding_ready(binding, &control) || input.fence.cleanup_pending() {
                    return Err(
                        "Connect the prepared trainer and acquire control before starting ERG.",
                    );
                }
            }
            Ok(store.ok_or("Recording storage unavailable.")?.clone())
        })();
        match check {
            Err(reason) => {
                let _ = reply.send(Err(reason.into()));
            }
            Ok(store) => {
                let activity_id = context.activity_id().into();
                self.phase = Phase::Preparing(Preparation {
                    task: tokio::spawn(async move {
                        store.commit_workout_context(*context, association).await
                    }),
                    activity_id,
                    association,
                    requested_at_ms: at_ms,
                    revision,
                    reply,
                    cancelled: false,
                });
            }
        }
    }
    pub(in crate::recording_service) fn poll_start(
        &mut self,
        capture: &mut Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
        start_utc_patch: &mut Option<i64>,
    ) -> Option<StartResult> {
        if !matches!(&self.phase,Phase::Preparing(pending) if pending.task.is_finished()) {
            return None;
        }
        let Phase::Preparing(pending) = std::mem::take(&mut self.phase) else {
            unreachable!()
        };
        let saved = pending
            .task
            .now_or_never()
            .and_then(Result::ok)
            .unwrap_or(Err(StoreError::Closed));
        let storage_failed = saved.is_err();
        let created =
            saved.is_ok() && matches!(pending.association, ActivityAssociation::Create { .. });
        if created {
            // Retire a cancelled reservation through the same capture/writer as ordinary Start.
            if let ActivityAssociation::Create { start_utc_ms } = pending.association {
                *start_utc_patch = i64::try_from(now.saturating_sub(pending.requested_at_ms))
                    .ok()
                    .and_then(|delay| start_utc_ms.checked_add(delay));
            }
            capture
                .start(pending.activity_id.clone(), now)
                .expect("validated activity reservation and monotonic actor clock");
        }
        let result: Result<ExecutionSnapshot, String> = (|| {
            let receipt =
                saved.map_err(|cause| format!("Workout context could not be saved: {cause:?}."))?;
            if pending.cancelled
                || pending.reply.is_closed()
                || !wake.accepts(pending.requested_at_ms)
                || input.fence.revision() != Some(pending.revision)
                || input.exiting.load(Ordering::SeqCst)
                || capture.recording().snapshot().state != RecordingState::Recording
                || capture.recording().snapshot().activity_id.as_deref()
                    != Some(pending.activity_id.as_str())
                || (created && start_utc_patch.is_none())
            {
                return Err(
                    "Workout start was cancelled before activation. No workout target was sent."
                        .into(),
                );
            }
            if created {
                input
                    .control
                    .lock()
                    .map_err(|_| "Trainer state at recording start is unavailable.")?
                    .capture_baseline(capture)
                    .map_err(|_| "Trainer state at recording start could not be retained.")?;
            }
            let context = receipt.into_context();
            check_test_control(&context, input)?;
            let (execution_id, plan, mode, binding) = context.into_execution();
            let ready = binding.as_ref().is_none_or(|binding| {
                input
                    .control
                    .lock()
                    .ok()
                    .is_some_and(|control| binding_ready(binding, &control))
            });
            if !ready || (binding.is_some() && input.fence.cleanup_pending()) {
                return Err(
                    "Prepared trainer ownership changed before activation. Start again when ready."
                        .into(),
                );
            }
            capture.track_workout_distance(true);
            let ramp = crate::storage::workouts::is_ramp_test(&plan.workout().header().id);
            let (mut execution, change) = Execution::start(
                plan,
                execution_id,
                mode,
                Progress {
                    now_ms: now,
                    sources: capture.selection(),
                    control_ready: ready,
                },
            )
            .map_err(|cause| format!("Workout could not start: {cause:?}."))?;
            if ramp {
                execution.enable_ramp_test();
            }
            let mut run = Run {
                execution,
                activity_id: pending.activity_id,
                recording_start_active_ms: capture.recording().snapshot().active_ms,
                binding,
                revision: pending.revision,
                pending_power: None,
                test_block_power: None,
            };
            if let Ok(mut control) = input.control.lock() {
                control.history.associate(capture, *start_utc_patch);
            }
            let applied = apply_change(&mut run, change, capture, input, now);
            self.phase = Phase::Active(Box::new(run));
            if let Err(reason) = applied {
                let _ = self.update(
                    capture,
                    input,
                    now,
                    WorkoutIntent::Pause(training_core::workout::PauseReason::ControlLoss),
                );
                return Err(reason);
            }
            self.snapshot()
                .ok_or_else(|| "Workout activation unavailable.".into())
        })();
        if result.is_err() && created {
            let _ = capture.interrupt(now);
        }
        Some(StartResult {
            created,
            storage_failed,
            reply: pending.reply,
            result,
        })
    }
}
