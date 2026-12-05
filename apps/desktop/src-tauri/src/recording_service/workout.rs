//! Workout state belongs to the existing recording actor, not another worker or clock.
use super::*;
use crate::{
    control_dispatch::Revision,
    storage::workout_contexts::{ActivityAssociation, CommittedContext},
    workout_context::{BoundErgPreview, PreparedContext},
};
use training_core::{
    ftms::procedure::{Command as TrainerCommand, ControlError, Outcome, State},
    workout::*,
};

mod execution;
mod preparation;
mod resume;
use execution::{apply_change, binding_ready};

type WorkoutReply = oneshot::Sender<Result<ExecutionSnapshot, String>>;
#[derive(Debug)]
pub enum WorkoutAction {
    Pause,
    Resume(CursorToken),
    Next(CursorToken),
    Stop,
}
pub(super) enum Request {
    Start {
        context: Box<PreparedContext>,
        association: ActivityAssociation,
        revision: Revision,
        at_ms: u64,
        reply: WorkoutReply,
    },
    Action {
        action: WorkoutAction,
        revision: Revision,
        at_ms: u64,
        reply: WorkoutReply,
    },
}
impl Request {
    pub(super) fn reject(self, reason: &str) {
        let reply = match self {
            Self::Start { reply, .. } | Self::Action { reply, .. } => reply,
        };
        let _ = reply.send(Err(reason.into()));
    }
}
impl Actor {
    pub(super) fn handle_workout_request(&mut self, request: Request, now: u64) {
        if self.discard_pending() {
            return request.reject("A ride discard is still pending.");
        }
        match request {
            request @ Request::Start { .. }
                if self.storage_busy() || self.restoring.is_some() || self.blocked =>
            {
                request.reject("Finish pending storage/lifecycle work before starting a workout.")
            }
            request @ Request::Start { .. } => self.workout.start(
                request,
                self.store.as_ref(),
                &self.capture,
                &self.input,
                &self.wake,
                now,
            ),
            request @ Request::Action {
                action: WorkoutAction::Resume(_),
                ..
            } if self.blocked => {
                request.reject("Save the pending recording data before resuming the workout.")
            }
            request @ Request::Action { .. } => {
                self.workout
                    .action(request, &mut self.capture, &self.input, &self.wake, now)
            }
        }
    }
}

impl RecordingService {
    pub fn workout_snapshot(&self) -> Option<ExecutionSnapshot> {
        self.input
            .workout
            .lock()
            .ok()
            .and_then(|published| published.as_ref().map(|(snapshot, _)| snapshot.clone()))
    }
    pub fn workout_status(&self) -> Option<crate::workout_status::WorkoutStatus> {
        self.input
            .workout
            .lock()
            .ok()
            .and_then(|published| published.as_ref().map(|(_, status)| status.clone()))
    }
    pub async fn start_workout(
        &self,
        context: PreparedContext,
        association: ActivityAssociation,
    ) -> Result<ExecutionSnapshot, String> {
        let result = {
            let _admission = self
                .input
                .control
                .lock()
                .map_err(|_| "Trainer control unavailable.")?;
            if self.input.exiting.load(Ordering::SeqCst) {
                return Err("The app is closing.".into());
            }
            let revision = self
                .input
                .fence
                .revision()
                .ok_or("Workout start unavailable during sleep.")?;
            let (reply, result) = oneshot::channel();
            self.send(Command::Workout(Request::Start {
                context: Box::new(context),
                association,
                revision,
                at_ms: self.origin.elapsed_ms(),
                reply,
            }))
            .map_err(|_| "Recording command queue unavailable.")?;
            result
        };
        result
            .await
            .map_err(|_| "Workout worker stopped.".to_string())?
    }
    pub async fn workout_action(&self, action: WorkoutAction) -> Result<ExecutionSnapshot, String> {
        let result = {
            let _admission = self
                .input
                .control
                .lock()
                .map_err(|_| "Trainer control unavailable.")?;
            let revision = self
                .input
                .fence
                .revision()
                .ok_or("Workout command unavailable during sleep.")?;
            let (reply, result) = oneshot::channel();
            self.send(Command::Workout(Request::Action {
                action,
                revision,
                at_ms: self.origin.elapsed_ms(),
                reply,
            }))
            .map_err(|_| "Recording command queue unavailable.")?;
            result
        };
        result
            .await
            .map_err(|_| "Workout worker stopped.".to_string())?
    }
}
struct Preparation {
    task: tokio::task::JoinHandle<Result<CommittedContext, StoreError>>,
    activity_id: String,
    association: ActivityAssociation,
    requested_at_ms: u64,
    revision: Revision,
    reply: WorkoutReply,
    cancelled: bool,
}
struct Run {
    execution: Execution,
    activity_id: String,
    recording_start_active_ms: u64,
    binding: Option<BoundErgPreview>,
    /// Keeps this workout's target requests tied to its original dispatch permit.
    revision: Revision,
    pending_power: Option<u32>,
    test_block_power: Option<training_core::analysis::TwentyMinutePower>,
}
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Preparing(Preparation),
    Active(Box<Run>),
    Resuming {
        run: Box<Run>,
        pending: Box<resume::Preparation>,
    },
}
pub(super) struct StartResult {
    pub created: bool,
    pub storage_failed: bool,
    pub reply: WorkoutReply,
    pub result: Result<ExecutionSnapshot, String>,
}
#[derive(Default)]
pub(super) struct Owner {
    phase: Phase,
}
impl Owner {
    pub(super) fn end_interrupted(&mut self, capture: &mut Capture, input: &Shared) {
        if matches!(self.phase, Phase::Active(_) | Phase::Resuming { .. }) && self.busy() {
            // The interruption event closes the recording. No further workout facts can be written.
            self.cancel_preparation();
            self.phase = Phase::Idle;
            capture.track_workout_distance(false);
            if let Ok(mut control) = input.control.lock() {
                control.cancel_workout_target();
            }
        }
    }

    pub(super) fn publish(&self, input: &Shared, recording_state: RecordingState) {
        if let Ok(mut visible) = input.workout.lock() {
            *visible = match &self.phase {
                Phase::Active(run) | Phase::Resuming { run, .. } => {
                    let snapshot = run.execution.snapshot();
                    let mut status = crate::workout_status::WorkoutStatus::project(
                        &snapshot,
                        run.execution.plan(),
                        &run.activity_id,
                        run.recording_start_active_ms,
                        recording_state,
                    );
                    status.test_block_average_watts = run
                        .test_block_power
                        .as_ref()
                        .and_then(|block| block.average_watts())
                        .map(|watts| watts.round() as u32);
                    Some((snapshot, status))
                }
                _ => None,
            };
        }
    }
    pub(super) fn preparing(&self) -> bool {
        matches!(self.phase, Phase::Preparing(_))
    }
    pub(super) fn busy(&self) -> bool {
        self.preparing()
            || self.snapshot().is_some_and(|s| {
                matches!(s.state, ExecutionState::Running | ExecutionState::Paused(_))
            })
    }
    pub(super) fn snapshot(&self) -> Option<ExecutionSnapshot> {
        match &self.phase {
            Phase::Active(run) | Phase::Resuming { run, .. } => Some(run.execution.snapshot()),
            _ => None,
        }
    }
    pub(super) fn ride_paused_snapshot(&self) -> Option<ExecutionSnapshot> {
        self.snapshot().filter(|snapshot| {
            matches!(snapshot.state, ExecutionState::Paused(reason) if reason.follows_ride())
        })
    }
    /// Returns whether this cancelled a pending resume initiated by the ride.
    pub(super) fn cancel_preparation(&mut self) -> bool {
        if let Phase::Preparing(pending) = &mut self.phase {
            pending.cancelled = true;
        }
        if matches!(self.phase, Phase::Resuming { .. }) {
            let Phase::Resuming { run, pending } = std::mem::take(&mut self.phase) else {
                unreachable!()
            };
            self.phase = Phase::Active(run);
            if let Some(reply) = pending.reply {
                let _ = reply.send(Err(
                    "Workout Resume preparation was cancelled. Resume explicitly when ready."
                        .into(),
                ));
            } else {
                return true;
            }
        }
        false
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        if let Phase::Preparing(pending) = &self.phase {
            pending.task.abort();
        }
    }
}
#[cfg(test)]
mod tests;
