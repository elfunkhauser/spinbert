use crate::{
    activity::ActivitySample,
    workout::{BoundaryReason, ExecutionFact},
};

const TEST_DURATION_MS: u64 = 1_200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwentyMinuteError {
    Incomplete,
    Paused,
    PowerGap,
    OutsideFtpRange,
}

/// Accumulates canonical power once per bin, on the activity's elapsed clock.
#[derive(Debug)]
pub struct TwentyMinutePower {
    start_ms: u64,
    end_ms: u64,
    through_ms: u64,
    coverage_ms: u64,
    watt_ms: f64,
    gap: bool,
}

impl TwentyMinutePower {
    pub fn new(start_ms: u64) -> Self {
        Self {
            start_ms,
            end_ms: start_ms.saturating_add(TEST_DURATION_MS),
            through_ms: start_ms,
            coverage_ms: 0,
            watt_ms: 0.0,
            gap: false,
        }
    }

    pub fn through_ms(&self) -> u64 {
        self.through_ms
    }

    /// Keep showing the rider's active block average after a pause invalidates the score.
    pub fn resume(&mut self, at_ms: u64, step_elapsed_ms: u64) {
        self.start_ms = at_ms;
        self.through_ms = at_ms;
        self.end_ms = at_ms.saturating_add(TEST_DURATION_MS.saturating_sub(step_elapsed_ms));
    }

    pub fn observe(&mut self, sample: &ActivitySample) {
        let end_ms = self.end_ms;
        if sample.end_ms <= self.through_ms || sample.start_ms >= end_ms {
            return;
        }
        self.gap |= sample.start_ms > self.through_ms;
        self.through_ms = sample.end_ms.min(end_ms);
        let Some(power) = super::fully_covered_power(sample) else {
            self.gap = true;
            return;
        };
        // A straddling bin proves coverage, but its mean can include non-test watts.
        if sample.start_ms >= self.start_ms && sample.end_ms <= end_ms {
            self.coverage_ms += power.coverage_ms;
            self.watt_ms += power.value * power.coverage_ms as f64;
        }
    }

    pub fn average_watts(&self) -> Option<f64> {
        (self.coverage_ms > 0).then(|| self.watt_ms / self.coverage_ms as f64)
    }
}

/// Returns (suggested FTP, block average) rounded independently. The scored
/// occurrence is followed only by the cool-down in this protocol.
pub fn score_twenty_minute_effort(
    samples: &[ActivitySample],
    facts: &[ExecutionFact],
    test_ordinal: usize,
    cooldown_ms: u64,
) -> Result<(u32, u32), TwentyMinuteError> {
    use TwentyMinuteError::*;
    let end = completed_block_end(facts, test_ordinal, cooldown_ms)?;
    let start = end.checked_sub(TEST_DURATION_MS).ok_or(Incomplete)?;
    let mut block = TwentyMinutePower::new(start);
    let first = samples.partition_point(|s| s.end_ms <= start);
    for sample in samples[first..].iter().take_while(|s| s.start_ms < end) {
        block.observe(sample);
    }
    if block.gap || block.through_ms != end {
        return Err(PowerGap);
    }
    let average = block.average_watts().ok_or(PowerGap)?;
    super::round_ftp_estimate(average, 0.95).ok_or(OutsideFtpRange)
}

fn completed_block_end(
    facts: &[ExecutionFact],
    test_ordinal: usize,
    cooldown_ms: u64,
) -> Result<u64, TwentyMinuteError> {
    use TwentyMinuteError::*;
    let mut ordinal = 0;
    for fact in facts {
        match *fact {
            ExecutionFact::Paused { .. } if ordinal == test_ordinal => return Err(Paused),
            ExecutionFact::Advanced {
                first_ordinal,
                last_ordinal,
                reason,
                at_ms,
                ..
            } => {
                if (first_ordinal..=last_ordinal).contains(&test_ordinal) {
                    if reason != BoundaryReason::Time {
                        return Err(Incomplete);
                    }
                    let after = if last_ordinal > test_ordinal {
                        cooldown_ms
                    } else {
                        0
                    };
                    return at_ms.checked_sub(after).ok_or(Incomplete);
                }
                ordinal = last_ordinal + 1;
            }
            _ => {}
        }
    }
    Err(Incomplete)
}
