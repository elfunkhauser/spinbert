//! Restore waits for existing trainer cleanup before submitting to the single writer.
use super::{ActivityStore, Actor, StoreError, control};
use crate::control_dispatch::DispatchFence;
use futures::FutureExt;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};
use tokio::sync::oneshot;
use training_core::ftms::procedure::{ControlError, PROCEDURE_TIMEOUT_MS, State};
use training_core::recording::RecordingState;

type Reply = oneshot::Sender<Result<PathBuf, String>>;
pub(super) struct Request {
    pub candidate: crate::storage::backup::RestoreCandidate,
    pub intent: control::Intent,
    pub requested_at_ms: u64,
    pub reply: Reply,
}
struct Stop {
    candidate: crate::storage::backup::RestoreCandidate,
    intent: control::Intent,
    requested_at_ms: u64,
}
enum Phase {
    Stopping(Stop),
    Writing(tokio::task::JoinHandle<Result<PathBuf, StoreError>>),
}
pub(super) struct RestoreTask {
    store: Arc<ActivityStore>,
    phase: Phase,
    recovered: usize,
    reply: Reply,
}
pub(super) struct Completed {
    pub result: Result<PathBuf, String>,
    pub recovered: usize,
    pub reply: Reply,
}
pub(super) enum Progress {
    Pending(RestoreTask),
    Finished(Completed),
}
impl RestoreTask {
    pub fn start(
        request: Request,
        store: Arc<ActivityStore>,
        control: &mut control::TrainerControl,
        fence: &DispatchFence,
        now_ms: u64,
        accepts: impl Fn(u64) -> bool,
    ) -> Option<Self> {
        let result = if request.requested_at_ms > now_ms || !accepts(request.requested_at_ms) {
            Err(ControlError::Unavailable)
        } else {
            control.lifecycle_stop(&request.intent, fence, now_ms)
        };
        if result.is_err() {
            let _ = request.reply.send(Err("Trainer Stop could not be requested. No data was replaced. Reconnect the trainer and retry.".into()));
            return None;
        }
        if request.reply.is_closed() {
            return None;
        }
        Some(Self {
            recovered: request.candidate.recovered,
            store,
            phase: Phase::Stopping(Stop {
                candidate: request.candidate,
                intent: request.intent,
                requested_at_ms: request.requested_at_ms,
            }),
            reply: request.reply,
        })
    }
    pub fn replacing(&self) -> bool {
        matches!(self.phase, Phase::Writing(_))
    }
    pub fn poll(
        self,
        control: Option<&mut control::TrainerControl>,
        fence: &DispatchFence,
        now_ms: u64,
        exiting: bool,
        accepts: impl Fn(u64) -> bool,
    ) -> Progress {
        let Self {
            store,
            phase,
            recovered,
            reply,
        } = self;
        let phase = match phase {
            Phase::Stopping(stop) => {
                let Some(control) = control else {
                    return Progress::Finished(Completed {
                        result: Err("Trainer control unavailable. No data was replaced.".into()),
                        recovered,
                        reply,
                    });
                };
                let snapshot = control.snapshot();
                let failure = if reply.is_closed()
                    || exiting
                    || !accepts(stop.requested_at_ms)
                    || fence.revision() != Some(stop.intent.revision)
                    || snapshot.generation != stop.intent.generation
                {
                    Some("Backup restore was cancelled before replacement. No data was replaced.")
                } else if now_ms.saturating_sub(stop.requested_at_ms) >= PROCEDURE_TIMEOUT_MS * 2 {
                    Some(
                        "Trainer cleanup or its saved history was not confirmed before the restore deadline. No data was replaced.",
                    )
                } else if control.quiescent() && control.history.blocked(now_ms) {
                    Some(
                        "Trainer command history could not be saved. No data was replaced. Retry after storage recovers.",
                    )
                } else if !control.quiescent()
                    && (matches!(snapshot.state, State::Uncertain(_) | State::Disconnected)
                        || !control.status().ready
                        || (snapshot.pending.is_none() && snapshot.queued.is_none()))
                {
                    Some(
                        "Trainer Stop remains unconfirmed. No data was replaced. Reconnect the trainer and retry.",
                    )
                } else {
                    None
                };
                if let Some(message) = failure {
                    return Progress::Finished(Completed {
                        result: Err(message.into()),
                        recovered,
                        reply,
                    });
                }
                if control.quiescent() && control.history.idle() {
                    // Replacing data cannot retain an actuator-ready connection.
                    control.interrupt();
                    let writer = store.clone();
                    Phase::Writing(tokio::spawn(
                        async move { writer.restore(stop.candidate).await },
                    ))
                } else {
                    Phase::Stopping(stop)
                }
            }
            Phase::Writing(task) if task.is_finished() => {
                let result = task.now_or_never().and_then(Result::ok)
                    .unwrap_or(Err(StoreError::Closed))
                    .map_err(|e| format!("Restore could not complete: {e:?}. Restart the app to inspect the authoritative saved data; any pre-restore copy is retained."));
                return Progress::Finished(Completed {
                    result,
                    recovered,
                    reply,
                });
            }
            Phase::Writing(task) => Phase::Writing(task),
        };
        Progress::Pending(Self {
            store,
            phase,
            recovered,
            reply,
        })
    }
    pub fn shutdown(self) {
        if let Phase::Writing(task) = self.phase {
            task.abort();
        }
        let _ = self.reply.send(Err("Recording worker stopped during restore. Restart to inspect the authoritative saved data and retained pre-restore copy.".into()));
    }
}

impl Actor {
    pub(super) fn handle_restore(&mut self, request: Request, now: u64) {
        let state = self.capture.recording().state();
        if self.restoring.is_some() {
            let _ = request.reply.send(Err(
                "A backup restore is still pending. Retry after it completes.".into(),
            ));
        } else if matches!(
            state,
            RecordingState::Recording | RecordingState::Paused | RecordingState::Finishing
        ) || self.has_unsaved()
            || self.storage_busy()
            || self.workout.busy()
            || !self.wheel_reads.is_empty()
            || !self.finish_replies.is_empty()
        {
            let _ = request.reply.send(Err(
                "Finish saving the current ride before restoring a backup.".into(),
            ));
        } else if request.reply.is_closed() {
            // No replacement has been admitted if the requester already left.
        } else if let Some(activity_store) = self.store.as_ref() {
            if let Ok(mut control) = self.input.control.lock() {
                self.restoring = RestoreTask::start(
                    request,
                    activity_store.clone(),
                    &mut control,
                    &self.input.fence,
                    now,
                    |at| self.wake.accepts(at) && !self.input.exiting.load(Ordering::SeqCst),
                );
            } else {
                let _ = request.reply.send(Err(
                    "Trainer control unavailable. No data was replaced.".into(),
                ));
            }
        } else {
            let _ = request
                .reply
                .send(Err("Local storage is unavailable.".into()));
        }
    }
}
