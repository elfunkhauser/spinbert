//! Pure workout cursor. The host supplies accepted time and canonical source updates.
use super::*;
use crate::sources::DistanceCoverage;
mod commands;
mod progress;
mod ramp;
mod types;
pub use types::*;

#[derive(Debug)]
pub struct Execution {
    plan: ResolvedWorkout,
    cursor: CursorToken,
    mode: ExecutionMode,
    state: ExecutionState,
    ordinal: usize,
    now_ms: u64,
    step_elapsed_ms: u64,
    active_ms: u64,
    /// Ignore coverage before the current occurrence or latest resume.
    distance_after_ms: u64,
    distance_mm: u64,
    /// Whether the current occurrence includes any speed-derived distance.
    calculated_distance: bool,
    override_milliwatts: Option<u32>,
    /// Newest span seen, used to ignore replays and reject overlap.
    last_coverage: Option<DistanceCoverage>,
    /// Last known interval where usable distance input was available.
    distance_window: Option<std::ops::Range<u64>>,
    due_cues: u16,
    active_cues: Vec<ActiveWorkoutCue>,
    last_demand: Option<Demand>,
    last_control_ready: bool,
    ramp: Option<ramp::RampTest>,
}
impl Execution {
    pub fn validate_id(execution_id: &str) -> Result<(), ExecutionError> {
        check_id(execution_id).map_err(|_| ExecutionError::InvalidId)
    }
    /// Native callers must commit the immutable context/activity association before this.
    pub fn start(
        plan: ResolvedWorkout,
        execution_id: String,
        mode: ExecutionMode,
        progress: Progress<'_>,
    ) -> Result<(Self, ExecutionChange), ExecutionError> {
        Self::validate_id(&execution_id)?;
        if mode == ExecutionMode::Erg && !progress.control_ready {
            return Err(ExecutionError::ControlUnavailable);
        }
        let mut execution = Self {
            ramp: None,
            plan,
            cursor: CursorToken {
                execution_id,
                revision: 0,
            },
            mode,
            state: ExecutionState::Running,
            ordinal: 0,
            now_ms: progress.now_ms,
            step_elapsed_ms: 0,
            active_ms: 0,
            distance_after_ms: progress.now_ms,
            distance_mm: 0,
            calculated_distance: false,
            override_milliwatts: None,
            last_coverage: None,
            distance_window: None,
            due_cues: 0,
            active_cues: Vec::new(),
            last_demand: None,
            last_control_ready: progress.control_ready,
        };
        let at_ms = progress.now_ms;
        let mut change = execution.update(progress, WorkoutIntent::Observe);
        change.facts.insert(0, ExecutionFact::Started { at_ms });
        Ok((execution, change))
    }
    pub fn plan(&self) -> &ResolvedWorkout {
        &self.plan
    }
    pub fn snapshot(&self) -> ExecutionSnapshot {
        ExecutionSnapshot {
            cursor: self.cursor.clone(),
            state: self.state,
            mode: self.mode,
            ordinal: (self.ordinal < self.plan.occurrences().len()).then_some(self.ordinal),
            can_finish_ramp: self.can_finish_ramp(),
            step_elapsed_ms: self.step_elapsed_ms,
            active_cues: self.active_cues.clone(),
            active_ms: self.active_ms,
            distance_mm: self.distance_mm,
            calculated_distance: self.calculated_distance,
            override_milliwatts: self.override_milliwatts,
        }
    }
    fn prescription(&self) -> Option<ResolvedPrescription> {
        self.plan
            .occurrences()
            .get(self.ordinal)
            .map(|occurrence| self.plan.steps()[occurrence.get()])
    }
    fn distance_end(&self) -> Option<u64> {
        match self.prescription()? {
            ResolvedPrescription::Constant {
                end: EndCondition::DistanceMm(value),
                ..
            } => Some(value),
            _ => None,
        }
    }
    fn revise(&mut self) {
        self.cursor.revision += 1;
    }
    fn suspend(&mut self, reason: PauseReason, at_ms: u64, facts: &mut Vec<ExecutionFact>) {
        if matches!(
            self.state,
            ExecutionState::Running | ExecutionState::Paused(_)
        ) && self.state != ExecutionState::Paused(reason)
        {
            if let Some(ramp) = &mut self.ramp {
                ramp.reset();
            }
            self.revise();
            self.state = ExecutionState::Paused(reason);
            facts.push(ExecutionFact::Paused { reason, at_ms });
        }
    }
    fn guard_distance_input(&mut self, available: bool, facts: &mut Vec<ExecutionFact>) {
        if self.state == ExecutionState::Running && self.distance_end().is_some() && !available {
            self.suspend(PauseReason::DistanceUnavailable, self.now_ms, facts);
        }
    }
    pub fn update(&mut self, progress: Progress<'_>, intent: WorkoutIntent<'_>) -> ExecutionChange {
        let was_completed = matches!(self.state, ExecutionState::Completed { .. });
        let cleanup_requested = matches!(intent, WorkoutIntent::Pause(_) | WorkoutIntent::Stop);
        let mut facts = Vec::new();
        let current_window = progress
            .sources
            .and_then(|sources| sources.distance_input_window(progress.now_ms));
        let mut rejected = self
            .validate_progress(&progress)
            .and_then(|()| self.advance(&progress, &intent, current_window.as_ref(), &mut facts))
            .err();
        if rejected.is_some() {
            self.suspend(PauseReason::InputFailure, self.now_ms, &mut facts);
        }
        // Urgent Pause/Stop remain reachable even after bad input or a stale display token.
        if (rejected.is_none() || cleanup_requested)
            && let Err(error) = self.apply_intent(intent, &progress, &mut facts)
        {
            rejected = Some(error);
        }
        // A manual Next can enter a distance step with no usable input.
        self.guard_distance_input(current_window.is_some(), &mut facts);
        self.emit(was_completed, facts, rejected)
    }

    fn validate_progress(&self, progress: &Progress<'_>) -> Result<(), ExecutionError> {
        if progress.now_ms < self.now_ms {
            return Err(ExecutionError::ClockWentBackwards);
        }
        if progress.sources.is_some_and(|sources| {
            sources
                .distance_coverage
                .iter()
                .any(|coverage| coverage.end_ms > progress.now_ms)
        }) {
            return Err(ExecutionError::InvalidCoverage);
        }
        Ok(())
    }

    fn advance(
        &mut self,
        progress: &Progress<'_>,
        intent: &WorkoutIntent<'_>,
        current_window: Option<&std::ops::Range<u64>>,
        facts: &mut Vec<ExecutionFact>,
    ) -> Result<(), ExecutionError> {
        let known_window = match (&self.distance_window, current_window) {
            (Some(old), Some(new)) if new.start <= old.end && old.start <= new.end => {
                Some(old.start.min(new.start)..old.end.max(new.end))
            }
            (Some(old), _) => Some(old.clone()),
            (None, current) => current.cloned(),
        };
        let distance_gap = if let WorkoutIntent::Pause(
            reason @ (PauseReason::Sleep
            | PauseReason::StorageFailure
            | PauseReason::InputFailure
            | PauseReason::ControlLoss),
        ) = intent
        {
            self.suspend(*reason, progress.now_ms, facts);
            None
        } else if self.mode == ExecutionMode::Erg
            && !progress.control_ready
            && !matches!(intent, WorkoutIntent::Pause(_) | WorkoutIntent::Stop)
            && (self.state == ExecutionState::Running || self.last_control_ready)
        {
            self.suspend(PauseReason::ControlLoss, progress.now_ms, facts);
            None
        } else {
            self.advance_time(
                progress.now_ms,
                known_window.as_ref(),
                current_window,
                facts,
            )
        };
        self.now_ms = progress.now_ms;
        self.last_control_ready = progress.control_ready;
        self.distance_window = current_window.cloned().or(known_window);
        self.consume_distance(progress, distance_gap, facts)?;
        if let Some(at_ms) = distance_gap
            && self.distance_end().is_some()
        {
            self.suspend(PauseReason::DistanceUnavailable, at_ms, facts);
        }
        self.guard_distance_input(current_window.is_some(), facts);
        Ok(())
    }

    fn emit(
        &mut self,
        was_completed: bool,
        mut facts: Vec<ExecutionFact>,
        rejected: Option<ExecutionError>,
    ) -> ExecutionChange {
        if !was_completed && let ExecutionState::Completed { at_ms } = self.state {
            facts.push(ExecutionFact::Completed {
                at_ms,
                observed_at_ms: self.now_ms,
            });
        }
        self.active_cues
            .retain(|cue| self.active_ms - cue.started_active_ms < WORKOUT_CUE_DISPLAY_MS);
        if self.state == ExecutionState::Running {
            let step = self.plan.occurrences()[self.ordinal];
            let authored = &self.plan.workout().steps()[step.get()];
            for (index, cue) in authored.cues.iter().enumerate() {
                if let Some(age) = self.step_elapsed_ms.checked_sub(cue.timing.offset_ms())
                    && self.due_cues & (1 << index) == 0
                {
                    self.due_cues |= 1 << index;
                    if age < WORKOUT_CUE_DISPLAY_MS {
                        self.active_cues.push(ActiveWorkoutCue {
                            step,
                            cue_index: index,
                            started_active_ms: self.active_ms - age,
                        });
                    }
                    facts.push(ExecutionFact::CueDue {
                        ordinal: self.ordinal,
                        cue_index: index,
                    });
                }
            }
        } else if !matches!(self.state, ExecutionState::Paused(_)) {
            self.active_cues.clear();
        }
        let demand = if self.mode == ExecutionMode::Guidance {
            None
        } else {
            let power = if self.state == ExecutionState::Running {
                self.override_milliwatts.or_else(|| {
                    self.prescription()?
                        .power_milliwatts_at(self.step_elapsed_ms)
                })
            } else {
                None
            };
            let next = power.map_or(Demand::ReleaseWorkoutControl, Demand::PowerMilliwatts);
            if self.last_demand == Some(next) {
                None
            } else {
                self.last_demand = Some(next);
                Some(next)
            }
        };
        ExecutionChange {
            snapshot: self.snapshot(),
            demand,
            facts,
            rejected,
        }
    }
}
