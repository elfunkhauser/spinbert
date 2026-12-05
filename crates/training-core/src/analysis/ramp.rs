//! Score the measured minute only within running ramp stages.
use crate::{
    activity::ActivitySample,
    workout::{BoundaryReason, EndCondition, ExecutionFact, ResolvedPrescription, ResolvedWorkout},
};
use std::collections::VecDeque;

/// Returns (estimated FTP, best one-minute power), rounded separately in watts.
/// Only consecutive, fully covered samples can establish a minute of measured power.
pub fn ramp_ftp_estimate(samples: &[ActivitySample]) -> Option<(u32, u32)> {
    const MINUTE_MS: u64 = 60_000;
    let mut window = VecDeque::<(f64, u64)>::new();
    let mut coverage_ms = 0;
    let mut weighted_power = 0.0;
    let mut best = f64::NEG_INFINITY;
    let mut previous_end = None;
    for sample in samples {
        let power = super::fully_covered_power(sample);
        if power.is_none() || previous_end != Some(sample.start_ms) {
            window.clear();
            coverage_ms = 0;
            weighted_power = 0.0;
        }
        previous_end = Some(sample.end_ms);
        let Some(power) = power else { continue };
        let mut remaining_ms = power.coverage_ms;
        while remaining_ms > 0 {
            let added_ms = if coverage_ms < MINUTE_MS {
                remaining_ms.min(MINUTE_MS - coverage_ms)
            } else {
                let (oldest_power, oldest_ms) =
                    window.front_mut().expect("full minute has samples");
                let shifted_ms = remaining_ms.min(*oldest_ms);
                *oldest_ms -= shifted_ms;
                weighted_power -= *oldest_power * shifted_ms as f64;
                coverage_ms -= shifted_ms;
                if *oldest_ms == 0 {
                    window.pop_front();
                }
                shifted_ms
            };
            weighted_power += power.value * added_ms as f64;
            coverage_ms += added_ms;
            remaining_ms -= added_ms;
            if coverage_ms == MINUTE_MS {
                best = best.max(weighted_power);
            }
        }
        // A sample spans at most one second, so it cannot expire during its own insertion.
        window.push_back((power.value, power.coverage_ms));
    }
    super::round_ftp_estimate(best / MINUTE_MS as f64, 0.75)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RampScore {
    pub ftp_watts: u32,
    pub best_minute_watts: u32,
    pub reached_ceiling: bool,
}

/// Returns the rolling-minute estimate and whether the rider completed the last stage.
pub fn score_ramp_effort(
    samples: &[ActivitySample],
    facts: &[ExecutionFact],
    plan: &ResolvedWorkout,
) -> Option<RampScore> {
    let cooldown = plan.occurrences().len().checked_sub(1).filter(|i| *i > 1)?;
    let duration = |index: usize| match plan.steps()[plan.occurrences().get(index)?.get()] {
        ResolvedPrescription::Constant {
            end: EndCondition::TimeMs(ms),
            ..
        } => Some(ms),
        _ => None,
    };
    let mut ordinal = 0;
    let mut paused = false;
    let mut start = None;
    let mut best = None;
    let mut reached_ceiling = false;
    let mut score = |from: Option<u64>, end| {
        if let Some(from) = from {
            let first = samples.partition_point(|s| s.start_ms < from);
            let count = samples[first..].partition_point(|s| s.end_ms <= end);
            best = best.max(ramp_ftp_estimate(&samples[first..first + count]));
        }
    };
    for fact in facts {
        match *fact {
            ExecutionFact::Advanced {
                first_ordinal,
                last_ordinal,
                at_ms,
                reason,
                ..
            } => {
                if last_ordinal > cooldown || last_ordinal < first_ordinal {
                    return None;
                }
                // A late timer tick can cover multiple boundaries in a single fact.
                if first_ordinal == 0 && !paused {
                    let elapsed_after_warmup = if reason == BoundaryReason::Time {
                        (1..=last_ordinal).map(duration).sum::<Option<u64>>()?
                    } else {
                        0
                    };
                    start = Some(at_ms.saturating_sub(elapsed_after_warmup));
                }
                if first_ordinal < cooldown && last_ordinal >= cooldown - 1 {
                    reached_ceiling = reason == BoundaryReason::Time;
                    let after_effort = if last_ordinal == cooldown {
                        duration(cooldown)?
                    } else {
                        0
                    };
                    score(start.take(), at_ms.saturating_sub(after_effort));
                }
                ordinal = last_ordinal + 1;
            }
            ExecutionFact::RampEnded { at_ms, .. } | ExecutionFact::Stopped { at_ms } => {
                score(start.take(), at_ms);
                break;
            }
            ExecutionFact::Paused { at_ms, .. } => {
                paused = true;
                score(start.take(), at_ms);
            }
            ExecutionFact::Resumed { at_ms } => {
                paused = false;
                if (1..cooldown).contains(&ordinal) {
                    start = Some(at_ms);
                }
            }
            _ => {}
        }
    }
    score(start, u64::MAX);
    best.map(|(ftp_watts, best_minute_watts)| RampScore {
        ftp_watts,
        best_minute_watts,
        reached_ceiling,
    })
}
