use super::*;
use crate::storage::control_history::ProcedureOrigin;
use training_core::capture::CaptureError;
use training_core::ftms::targets::Target as ControlTarget;

impl Owner {
    pub(in crate::recording_service) fn update(
        &mut self,
        capture: &mut Capture,
        input: &Shared,
        now: u64,
        intent: WorkoutIntent<'_>,
    ) -> Result<(), String> {
        if capture.recording().state() == RecordingState::Interrupted {
            self.end_interrupted(capture, input);
            return Ok(());
        }
        let run = match &mut self.phase {
            Phase::Active(run) | Phase::Resuming { run, .. } => run,
            _ => return Ok(()),
        };
        if matches!(intent, WorkoutIntent::Pause(reason) if reason.follows_ride())
            && matches!(run.execution.snapshot().state, ExecutionState::Paused(reason) if !reason.follows_ride())
        {
            return Ok(());
        }
        let sources = capture.workout_progress();
        let ready = run.binding.as_ref().is_none_or(|binding| {
            input.control.lock().ok().is_some_and(|control| {
                binding_ready(binding, &control)
                    && (matches!(intent, WorkoutIntent::Resume(_))
                        || !matches!(
                            control.status().outcome,
                            Some(
                                Outcome::Rejected { .. }
                                    | Outcome::NotSubmitted(_)
                                    | Outcome::AttRejected(_)
                            )
                        ))
            })
        }) && input.fence.revision() == Some(run.revision);
        let change = run.execution.update(
            Progress {
                now_ms: now,
                sources: sources.as_ref(),
                control_ready: ready,
            },
            intent,
        );
        let rejected = change.rejected;
        let result = apply_change(run, change, capture, input, now);
        if result.is_err() && rejected.is_none() {
            run.pending_power = None;
            let fault = run.execution.update(
                Progress {
                    now_ms: now,
                    sources: None,
                    control_ready: false,
                },
                WorkoutIntent::Pause(training_core::workout::PauseReason::InputFailure),
            );
            if !fault.facts.is_empty() {
                let _ = capture.workout_change(&fault);
            }
            if let Ok(mut control) = input.control.lock() {
                control.cancel_workout_target();
            }
        }
        result
    }
    pub(in crate::recording_service) fn manual(
        &mut self,
        request: &control::Request,
        capture: &mut Capture,
        input: &Shared,
        now: u64,
    ) -> Option<Result<ControlStatus, ControlError>> {
        let Phase::Active(run) = &mut self.phase else {
            return None;
        };
        let snapshot = run.execution.snapshot();
        let requests_erg = matches!(request.intent.command, TrainerCommand::Power(_))
            || (request.intent.command == TrainerCommand::Start
                && matches!(request.expected_target, Some(ControlTarget::Power(_))));
        if requests_erg
            && matches!(
                snapshot.state,
                ExecutionState::Running | ExecutionState::Paused(_)
            )
            && crate::storage::workouts::twenty_minute_block(run.execution.plan()).is_some()
        {
            return Some(Err(ControlError::Unsupported));
        }
        if snapshot.mode != ExecutionMode::Erg
            || matches!(
                snapshot.state,
                ExecutionState::Completed { .. } | ExecutionState::Stopped
            )
        {
            return None;
        }
        let command = request.intent.command;
        let is_override = matches!(command, TrainerCommand::Power(_))
            && snapshot.state == ExecutionState::Running;
        let intent = match command {
            TrainerCommand::Power(watts) if is_override => {
                let Ok(value) = u32::try_from(watts) else {
                    return Some(Err(ControlError::InvalidTarget));
                };
                WorkoutIntent::OverridePower {
                    cursor: &snapshot.cursor,
                    milliwatts: value * 1000,
                }
            }
            TrainerCommand::Resistance(_)
            | TrainerCommand::Inclination(_)
            | TrainerCommand::Simulation(_)
                if snapshot.state == ExecutionState::Running =>
            {
                return Some(Err(ControlError::StopRequired));
            }
            TrainerCommand::Stop | TrainerCommand::Pause => {
                WorkoutIntent::Pause(training_core::workout::PauseReason::User)
            }
            _ => return None,
        };
        if capture.advance(now).is_err() {
            return Some(Err(ControlError::Busy));
        }
        // Validate and queue once through the existing FTMS authority. Nothing is polled yet.
        let admitted = input
            .control
            .lock()
            .map_err(|_| ControlError::Unavailable)
            .and_then(|mut control| {
                control.request(&request.intent, &input.fence, now, ProcedureOrigin::Manual)
            });
        if let Err(cause) = admitted {
            return Some(Err(cause));
        }
        let sources = capture.workout_progress();
        let ready = run.binding.as_ref().is_some_and(|binding| {
            input
                .control
                .lock()
                .ok()
                .is_some_and(|control| binding_ready(binding, &control))
        }) && input.fence.revision() == Some(run.revision);
        let change = run.execution.update(
            Progress {
                now_ms: now,
                sources: sources.as_ref(),
                control_ready: ready,
            },
            intent,
        );
        if apply_change(run, change, capture, input, now).is_err() {
            return Some(Err(ControlError::Unavailable));
        }
        self.publish(input, capture.recording().state());
        Some(
            input
                .control
                .lock()
                .map(|control| control.status())
                .map_err(|_| ControlError::Unavailable),
        )
    }
    pub(in crate::recording_service) fn action(
        &mut self,
        request: Request,
        capture: &mut Capture,
        input: &Shared,
        wake: &WakeBoundary,
        now: u64,
    ) {
        let Request::Action {
            action,
            revision,
            at_ms,
            reply,
        } = request
        else {
            unreachable!()
        };
        if let WorkoutAction::Resume(cursor) = action {
            let _ = self.prepare_resume(
                super::resume::ResumeRequest {
                    cursor,
                    revision: Some(revision),
                    requested_at_ms: at_ms,
                    reply: Some(reply),
                },
                capture,
                input,
                wake,
                now,
            );
            return;
        }
        let result: Result<ExecutionSnapshot, String> = (|| {
            if at_ms > now
                || !wake.accepts(at_ms)
                || input.fence.revision() != Some(revision)
                || reply.is_closed()
            {
                return Err("Workout command is no longer current.".into());
            }
            if matches!(action, WorkoutAction::Pause | WorkoutAction::Stop) {
                self.cancel_preparation();
            }
            if !matches!(self.phase, Phase::Active(_)) {
                return Err("No active workout.".into());
            }
            capture
                .advance(now)
                .map_err(|_| "Recording could not accept the workout boundary.")?;
            let intent = match &action {
                WorkoutAction::Pause => {
                    WorkoutIntent::Pause(training_core::workout::PauseReason::User)
                }
                WorkoutAction::Stop => WorkoutIntent::Stop,
                WorkoutAction::Resume(_) => unreachable!(),
                WorkoutAction::Next(cursor) => WorkoutIntent::Next(cursor),
            };
            self.update(capture, input, now, intent)?;
            self.snapshot().ok_or_else(|| "No active workout.".into())
        })();
        self.acknowledge_action(reply, result, capture, input, now);
    }
}
pub(super) fn binding_ready(binding: &BoundErgPreview, control: &control::TrainerControl) -> bool {
    let status = control.status();
    status.ready
        && status.snapshot.state == State::Owned
        && binding.matches(
            control.device_id(),
            status.snapshot.generation,
            status.snapshot.capabilities,
        )
}
impl Run {
    fn observe_test_power(&mut self, capture: &Capture, change: &ExecutionChange, now: u64) {
        let Some(ordinal) = crate::storage::workouts::twenty_minute_block(self.execution.plan())
        else {
            return;
        };
        if change.snapshot.ordinal != Some(ordinal) {
            self.test_block_power = None;
            return;
        }
        let now = now - capture.start_ms();
        let elapsed = change.snapshot.step_elapsed_ms;
        let block = self
            .test_block_power
            .get_or_insert_with(|| training_core::analysis::TwentyMinutePower::new(now - elapsed));
        if change
            .facts
            .iter()
            .any(|f| matches!(f, ExecutionFact::Resumed { .. }))
        {
            block.resume(now, elapsed);
        }
        if change.snapshot.state == ExecutionState::Running
            || change
                .facts
                .iter()
                .any(|f| matches!(f, ExecutionFact::Paused { .. }))
        {
            let samples = capture.samples();
            let first = samples.partition_point(|s| s.end_ms <= block.through_ms());
            for sample in samples.range(first..) {
                block.observe(sample);
            }
        }
    }
}

pub(super) fn apply_change(
    run: &mut Run,
    change: ExecutionChange,
    capture: &mut Capture,
    input: &Shared,
    now: u64,
) -> Result<(), String> {
    run.observe_test_power(capture, &change, now);
    if !change.facts.is_empty()
        && let Err(cause) = capture.workout_change(&change)
    {
        run.pending_power = None;
        if let Ok(mut control) = input.control.lock() {
            control.cancel_workout_target();
        }
        return Err(match cause {
            CaptureError::BufferFull => {
                "Workout events reached the recording buffer limit. Workout control stopped.".into()
            }
            _ => "Recording could not accept workout events. Workout control stopped.".into(),
        });
    }
    match change.demand {
        Some(Demand::ReleaseWorkoutControl) => {
            run.pending_power = None;
            if let Ok(mut control) = input.control.lock() {
                control.cancel_workout_target();
            }
        }
        Some(Demand::PowerMilliwatts(value)) => run.pending_power = Some(value),
        None => {}
    }
    if let Some(value) = run.pending_power {
        let mut control = input
            .control
            .lock()
            .map_err(|_| "Trainer control unavailable.")?;
        let binding = run
            .binding
            .as_ref()
            .ok_or("Workout has no prepared ERG binding.")?;
        if !binding_ready(binding, &control) || input.fence.revision() != Some(run.revision) {
            run.pending_power = None;
            control.cancel_workout_target();
            return Err("Workout control is no longer ready.".into());
        }
        if !input.fence.cleanup_pending() {
            let range = control
                .snapshot()
                .capabilities
                .and_then(|caps| caps.power_range)
                .ok_or("Trainer power range unavailable.")?;
            let command = range
                .preview_milliwatts(value)
                .map_err(|_| "Workout target is outside the prepared trainer range.")?
                .command_watts;
            let snapshot = control.snapshot();
            let current_target = snapshot
                .queued
                .or(snapshot.pending.map(|effect| effect.command))
                .and_then(TrainerCommand::target)
                .or(snapshot.acknowledged_target);
            if current_target != Some(ControlTarget::Power(command)) {
                control
                    .request(
                        &control::Intent {
                            command: TrainerCommand::Power(command),
                            generation: binding.generation(),
                            revision: run.revision,
                        },
                        &input.fence,
                        now,
                        ProcedureOrigin::Workout {
                            execution_id: change.snapshot.cursor.execution_id().into(),
                            ordinal: change.snapshot.ordinal.and_then(|v| u32::try_from(v).ok()),
                        },
                    )
                    .map_err(|cause| format!("Workout target was not accepted: {cause:?}."))?;
            }
            run.pending_power = None;
        }
    }
    if matches!(
        change.snapshot.state,
        ExecutionState::Completed { .. } | ExecutionState::Stopped
    ) {
        capture.track_workout_distance(false);
    }
    change.rejected.map_or(Ok(()), |cause| {
        Err(format!("Workout action rejected: {cause:?}."))
    })
}
