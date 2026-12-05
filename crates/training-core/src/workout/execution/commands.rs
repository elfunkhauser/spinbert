use super::*;

impl Execution {
    /// Read-only preflight for host preparation. Execution checks it again at activation.
    pub fn can_resume(
        &self,
        cursor: &CursorToken,
        progress: &Progress<'_>,
    ) -> Result<(), ExecutionError> {
        if cursor != &self.cursor {
            return Err(ExecutionError::StaleCursor);
        }
        if progress.now_ms < self.now_ms {
            return Err(ExecutionError::ClockWentBackwards);
        }
        if !matches!(self.state, ExecutionState::Paused(_)) {
            return Err(ExecutionError::InvalidTransition);
        }
        if self.mode == ExecutionMode::Erg && !progress.control_ready {
            return Err(ExecutionError::ControlUnavailable);
        }
        if self.distance_end().is_some()
            && !progress
                .sources
                .is_some_and(|sources| sources.distance_input_available(progress.now_ms))
        {
            return Err(ExecutionError::DistanceUnavailable);
        }
        Ok(())
    }

    pub(super) fn apply_intent(
        &mut self,
        intent: WorkoutIntent<'_>,
        progress: &Progress<'_>,
        facts: &mut Vec<ExecutionFact>,
    ) -> Result<(), ExecutionError> {
        let now_ms = progress.now_ms.max(self.now_ms);
        if let WorkoutIntent::Next(token) | WorkoutIntent::OverridePower { cursor: token, .. } =
            intent
            && token != &self.cursor
        {
            return Err(ExecutionError::StaleCursor);
        }
        match intent {
            WorkoutIntent::Observe => self.observe_ramp(progress, facts),
            WorkoutIntent::Pause(reason) => self.suspend(reason, now_ms, facts),
            WorkoutIntent::Stop => {
                if matches!(
                    self.state,
                    ExecutionState::Running | ExecutionState::Paused(_)
                ) {
                    self.revise();
                    self.state = ExecutionState::Stopped;
                    if self.override_milliwatts.take().is_some() {
                        facts.push(ExecutionFact::OverrideEnded {
                            ordinal: self.ordinal,
                        });
                    }
                    facts.push(ExecutionFact::Stopped { at_ms: now_ms });
                }
            }
            WorkoutIntent::Resume(cursor) => {
                self.can_resume(cursor, progress)?;
                self.revise();
                self.state = ExecutionState::Running;
                self.distance_window = progress
                    .sources
                    .and_then(|sources| sources.distance_input_window(now_ms));
                self.distance_after_ms = now_ms;
                facts.push(ExecutionFact::Resumed { at_ms: now_ms });
            }
            WorkoutIntent::Next(_) => {
                if !matches!(
                    self.state,
                    ExecutionState::Running | ExecutionState::Paused(_)
                ) {
                    return Err(ExecutionError::InvalidTransition);
                }
                if self.can_finish_ramp() {
                    self.finish_ramp(now_ms, false, facts);
                } else {
                    self.advance_one(now_ms, BoundaryReason::Manual, facts);
                }
                self.distance_window = progress
                    .sources
                    .and_then(|sources| sources.distance_input_window(now_ms));
            }
            WorkoutIntent::OverridePower { milliwatts, .. } => {
                if self.state != ExecutionState::Running || self.mode != ExecutionMode::Erg {
                    return Err(ExecutionError::InvalidTransition);
                }
                if milliwatts > MAX_POWER_WATTS * 1000 {
                    return Err(ExecutionError::InvalidPower);
                }
                self.revise();
                self.override_milliwatts = Some(milliwatts);
                facts.push(ExecutionFact::OverrideStarted {
                    ordinal: self.ordinal,
                    milliwatts,
                });
            }
        }
        Ok(())
    }
}
