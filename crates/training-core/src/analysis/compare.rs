use super::default_bucket_ms;
use crate::activity::MetricSummary;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RideSummary {
    pub elapsed_ms: u64,
    pub active_ms: u64,
    /// In the order returned by `activity::summarize`.
    pub metrics: [Option<MetricSummary>; 4],
    pub distance_m: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComparisonValue<T, D> {
    pub a: T,
    pub b: T,
    pub delta: D,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RideComparison {
    pub bucket_ms: u64,
    pub power: ComparisonValue<Option<MetricSummary>, Option<f64>>,
    pub heart_rate: ComparisonValue<Option<MetricSummary>, Option<f64>>,
    pub cadence: ComparisonValue<Option<MetricSummary>, Option<f64>>,
    pub speed: ComparisonValue<Option<MetricSummary>, Option<f64>>,
    pub active_ms: ComparisonValue<u64, i128>,
    pub elapsed_ms: ComparisonValue<u64, i128>,
    pub distance_m: ComparisonValue<Option<f64>, Option<f64>>,
}

/// Compute B minus A. Metric deltas compare means, with each ride's coverage preserved.
pub fn compare(a: RideSummary, b: RideSummary) -> RideComparison {
    let metric = |a: Option<MetricSummary>, b: Option<MetricSummary>| ComparisonValue {
        a,
        b,
        delta: a.zip(b).map(|(a, b)| b.mean - a.mean),
    };
    let time = |a, b| ComparisonValue {
        a,
        b,
        delta: i128::from(b) - i128::from(a),
    };
    let [a_power, a_heart_rate, a_cadence, a_speed] = a.metrics;
    let [b_power, b_heart_rate, b_cadence, b_speed] = b.metrics;
    RideComparison {
        bucket_ms: default_bucket_ms(a.elapsed_ms.max(b.elapsed_ms)),
        power: metric(a_power, b_power),
        heart_rate: metric(a_heart_rate, b_heart_rate),
        cadence: metric(a_cadence, b_cadence),
        speed: metric(a_speed, b_speed),
        active_ms: time(a.active_ms, b.active_ms),
        elapsed_ms: time(a.elapsed_ms, b.elapsed_ms),
        distance_m: ComparisonValue {
            a: a.distance_m,
            b: b.distance_m,
            delta: a.distance_m.zip(b.distance_m).map(|(a, b)| b - a),
        },
    }
}
