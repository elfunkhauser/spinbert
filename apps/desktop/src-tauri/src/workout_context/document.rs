use super::*;
use crate::{
    storage::athlete::BandDocument,
    workout_document::EndDocument,
    workout_preflight::{ErgChoiceDocument, StepPowerPreview, TargetPowerRange},
};
use serde::{Deserialize, Serialize};
use training_core::workout::{ResolvedPrescription, ResolvedTarget};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ContextDocument {
    pub version: u16,
    pub resolution_version: u16,
    pub activity_id: String,
    pub execution_id: String,
    pub prepared_at_utc_ms: String,
    pub workout: WorkoutDocument,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heart_rate_mode: bool,
    pub athlete: SettingsDocument,
    pub steps: Vec<ResolvedStepDocument>,
    pub occurrences: Vec<usize>,
    pub setup: SetupDocument,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SetupDocument {
    Guidance,
    Erg(ErgSetupDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ErgSetupDocument {
    pub binding: BindingDocument,
    pub preview: PreviewDocument,
    pub approximation_accepted: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct BindingDocument {
    pub device_id: String,
    pub generation: String,
    pub target_feature_bits: u32,
    pub range: TargetPowerRange,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PreviewDocument {
    pub range: TargetPowerRange,
    pub steps: Vec<StepPowerPreview>,
    pub maximum_error_milliwatts: u32,
}
impl From<&ErgPreview> for PreviewDocument {
    fn from(value: &ErgPreview) -> Self {
        Self {
            range: value.range(),
            steps: value.steps().to_vec(),
            maximum_error_milliwatts: value.maximum_error_milliwatts(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ResolvedStepDocument {
    Constant(ConstantDocument),
    TimedPowerRamp(RampDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConstantDocument {
    pub end: EndDocument,
    pub target: ResolvedTargetDocument,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RampDocument {
    pub duration_ms: u64,
    pub from_milliwatts: u32,
    pub to_milliwatts: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ResolvedTargetDocument {
    Open,
    Power(PowerDocument),
    HeartRate(HeartRateDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PowerDocument {
    pub band_milliwatts: BandDocument,
    pub choice: ErgChoiceDocument,
    pub setpoint_milliwatts: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct HeartRateDocument {
    pub band_millibpm: BandDocument,
}
impl From<&ResolvedPrescription> for ResolvedStepDocument {
    fn from(value: &ResolvedPrescription) -> Self {
        match *value {
            ResolvedPrescription::Constant { end, target } => Self::Constant(ConstantDocument {
                end: end.into(),
                target: match target {
                    ResolvedTarget::Open => ResolvedTargetDocument::Open,
                    ResolvedTarget::Power {
                        band_milliwatts,
                        choice,
                        setpoint_milliwatts,
                    } => ResolvedTargetDocument::Power(PowerDocument {
                        band_milliwatts: band_milliwatts.into(),
                        choice: choice.into(),
                        setpoint_milliwatts,
                    }),
                    ResolvedTarget::HeartRate { band_millibpm } => {
                        ResolvedTargetDocument::HeartRate(HeartRateDocument {
                            band_millibpm: band_millibpm.into(),
                        })
                    }
                },
            }),
            ResolvedPrescription::TimedPowerRamp {
                duration_ms,
                from_milliwatts,
                to_milliwatts,
            } => Self::TimedPowerRamp(RampDocument {
                duration_ms,
                from_milliwatts,
                to_milliwatts,
            }),
        }
    }
}
impl From<&PreparedContext> for ContextDocument {
    fn from(value: &PreparedContext) -> Self {
        Self {
            version: 1,
            resolution_version: value.plan.algorithm_version(),
            activity_id: value.activity_id.clone(),
            execution_id: value.execution_id.clone(),
            prepared_at_utc_ms: value.plan.prepared_at_utc_ms().to_string(),
            workout: WorkoutDocument::from(value.plan.workout()),
            heart_rate_mode: value.plan.heart_rate_mode(),
            athlete: SettingsDocument::from(value.plan.settings()),
            steps: value.plan.steps().iter().map(Into::into).collect(),
            occurrences: value
                .plan
                .occurrences()
                .iter()
                .map(|occurrence| occurrence.get())
                .collect(),
            setup: match &value.setup {
                Setup::Guidance => SetupDocument::Guidance,
                Setup::Erg {
                    bound,
                    approximation_accepted,
                } => SetupDocument::Erg(ErgSetupDocument {
                    binding: bound.binding.clone(),
                    preview: PreviewDocument::from(&bound.preview),
                    approximation_accepted: *approximation_accepted,
                }),
            },
        }
    }
}
