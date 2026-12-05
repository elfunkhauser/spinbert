use super::*;
use crate::sources::DistanceMethod;

impl Execution {
    pub(super) fn next_occurrence(&mut self, at_ms: u64, facts: &mut Vec<ExecutionFact>) -> usize {
        self.revise();
        let authored = &self.plan.workout().steps()[self.plan.occurrences()[self.ordinal].get()];
        let missed = authored.cues.len() - self.due_cues.count_ones() as usize;
        if self.override_milliwatts.take().is_some() {
            facts.push(ExecutionFact::OverrideEnded {
                ordinal: self.ordinal,
            });
        }
        self.ordinal += 1;
        self.step_elapsed_ms = 0;
        self.distance_mm = 0;
        self.calculated_distance = false;
        self.distance_after_ms = at_ms;
        self.due_cues = 0;
        if self.ordinal == self.plan.occurrences().len() {
            self.state = ExecutionState::Completed { at_ms };
        }
        missed
    }
    pub(super) fn advance_one(
        &mut self,
        at_ms: u64,
        reason: BoundaryReason,
        facts: &mut Vec<ExecutionFact>,
    ) {
        let ordinal = self.ordinal;
        let active_start_ms = self.active_ms - self.step_elapsed_ms;
        let covered_mm = self.distance_mm;
        let calculated = self.calculated_distance;
        let missed_cues = self.next_occurrence(at_ms, facts);
        facts.push(ExecutionFact::Advanced {
            first_ordinal: ordinal,
            last_ordinal: ordinal,
            reason,
            active_start_ms,
            at_ms,
            observed_at_ms: at_ms,
            missed_cues,
            covered_mm,
            calculated,
        });
    }
    pub(super) fn advance_time(
        &mut self,
        now_ms: u64,
        known_window: Option<&std::ops::Range<u64>>,
        current_window: Option<&std::ops::Range<u64>>,
        facts: &mut Vec<ExecutionFact>,
    ) -> Option<u64> {
        if self.state != ExecutionState::Running {
            return None;
        }
        let mut remaining = now_ms - self.now_ms;
        let first = self.ordinal;
        let active_start_ms = self.active_ms - self.step_elapsed_ms;
        let mut missed_cues = 0;
        let mut boundary_at_ms = self.now_ms;
        let mut distance_gap = None;
        while self.state == ExecutionState::Running {
            let duration = match self.prescription().expect("running occurrence") {
                ResolvedPrescription::Constant {
                    end: EndCondition::TimeMs(value),
                    ..
                } => Some(value),
                ResolvedPrescription::TimedPowerRamp { duration_ms, .. } => Some(duration_ms),
                _ => None,
            };
            let spend = if self.distance_end().is_some() {
                let at_ms = now_ms - remaining;
                let until = [known_window, current_window]
                    .into_iter()
                    .flatten()
                    .filter(|window| window.contains(&at_ms))
                    .map(|window| window.end)
                    .max();
                let spend = until.map_or(0, |until| remaining.min(until - at_ms));
                if until.is_none_or(|until| until <= now_ms) {
                    distance_gap = Some(at_ms + spend);
                }
                spend
            } else {
                duration.map_or(remaining, |duration| {
                    remaining.min(duration - self.step_elapsed_ms)
                })
            };
            self.active_ms += spend;
            self.step_elapsed_ms += spend;
            remaining -= spend;
            if duration.is_none_or(|duration| self.step_elapsed_ms < duration) {
                break;
            }
            boundary_at_ms = now_ms - remaining;
            missed_cues += self.next_occurrence(boundary_at_ms, facts);
        }
        if self.ordinal > first {
            facts.push(ExecutionFact::Advanced {
                first_ordinal: first,
                last_ordinal: self.ordinal - 1,
                reason: BoundaryReason::Time,
                active_start_ms,
                at_ms: boundary_at_ms,
                observed_at_ms: now_ms,
                missed_cues,
                covered_mm: 0,
                calculated: false,
            });
        }
        distance_gap
    }
    pub(super) fn consume_distance(
        &mut self,
        progress: &Progress<'_>,
        distance_gap: Option<u64>,
        facts: &mut Vec<ExecutionFact>,
    ) -> Result<(), ExecutionError> {
        for &coverage in progress
            .sources
            .into_iter()
            .flat_map(|sources| &sources.distance_coverage)
        {
            if let Some(previous) = self.last_coverage {
                if coverage.sequence <= previous.sequence {
                    continue;
                }
                if coverage.start_ms < previous.end_ms {
                    return Err(ExecutionError::InvalidCoverage);
                }
            }
            self.last_coverage = Some(coverage);
            if self.state != ExecutionState::Running || self.distance_end().is_none() {
                continue;
            }
            let Some(millimeters) = coverage
                .millimeters_between(self.distance_after_ms, distance_gap.unwrap_or(u64::MAX))
            else {
                continue;
            };
            self.distance_mm = self
                .distance_mm
                .checked_add(millimeters)
                .ok_or(ExecutionError::InvalidCoverage)?;
            self.calculated_distance |= matches!(
                coverage.method,
                DistanceMethod::SpeedTime | DistanceMethod::VirtualSpeed
            );
            if self.distance_mm >= self.distance_end().expect("distance occurrence") {
                self.advance_one(progress.now_ms, BoundaryReason::Distance, facts);
            }
        }
        Ok(())
    }
}
