//! Control targets use protocol units; telemetry remains a separate measurement path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Power(i16),
    Resistance(u8),
    Inclination(i16),
    Simulation(SimulationParameters),
}

/// The original wire values are also retained for historical procedure evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimulationParameters {
    pub wind_millimeters_per_second: i16,
    pub grade_hundredths_percent: i16,
    pub rolling_coefficient_ten_thousandths: u8,
    pub wind_coefficient_hundredths: u8,
}
impl SimulationParameters {
    pub fn for_grade(grade_hundredths_percent: i16) -> Self {
        Self {
            wind_millimeters_per_second: 0,
            grade_hundredths_percent,
            rolling_coefficient_ten_thousandths: 40,
            wind_coefficient_hundredths: 51,
        }
    }

    pub(super) fn bytes(self) -> Vec<u8> {
        let [wind_lo, wind_hi] = self.wind_millimeters_per_second.to_le_bytes();
        let [grade_lo, grade_hi] = self.grade_hundredths_percent.to_le_bytes();
        vec![
            0x11,
            wind_lo,
            wind_hi,
            grade_lo,
            grade_hi,
            self.rolling_coefficient_ten_thousandths,
            self.wind_coefficient_hundredths,
        ]
    }
}

/// A host-proven operating envelope, not inferred from a readable inclination range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimulationLimits {
    pub minimum_grade_hundredths_percent: i16,
    pub maximum_grade_hundredths_percent: i16,
}
impl SimulationLimits {
    pub fn contains(self, parameters: SimulationParameters) -> bool {
        parameters == SimulationParameters::for_grade(parameters.grade_hundredths_percent)
            && self.minimum_grade_hundredths_percent <= parameters.grade_hundredths_percent
            && parameters.grade_hundredths_percent <= self.maximum_grade_hundredths_percent
    }
}

/// Supported 0x04 operands in tenths of a level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResistanceLimits {
    pub minimum_tenths: u8,
    pub maximum_tenths: u8,
    pub increment_tenths: u8,
}
impl ResistanceLimits {
    pub fn from_supported_range(bytes: &[u8]) -> Option<Self> {
        let (min, max, step) = match bytes {
            // Legacy FTMS encodes all three fields in tenths of a level.
            [_, _, _, _, _, _] => super::control::signed_range(bytes).ok()?,
            // GSS 3.230 specifies both a whole-level unit and exponent +1.
            // Keep only wire values that lie on both grids.
            &[min, max, step] if step > 0 && min < max && (max - min).is_multiple_of(step) => {
                let mut common = (0..=u8::MAX).filter(|value| {
                    [10, 100].into_iter().all(|scale: i32| {
                        let offset = i32::from(*value) - i32::from(min) * scale;
                        offset >= 0
                            && i32::from(*value) <= i32::from(max) * scale
                            && offset % (i32::from(step) * scale) == 0
                    })
                });
                let first = common.next()?;
                let second = common.next()?;
                (
                    i16::from(first),
                    i16::from(common.next_back().unwrap_or(second)),
                    u16::from(second - first),
                )
            }
            _ => return None,
        };
        let limits = Self {
            minimum_tenths: min.try_into().ok()?,
            maximum_tenths: max.try_into().ok()?,
            increment_tenths: step.try_into().ok()?,
        };
        (min < max && limits.contains(limits.maximum_tenths)).then_some(limits)
    }

    pub fn contains(self, tenths: u8) -> bool {
        super::control::on_grid(
            i16::from(tenths),
            i16::from(self.minimum_tenths),
            i16::from(self.maximum_tenths),
            u16::from(self.increment_tenths),
        )
    }
}
