//! Immutable covered distance emitted only by the canonical source selector.
use super::DistanceMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DistanceCoverage {
    pub(crate) sequence: u64,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    pub(crate) millimeters: u64,
    pub(crate) method: DistanceMethod,
}

impl DistanceCoverage {
    pub fn millimeters(self) -> u64 {
        self.millimeters
    }

    /// Clip at both boundaries using prefixes of the same span to preserve rounding.
    pub(crate) fn millimeters_between(self, after_ms: u64, until_ms: u64) -> Option<u64> {
        let start = self.start_ms.max(after_ms);
        let end = self.end_ms.min(until_ms);
        if start >= end {
            return None;
        }
        if start == self.start_ms && end == self.end_ms {
            return Some(self.millimeters);
        }
        // Only a constant-speed span has an established interior trajectory.
        if !matches!(
            self.method,
            DistanceMethod::SpeedTime | DistanceMethod::VirtualSpeed
        ) {
            return None;
        }
        let duration = u128::from(self.end_ms - self.start_ms);
        let prefix = |at_ms| {
            let numerator = u128::from(self.millimeters) * u128::from(at_ms - self.start_ms);
            ((numerator + duration / 2) / duration) as u64
        };
        Some(prefix(end) - prefix(start))
    }
}
