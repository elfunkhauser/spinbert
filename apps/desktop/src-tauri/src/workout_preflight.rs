//! Bridge the immutable workout plan to the declared FTMS command grid. No I/O.
use crate::storage::athlete::BandDocument;
use serde::{Deserialize, Serialize};
use training_core::{
    ftms::{FtmsError, control::PowerRange, power_preview::PowerPreview, procedure::Capabilities},
    workout::{ErgChoice, ResolvedPrescription, ResolvedTarget, ResolvedWorkout},
};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TargetPowerRange {
    pub minimum_watts: i16,
    pub maximum_watts: i16,
    pub increment_watts: u16,
}
impl From<PowerRange> for TargetPowerRange {
    fn from(value: PowerRange) -> Self {
        Self {
            minimum_watts: value.minimum_watts,
            maximum_watts: value.maximum_watts,
            increment_watts: value.increment_watts,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ErgChoiceDocument {
    Midpoint,
    ManualMilliwatts(u32),
}
impl From<ErgChoice> for ErgChoiceDocument {
    fn from(value: ErgChoice) -> Self {
        match value {
            ErgChoice::Midpoint => Self::Midpoint,
            ErgChoice::ManualMilliwatts(value) => Self::ManualMilliwatts(value),
        }
    }
}
impl From<ErgChoiceDocument> for ErgChoice {
    fn from(value: ErgChoiceDocument) -> Self {
        match value {
            ErgChoiceDocument::Midpoint => Self::Midpoint,
            ErgChoiceDocument::ManualMilliwatts(value) => Self::ManualMilliwatts(value),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandPowerPreview {
    pub requested_milliwatts: u32,
    pub command_watts: i16,
    pub error_milliwatts: i32,
}
impl From<PowerPreview> for CommandPowerPreview {
    fn from(value: PowerPreview) -> Self {
        Self {
            requested_milliwatts: value.requested_milliwatts,
            command_watts: value.command_watts,
            error_milliwatts: value.error_milliwatts,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PointPowerPreview {
    pub step_id: String,
    pub resolved_band_milliwatts: BandDocument,
    pub choice: ErgChoiceDocument,
    pub power: CommandPowerPreview,
    pub outside_authored_band: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RampPowerPreview {
    pub step_id: String,
    pub from: CommandPowerPreview,
    pub to: CommandPowerPreview,
    pub maximum_error_milliwatts: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StepPowerPreview {
    Point(PointPowerPreview),
    Ramp(RampPowerPreview),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ErgPreview {
    range: TargetPowerRange,
    steps: Vec<StepPowerPreview>,
    maximum_error_milliwatts: u32,
}
impl ErgPreview {
    pub fn range(&self) -> TargetPowerRange {
        self.range
    }
    pub fn steps(&self) -> &[StepPowerPreview] {
        &self.steps
    }
    pub fn maximum_error_milliwatts(&self) -> u32 {
        self.maximum_error_milliwatts
    }
    pub fn requires_approximation(&self) -> bool {
        self.maximum_error_milliwatts > 0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreflightErrorKind {
    PowerUnsupported,
    PowerRangeUnavailable,
    InvalidRange,
    OutOfRange,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightError {
    pub step_id: Option<String>,
    pub kind: PreflightErrorKind,
}
impl PreflightError {
    fn from_protocol(step_id: &str, error: FtmsError) -> Self {
        Self {
            step_id: Some(step_id.into()),
            kind: if error == FtmsError::InvalidRange {
                PreflightErrorKind::InvalidRange
            } else {
                PreflightErrorKind::OutOfRange
            },
        }
    }
}

pub fn preview_workout(
    plan: &ResolvedWorkout,
    capabilities: Capabilities,
) -> Result<ErgPreview, PreflightError> {
    if !capabilities.features.targets_power() {
        return Err(PreflightError {
            step_id: None,
            kind: PreflightErrorKind::PowerUnsupported,
        });
    }
    let range = capabilities.power_range.ok_or(PreflightError {
        step_id: None,
        kind: PreflightErrorKind::PowerRangeUnavailable,
    })?;
    if !range.contains(range.minimum_watts) {
        return Err(PreflightError {
            step_id: None,
            kind: PreflightErrorKind::InvalidRange,
        });
    }
    let mut steps = Vec::new();
    let mut maximum_error_milliwatts = 0;
    for (authored, resolved) in plan.workout().steps().iter().zip(plan.steps()) {
        let preview = |desired| {
            range
                .preview_milliwatts(desired)
                .map_err(|error| PreflightError::from_protocol(&authored.id, error))
        };
        match *resolved {
            ResolvedPrescription::Constant {
                target:
                    ResolvedTarget::Power {
                        band_milliwatts,
                        choice,
                        setpoint_milliwatts,
                    },
                ..
            } => {
                let power = preview(setpoint_milliwatts)?;
                let proposed = i64::from(power.command_watts) * 1000;
                maximum_error_milliwatts =
                    maximum_error_milliwatts.max(power.error_milliwatts.unsigned_abs());
                steps.push(StepPowerPreview::Point(PointPowerPreview {
                    step_id: authored.id.clone(),
                    resolved_band_milliwatts: band_milliwatts.into(),
                    choice: choice.into(),
                    power: power.into(),
                    outside_authored_band: proposed < i64::from(band_milliwatts.lower)
                        || proposed > i64::from(band_milliwatts.upper),
                }));
            }
            ResolvedPrescription::TimedPowerRamp {
                from_milliwatts,
                to_milliwatts,
                ..
            } => {
                let from = preview(from_milliwatts)?;
                let to = preview(to_milliwatts)?;
                let error = range
                    .ramp_error_bound_milliwatts(from_milliwatts, to_milliwatts)
                    .map_err(|error| PreflightError::from_protocol(&authored.id, error))?;
                maximum_error_milliwatts = maximum_error_milliwatts.max(error);
                steps.push(StepPowerPreview::Ramp(RampPowerPreview {
                    step_id: authored.id.clone(),
                    from: from.into(),
                    to: to.into(),
                    maximum_error_milliwatts: error,
                }));
            }
            ResolvedPrescription::Constant {
                target: ResolvedTarget::Open | ResolvedTarget::HeartRate { .. },
                ..
            } => {}
        }
    }
    Ok(ErgPreview {
        range: range.into(),
        steps,
        maximum_error_milliwatts,
    })
}
#[cfg(test)]
mod tests;
