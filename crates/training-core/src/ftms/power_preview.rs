//! Explicit command-grid approximation; telemetry and authored targets stay unchanged.
use super::{FtmsError, control::PowerRange};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerPreview {
    pub requested_milliwatts: u32,
    pub command_watts: i16,
    /// Signed proposed-command minus requested-target difference.
    pub error_milliwatts: i32,
}
impl PowerRange {
    pub fn preview_milliwatts(self, requested_milliwatts: u32) -> Result<PowerPreview, FtmsError> {
        if self.increment_watts == 0 || self.minimum_watts > self.maximum_watts {
            return Err(FtmsError::InvalidRange);
        }
        let minimum = i64::from(self.minimum_watts) * 1000;
        let maximum = i64::from(self.maximum_watts) * 1000;
        let requested = i64::from(requested_milliwatts);
        if requested < minimum || requested > maximum {
            return Err(FtmsError::InvalidControlValue);
        }
        let increment = i64::from(self.increment_watts) * 1000;
        let last = (maximum - minimum) / increment;
        let nearest = ((requested - minimum + increment / 2) / increment).min(last);
        let command_milliwatts = minimum + nearest * increment;
        let command_watts =
            i16::try_from(command_milliwatts / 1000).map_err(|_| FtmsError::InvalidControlValue)?;
        Ok(PowerPreview {
            requested_milliwatts,
            command_watts,
            error_milliwatts: i32::try_from(command_milliwatts - requested)
                .map_err(|_| FtmsError::InvalidControlValue)?,
        })
    }
    /// Maximum error over the complete linear trajectory, not only its endpoints.
    pub fn ramp_error_bound_milliwatts(self, from: u32, to: u32) -> Result<u32, FtmsError> {
        let a = self.preview_milliwatts(from)?;
        let b = self.preview_milliwatts(to)?;
        let endpoint_error = a
            .error_milliwatts
            .unsigned_abs()
            .max(b.error_milliwatts.unsigned_abs());
        let minimum = i64::from(self.minimum_watts) * 1000;
        let maximum = i64::from(self.maximum_watts) * 1000;
        let increment = i64::from(self.increment_watts) * 1000;
        let half = increment / 2;
        let low = i64::from(from.min(to));
        let high = i64::from(from.max(to));
        let offset = low - minimum;
        let midpoint_index = if offset <= half {
            0
        } else {
            (offset - half + increment - 1) / increment
        };
        let last = (maximum - minimum) / increment;
        let crosses_midpoint =
            midpoint_index < last && minimum + midpoint_index * increment + half <= high;
        Ok(if crosses_midpoint {
            endpoint_error.max(half as u32)
        } else {
            endpoint_error
        })
    }
}
