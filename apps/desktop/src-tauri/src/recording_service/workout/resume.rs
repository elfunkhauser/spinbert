use super::*;
use training_core::{capture::WorkoutDeviceBinding, workout::PauseReason};

type ResumeFailure = (PauseReason, String);

pub(super) struct ResumeRequest {
    pub(super) cursor: CursorToken,
    pub(super) revision: Option<Revision>,
    pub(super) requested_at_ms: u64,
    pub(super) reply: Option<WorkoutReply>,
}

pub(super) struct Preparation {
    cursor: CursorToken,
    binding: BoundErgPreview,
    revision: Revision,
    requested_at_ms: u64,
    event_sequence: u64,
    pub(super) reply: Option<WorkoutReply>,
}
impl Owner {
    pub(in crate::recording_service) fn resume_with_ride(
        &mut self,
        revision: Option<Revision>,
        requested_at_ms: u64,
        capture: &mut Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
    ) -> Result<(), String> {
        if let Some(snapshot) = self.ride_paused_snapshot() {
            self.prepare_resume(
                ResumeRequest {
                    cursor: snapshot.cursor,
                    revision,
                    requested_at_ms,
                    reply: None,
                },
                capture,
                input,
                wake,
                now,
            )?;
        }
        Ok(())
    }

    pub(super) fn prepare_resume(
        &mut self,
        request: ResumeRequest,
        capture: &mut Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
    ) -> Result<(), String> {
        let ResumeRequest {
            cursor,
            revision,
            requested_at_ms,
            reply,
        } = request;
        let input_failure = |message: &str| (PauseReason::InputFailure, message.to_owned());
        let control_failure = |message: &str| (PauseReason::ControlLoss, message.to_owned());
        let prepared: Result<_, ResumeFailure> = (|| {
            if reply.as_ref().is_some_and(WorkoutReply::is_closed)
                || requested_at_ms > now
                || !wake.accepts(requested_at_ms)
                || input.exiting.load(Ordering::SeqCst)
            {
                return Err(input_failure("Workout Resume is no longer current."));
            }
            let revision = revision
                .filter(|revision| input.fence.revision() == Some(*revision))
                .ok_or_else(|| control_failure("Workout Resume is no longer current."))?;
            let Phase::Active(run) = &self.phase else {
                return Err(input_failure(
                    "No paused workout is available, or Resume is already preparing.",
                ));
            };
            if capture.recording().snapshot().state != RecordingState::Recording {
                return Err(input_failure("Resume the recording before the workout."));
            }
            capture.advance(now).map_err(|_| {
                (
                    PauseReason::StorageFailure,
                    "Recording could not accept the Resume boundary.".into(),
                )
            })?;
            let candidate = if let Some(binding) = &run.binding {
                if input.fence.cleanup_pending() {
                    return Err(control_failure(
                        "Wait for trainer Stop confirmation before resuming ERG.",
                    ));
                }
                let control = input
                    .control
                    .lock()
                    .map_err(|_| control_failure("Trainer control unavailable."))?;
                let status = control.status();
                if !status.ready || status.snapshot.state != State::Owned {
                    return Err(control_failure(
                        "Connect the prepared trainer and acquire control before resuming ERG.",
                    ));
                }
                let candidate = if binding.matches(
                    control.device_id(),
                    status.snapshot.generation,
                    status.snapshot.capabilities,
                ) {
                    binding.clone()
                } else {
                    binding
                        .reconnected(control.device_id(), status.snapshot.generation, status.snapshot.capabilities)
                        .ok_or_else(|| {
                            control_failure("The prepared trainer or power limits changed. Review a new preflight before resuming ERG.")
                        })?
                };
                if !binding_ready(&candidate, &control) {
                    return Err(control_failure(
                        "Connect the prepared trainer and acquire control before resuming ERG.",
                    ));
                }
                (candidate.generation() != binding.generation()).then_some(candidate)
            } else {
                None
            };
            run.execution
                .can_resume(
                    &cursor,
                    &Progress {
                        now_ms: now,
                        sources: capture.selection(),
                        control_ready: true,
                    },
                )
                .map_err(resume_rejected)?;
            Ok((candidate, revision))
        })();
        let result = match prepared {
            Ok((Some(binding), revision)) => {
                let event = WorkoutDeviceBinding::new(
                    cursor.execution_id().into(),
                    binding.device_id().into(),
                    binding.generation(),
                )
                .and_then(|event| capture.prepare_workout_binding(event));
                match event {
                    Ok(event_sequence) => {
                        let Phase::Active(run) = std::mem::take(&mut self.phase) else {
                            unreachable!()
                        };
                        self.phase = Phase::Resuming {
                            run,
                            pending: Box::new(Preparation {
                                cursor,
                                binding,
                                revision,
                                requested_at_ms,
                                event_sequence,
                                reply,
                            }),
                        };
                        self.publish(input, capture.recording().state());
                        return Ok(());
                    }
                    Err(_) => Err((
                        PauseReason::StorageFailure,
                        "Recording could not retain the prepared connection. Workout remains paused.".into(),
                    )),
                }
            }
            Ok((None, revision)) => {
                if let Phase::Active(run) = &mut self.phase {
                    run.revision = revision;
                }
                self.update(capture, input, now, WorkoutIntent::Resume(&cursor))
                    .map_err(|message| (PauseReason::ControlLoss, message))
            }
            Err(reason) => Err(reason),
        };
        self.settle_resume(reply, result, capture, input, now)
    }
    pub(in crate::recording_service) fn poll_resume(
        &mut self,
        capture: &mut Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
    ) -> Result<(), String> {
        let Phase::Resuming { run, pending } = &self.phase else {
            return Ok(());
        };
        let stale = pending.reply.as_ref().is_some_and(WorkoutReply::is_closed)
            || !wake.accepts(pending.requested_at_ms)
            || input.fence.revision() != Some(pending.revision)
            || input.exiting.load(Ordering::SeqCst)
            || capture.recording().snapshot().state != RecordingState::Recording
            || run.execution.snapshot().cursor != pending.cursor
            || input
                .control
                .lock()
                .ok()
                .is_none_or(|control| !binding_ready(&pending.binding, &control));
        if !stale && capture.persisted_event_sequence() < pending.event_sequence {
            return Ok(());
        }
        let Phase::Resuming { mut run, pending } = std::mem::take(&mut self.phase) else {
            unreachable!()
        };
        let Preparation {
            cursor,
            binding,
            revision,
            reply,
            ..
        } = *pending;
        let result = if stale {
            Err((
                PauseReason::ControlLoss,
                "Prepared connection or Resume intent changed. Workout remains paused.".into(),
            ))
        } else {
            run.execution
                .can_resume(
                    &cursor,
                    &Progress {
                        now_ms: now,
                        sources: capture.selection(),
                        control_ready: true,
                    },
                )
                .map_err(resume_rejected)
        };
        if result.is_ok() {
            run.binding = Some(binding);
            run.revision = revision;
        }
        self.phase = Phase::Active(run);
        let result = result.and_then(|()| {
            self.update(capture, input, now, WorkoutIntent::Resume(&cursor))
                .map_err(|message| (PauseReason::ControlLoss, message))
        });
        self.settle_resume(reply, result, capture, input, now)
    }

    fn settle_resume(
        &mut self,
        reply: Option<WorkoutReply>,
        result: Result<(), ResumeFailure>,
        capture: &mut Capture,
        input: &Shared,
        now: u64,
    ) -> Result<(), String> {
        if let Some(reply) = reply {
            let result = result
                .map_err(|(_, message)| message)
                .and_then(|()| self.snapshot().ok_or_else(|| "No active workout.".into()));
            self.acknowledge_action(reply, result, capture, input, now);
        } else if let Err((reason, message)) = result {
            if capture.recording().state() == RecordingState::Recording
                && self.ride_paused_snapshot().is_some()
            {
                self.update(capture, input, now, WorkoutIntent::Pause(reason))?;
            }
            return Err(message);
        }
        Ok(())
    }
    pub(super) fn acknowledge_action(
        &mut self,
        reply: WorkoutReply,
        result: Result<ExecutionSnapshot, String>,
        capture: &mut Capture,
        input: &Shared,
        now: u64,
    ) {
        let accepted = result.is_ok();
        self.publish(input, capture.recording().state());
        if reply.send(result).is_err() && accepted && self.busy() {
            let _ = self.update(
                capture,
                input,
                now,
                WorkoutIntent::Pause(training_core::workout::PauseReason::InputFailure),
            );
            self.publish(input, capture.recording().state());
        }
    }
}

fn resume_rejected(cause: ExecutionError) -> ResumeFailure {
    let reason = match cause {
        ExecutionError::DistanceUnavailable => PauseReason::DistanceUnavailable,
        ExecutionError::ControlUnavailable => PauseReason::ControlLoss,
        _ => PauseReason::InputFailure,
    };
    (reason, format!("Workout cannot resume: {cause:?}."))
}
