//! Resolve relative targets serially in the existing recording owner.
use super::*;
use crate::control_dispatch::Revision;
use training_core::{ftms::procedure::ControlError, input::PowerNudge};

pub(super) struct NudgeRequest {
    nudge: PowerNudge,
    seen_target: Option<i16>,
    generation: u64,
    revision: Revision,
    at_ms: u64,
    reply: oneshot::Sender<Result<ControlStatus, ControlError>>,
}
impl NudgeRequest {
    pub(super) fn resolve(self, input: &Shared) -> Option<control::Request> {
        let command = input
            .control
            .lock()
            .map_err(|_| ControlError::Unavailable)
            .and_then(|control| self.nudge.target(&control.snapshot(), self.seen_target));
        match command {
            Ok(command) => Some(control::Request {
                expected_target: None,
                intent: control::Intent {
                    command,
                    generation: self.generation,
                    revision: self.revision,
                },
                at_ms: self.at_ms,
                reply: Some(self.reply),
            }),
            Err(error) => {
                let _ = self.reply.send(Err(error));
                None
            }
        }
    }
}
impl RecordingService {
    pub async fn nudge_power(
        &self,
        generation: u64,
        nudge: PowerNudge,
        seen_target: Option<i16>,
        revision: Revision,
    ) -> Result<ControlStatus, ControlError> {
        let result = {
            let control = self
                .input
                .control
                .lock()
                .map_err(|_| ControlError::Unavailable)?;
            control.ensure_generation(generation)?;
            if self.input.exiting.load(Ordering::SeqCst) {
                return Err(ControlError::Busy);
            }
            if self.input.fence.edit_revision() != Some(revision) {
                return Err(ControlError::Busy);
            }
            let (reply, result) = oneshot::channel();
            self.tx
                .try_send(Command::Nudge(NudgeRequest {
                    nudge,
                    seen_target,
                    generation,
                    revision,
                    at_ms: self.origin.elapsed_ms(),
                    reply,
                }))
                .map_err(|_| ControlError::Unavailable)?;
            result
        };
        result.await.map_err(|_| ControlError::Unavailable)?
    }
}
