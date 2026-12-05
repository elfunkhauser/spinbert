//! Elapsed-time series, comparisons and weekly totals for saved rides.

mod ramp;
pub use ramp::{RampScore, ramp_ftp_estimate, score_ramp_effort};
mod twenty_minute;
pub use twenty_minute::{TwentyMinuteError, TwentyMinutePower, score_twenty_minute_effort};

mod compare;
mod weekly;
pub use compare::{ComparisonValue, RideComparison, RideSummary, compare};
pub use weekly::{WeekTotal, WeeklyRide, WeeklyTotalsError, week_range, weekly_totals};

use crate::{
    activity::{ActivityError, ActivitySample, Quality, add_weighted},
    recording::RecordingEventKind,
    workout::MAX_FTP_WATTS,
};

const MAX_BUCKETS: u64 = 600;

fn fully_covered_power(sample: &ActivitySample) -> Option<&crate::activity::MetricValue> {
    sample
        .power
        .as_ref()
        .filter(|power| Some(power.coverage_ms) == sample.end_ms.checked_sub(sample.start_ms))
}

fn round_ftp_estimate(average_watts: f64, factor: f64) -> Option<(u32, u32)> {
    let ftp_watts = (average_watts * factor).round();
    (1.0..=f64::from(MAX_FTP_WATTS))
        .contains(&ftp_watts)
        .then(|| (ftp_watts as u32, average_watts.round() as u32))
}

fn default_bucket_ms(elapsed_ms: u64) -> u64 {
    elapsed_ms.div_ceil(MAX_BUCKETS).div_ceil(1_000).max(1) * 1_000
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    pub mean: f64,
    pub coverage_ms: u64,
    pub estimated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RideSeries {
    pub bucket_ms: u64,
    pub pause_spans: Vec<(u64, u64)>,
    pub power: Vec<Option<Bucket>>,
    pub heart_rate: Vec<Option<Bucket>>,
    pub cadence: Vec<Option<Bucket>>,
    pub speed: Vec<Option<Bucket>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesError {
    InvalidBucketWidth,
    Activity(ActivityError),
}

impl From<ActivityError> for SeriesError {
    fn from(error: ActivityError) -> Self {
        Self::Activity(error)
    }
}

/// Bucket zero starts at elapsed time zero. Timer events are (elapsed ms, kind) in recording order.
/// An override is used as supplied if it is positive and yields at most 600 buckets.
pub fn series(
    samples: &[ActivitySample],
    elapsed_ms: u64,
    timer_events: &[(u64, RecordingEventKind)],
    bucket_ms_override: Option<u64>,
) -> Result<RideSeries, SeriesError> {
    let bucket_ms = bucket_ms_override.unwrap_or_else(|| default_bucket_ms(elapsed_ms));
    if bucket_ms == 0 {
        return Err(SeriesError::InvalidBucketWidth);
    }
    let bucket_count = elapsed_ms.div_ceil(bucket_ms);
    if bucket_count > MAX_BUCKETS {
        return Err(SeriesError::InvalidBucketWidth);
    }
    let mut metrics = std::array::from_fn(|_| vec![None; bucket_count as usize]);
    let mut previous = None;
    for sample in samples {
        sample.validate_after(previous)?;
        if sample.end_ms > elapsed_ms {
            return Err(ActivityError::InvalidSample.into());
        }
        previous = Some(sample);
        let fragment_ms = sample.end_ms - sample.start_ms;
        let fields = sample.metrics();
        for index in sample.start_ms / bucket_ms..=(sample.end_ms - 1) / bucket_ms {
            let start_ms = index * bucket_ms;
            let end_ms = start_ms.saturating_add(bucket_ms);
            let from = start_ms.saturating_sub(sample.start_ms);
            let to = end_ms.min(sample.end_ms) - sample.start_ms;
            for (buckets, field) in metrics.iter_mut().zip(fields) {
                let Some(field) = field else { continue };
                // Round cumulative coverage so the split preserves the fragment's total.
                let covered_through =
                    |offset| (field.coverage_ms * offset + fragment_ms / 2) / fragment_ms;
                let coverage_ms = covered_through(to) - covered_through(from);
                if coverage_ms == 0 {
                    continue;
                }
                let bucket = buckets[index as usize].get_or_insert(Bucket {
                    mean: 0.0,
                    coverage_ms: 0,
                    estimated: false,
                });
                add_weighted(
                    &mut bucket.mean,
                    &mut bucket.coverage_ms,
                    field.value,
                    coverage_ms,
                )?;
                bucket.estimated |= field.quality == Quality::Estimated;
            }
        }
    }
    let [power, heart_rate, cadence, speed] = metrics;
    Ok(RideSeries {
        bucket_ms,
        pause_spans: pause_spans(timer_events, elapsed_ms),
        power,
        heart_rate,
        cadence,
        speed,
    })
}

fn pause_spans(timer_events: &[(u64, RecordingEventKind)], elapsed_ms: u64) -> Vec<(u64, u64)> {
    use RecordingEventKind::{FinishRequested, Interrupted, Paused, Resumed};

    let mut spans = Vec::new();
    let mut start = None;
    for &(event_ms, kind) in timer_events {
        let end_ms = event_ms.min(elapsed_ms);
        match kind {
            Paused => start = Some(end_ms),
            Resumed | FinishRequested | Interrupted => {
                if let Some(start_ms) = start.take()
                    && start_ms < end_ms
                {
                    spans.push((start_ms, end_ms));
                }
            }
            _ => {}
        }
    }
    if let Some(start_ms) = start
        && start_ms < elapsed_ms
    {
        spans.push((start_ms, elapsed_ms));
    }
    spans
}
