//! Canonical recorded data and coverage-weighted summaries, without storage types.

use crate::workout::check_id;

/// Stop crediting telemetry coverage when the last sample becomes stale.
pub const TELEMETRY_FRESHNESS_MS: u64 = 3_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Power,
    HeartRate,
    Cadence,
    Speed,
    Distance,
}
impl Metric {
    pub const fn freshness_ms(self) -> u64 {
        if matches!(self, Self::HeartRate) {
            5_000
        } else {
            TELEMETRY_FRESHNESS_MS
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Measured,
    Estimated,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricValue {
    pub value: f64,
    pub coverage_ms: u64,
    pub source_id: String,
    pub quality: Quality,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActivitySample {
    pub sequence: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Watts; signed protocol values are preserved.
    pub power: Option<MetricValue>,
    /// Beats per minute.
    pub heart_rate: Option<MetricValue>,
    /// Revolutions per minute.
    pub cadence: Option<MetricValue>,
    /// Meters per second.
    pub speed: Option<MetricValue>,
    /// Original selected trainer/wheel speed, retained when canonical speed is virtual.
    pub trainer_speed: Option<MetricValue>,
    /// Cumulative valid-segment meters; coverage is cumulative session milliseconds.
    pub distance: Option<MetricValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityError {
    InvalidSample,
    InvalidOrder,
    CoverageOverflow,
}

impl ActivitySample {
    pub fn metrics(&self) -> [Option<&MetricValue>; 4] {
        [
            self.power.as_ref(),
            self.heart_rate.as_ref(),
            self.cadence.as_ref(),
            self.speed.as_ref(),
        ]
    }

    pub fn validate(&self) -> Result<(), ActivityError> {
        let span = self
            .end_ms
            .checked_sub(self.start_ms)
            .filter(|n| *n > 0 && *n <= 1_000)
            .ok_or(ActivityError::InvalidSample)?;
        if self.sequence == 0 {
            return Err(ActivityError::InvalidSample);
        }
        for (index, field) in self.metrics().into_iter().enumerate() {
            if let Some(f) = field
                && (!f.value.is_finite()
                    || f.coverage_ms == 0
                    || f.coverage_ms > span
                    || check_id(&f.source_id).is_err()
                    || (index != 0 && f.value < 0.0))
            {
                return Err(ActivityError::InvalidSample);
            }
        }
        if let Some(d) = &self.distance
            && (!d.value.is_finite()
                || d.value < 0.0
                || d.coverage_ms > self.end_ms
                || check_id(&d.source_id).is_err())
        {
            return Err(ActivityError::InvalidSample);
        }
        if let Some(f) = &self.trainer_speed
            && (!f.value.is_finite()
                || f.value < 0.0
                || f.coverage_ms == 0
                || f.coverage_ms > span
                || check_id(&f.source_id).is_err())
        {
            return Err(ActivityError::InvalidSample);
        }
        Ok(())
    }

    pub(crate) fn validate_after(&self, previous: Option<&Self>) -> Result<(), ActivityError> {
        self.validate()?;
        if let Some(previous) = previous
            && (self.sequence <= previous.sequence || self.start_ms < previous.end_ms)
        {
            return Err(ActivityError::InvalidOrder);
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct MetricSummary {
    pub mean: f64,
    pub coverage_ms: u64,
}

/// Coverage-weighted totals over canonical activity samples.
#[derive(Debug, Clone, Default)]
pub struct ActivitySummary {
    /// Fixed metric order: power, heart rate, cadence, speed.
    pub metrics: [Option<MetricSummary>; 4],
}

impl ActivitySummary {
    pub fn from_samples(samples: &[ActivitySample]) -> Result<Self, ActivityError> {
        let mut summary = Self::default();
        let mut previous = None;
        for sample in samples {
            sample.validate_after(previous)?;
            summary.add_sample(sample)?;
            previous = Some(sample);
        }
        Ok(summary)
    }

    pub(crate) fn add_sample(&mut self, sample: &ActivitySample) -> Result<(), ActivityError> {
        for (summary, field) in self.metrics.iter_mut().zip(sample.metrics()) {
            if let Some(field) = field {
                let summary = summary.get_or_insert_default();
                add_weighted(
                    &mut summary.mean,
                    &mut summary.coverage_ms,
                    field.value,
                    field.coverage_ms,
                )?;
            }
        }
        Ok(())
    }

    pub fn work_kj(&self) -> Option<f64> {
        self.metrics[0].map(|power| power.mean * (power.coverage_ms as f64 / 1_000_000.0))
    }
}

/// Fixed metric order: power, HR, cadence, speed. Missing values contribute no coverage.
pub fn summarize(samples: &[ActivitySample]) -> Result<[Option<MetricSummary>; 4], ActivityError> {
    Ok(ActivitySummary::from_samples(samples)?.metrics)
}

pub(crate) fn add_weighted(
    mean: &mut f64,
    coverage_ms: &mut u64,
    value: f64,
    added_ms: u64,
) -> Result<(), ActivityError> {
    let new_coverage = coverage_ms
        .checked_add(added_ms)
        .ok_or(ActivityError::CoverageOverflow)?;
    // Incremental weighted mean avoids overflowing value * duration sums.
    *mean = if *coverage_ms == 0 {
        value
    } else {
        *mean * (*coverage_ms as f64 / new_coverage as f64)
            + value * (added_ms as f64 / new_coverage as f64)
    };
    *coverage_ms = new_coverage;
    Ok(())
}
