use super::*;
use crate::activity::Metric;

#[derive(Debug, Default)]
pub(super) struct RampTest {
    // Keep the two signals independent. Alternating low readings do not establish failure.
    low: [Option<(u64, u64)>; 2],
}

impl RampTest {
    pub(super) fn reset(&mut self) {
        self.low = [None; 2];
    }
}

impl Execution {
    /// The built-in assessment has one warm-up, timed power stages, and one cool-down.
    pub fn enable_ramp_test(&mut self) {
        self.ramp = Some(RampTest::default());
    }

    pub(super) fn can_finish_ramp(&self) -> bool {
        self.ramp.is_some() && self.ordinal > 0 && self.ordinal + 1 < self.plan.occurrences().len()
    }

    pub(super) fn finish_ramp(
        &mut self,
        now: u64,
        automatic: bool,
        facts: &mut Vec<ExecutionFact>,
    ) {
        facts.push(ExecutionFact::RampEnded {
            at_ms: now,
            ordinal: self.ordinal,
            automatic,
        });
        // Use the ordinary occurrence transition to clear overrides, distance and cues.
        self.next_occurrence(now, facts);
        self.ordinal = self.plan.occurrences().len() - 1;
    }

    pub(super) fn observe_ramp(&mut self, progress: &Progress<'_>, facts: &mut Vec<ExecutionFact>) {
        if self.state != ExecutionState::Running || !self.can_finish_ramp() {
            return;
        }
        let Some(target) = self
            .prescription()
            .and_then(|step| step.power_milliwatts_at(self.step_elapsed_ms))
        else {
            return;
        };
        let now = progress.now_ms;
        let ramp = self.ramp.as_mut().expect("ramp test");
        for (timer, (metric, threshold)) in ramp.low.iter_mut().zip([
            (Metric::Cadence, 60.0),
            (Metric::Power, f64::from(target) / 1000.0 * 0.80),
        ]) {
            let reading = progress
                .sources
                .and_then(|sources| sources.metrics[metric as usize].as_ref());
            let Some(reading) = reading.filter(|r| {
                r.sample.received_at_ms <= now
                    && now < r.valid_until_ms
                    && r.sample.value < threshold
            }) else {
                *timer = None;
                continue;
            };
            let start = timer
                .filter(|(_, valid_until)| reading.sample.received_at_ms <= *valid_until)
                .map_or(now, |(start, _)| start);
            *timer = Some((start, reading.valid_until_ms));
            if now - start >= 10_000 {
                self.finish_ramp(now, true, facts);
                return;
            }
        }
    }
}
