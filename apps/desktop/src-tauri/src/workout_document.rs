//! Versioned native wire adapter. Training rules stay in the dependency-free core.
use serde::{Deserialize, Serialize};
use training_core::workout::{self as core, Workout};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkoutDocument {
    pub header: HeaderDocument,
    pub nodes: Vec<NodeDocument>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct HeaderDocument {
    pub version: u16,
    pub id: String,
    pub name: String,
    pub sport: SportDocument,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SportDocument {
    Cycling,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NodeDocument {
    Step(StepDocument),
    Repeat(RepeatDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RepeatDocument {
    pub id: String,
    pub count: u32,
    pub children: Vec<NodeDocument>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepDocument {
    pub id: String,
    pub prescription: PrescriptionDocument,
    pub label: String,
    pub notes: String,
    pub cadence_rpm: Option<BandDocument>,
    pub cues: Vec<CueDocument>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PrescriptionDocument {
    Constant(ConstantDocument),
    TimedPowerRamp(RampDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ConstantDocument {
    pub end: EndDocument,
    pub target: TargetDocument,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RampDocument {
    #[ts(type = "number")]
    pub duration_ms: u64,
    pub endpoints: EndpointsDocument,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EndDocument {
    TimeMs(#[ts(type = "number")] u64),
    DistanceMm(#[ts(type = "number")] u64),
    Manual,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TargetDocument {
    Open,
    Power(PowerDocument),
    HeartRate(HeartRateDocument),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PowerDocument {
    Watts(BandDocument),
    FtpBasisPoints(BandDocument),
    Zone(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HeartRateDocument {
    Bpm(BandDocument),
    MaxHrBasisPoints(BandDocument),
    Zone(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EndpointsDocument {
    Watts(RampEndpointsDocument),
    FtpBasisPoints(RampEndpointsDocument),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RampEndpointsDocument {
    pub from: u32,
    pub to: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CueDocument {
    pub timing: CueTimingDocument,
    pub text: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CueTimingDocument {
    Entry,
    AtMs(#[ts(type = "number")] u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentError {
    TooLarge,
    MalformedDocument,
    Validation(core::ValidationError),
}
impl WorkoutDocument {
    /// Bound bytes before decoding. serde_json's recursion guard remains enabled.
    pub fn decode_json(document: &str) -> Result<Workout, DocumentError> {
        if document.len() > core::MAX_DOCUMENT_BYTES {
            return Err(DocumentError::TooLarge);
        }
        serde_json::from_str::<Self>(document)
            .map_err(|_| DocumentError::MalformedDocument)?
            .into_core()
    }
    fn into_core(self) -> Result<Workout, DocumentError> {
        Workout::validate(core::WorkoutDraft {
            header: core::Header {
                version: self.header.version,
                id: self.header.id,
                name: self.header.name,
                sport: match self.header.sport {
                    SportDocument::Cycling => core::Sport::Cycling,
                },
            },
            nodes: self
                .nodes
                .into_iter()
                .map(NodeDocument::into_core)
                .collect(),
        })
        .map_err(DocumentError::Validation)
    }
    pub fn encode_json(workout: &Workout) -> Result<String, DocumentError> {
        let document = serde_json::to_string(&Self::from(workout))
            .map_err(|_| DocumentError::MalformedDocument)?;
        if document.len() > core::MAX_DOCUMENT_BYTES {
            return Err(DocumentError::TooLarge);
        }
        Ok(document)
    }
}
impl From<EndDocument> for core::EndCondition {
    fn from(value: EndDocument) -> Self {
        match value {
            EndDocument::TimeMs(value) => Self::TimeMs(value),
            EndDocument::DistanceMm(value) => Self::DistanceMm(value),
            EndDocument::Manual => Self::Manual,
        }
    }
}
impl From<core::EndCondition> for EndDocument {
    fn from(value: core::EndCondition) -> Self {
        match value {
            core::EndCondition::TimeMs(value) => Self::TimeMs(value),
            core::EndCondition::DistanceMm(value) => Self::DistanceMm(value),
            core::EndCondition::Manual => Self::Manual,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct BandDocument {
    pub lower: u32,
    pub upper: u32,
}
impl From<BandDocument> for core::Band {
    fn from(value: BandDocument) -> Self {
        Self {
            lower: value.lower,
            upper: value.upper,
        }
    }
}
impl From<core::Band> for BandDocument {
    fn from(value: core::Band) -> Self {
        Self {
            lower: value.lower,
            upper: value.upper,
        }
    }
}
impl NodeDocument {
    fn into_core(self) -> core::NodeDraft {
        match self {
            Self::Repeat(value) => core::NodeDraft::Repeat {
                id: value.id,
                count: value.count,
                children: value.children.into_iter().map(Self::into_core).collect(),
            },
            Self::Step(value) => core::NodeDraft::Step(core::Step {
                id: value.id,
                prescription: value.prescription.into_core(),
                label: value.label,
                notes: value.notes,
                cadence_rpm: value.cadence_rpm.map(Into::into),
                cues: value
                    .cues
                    .into_iter()
                    .map(|cue| core::Cue {
                        text: cue.text,
                        timing: match cue.timing {
                            CueTimingDocument::Entry => core::CueTiming::Entry,
                            CueTimingDocument::AtMs(offset) => core::CueTiming::AtMs(offset),
                        },
                    })
                    .collect(),
            }),
        }
    }
    fn from_core(node: &core::Node, workout: &Workout) -> Self {
        match node {
            core::Node::Repeat {
                id,
                count,
                children,
            } => Self::Repeat(RepeatDocument {
                id: id.clone(),
                count: *count,
                children: children
                    .iter()
                    .map(|node| Self::from_core(node, workout))
                    .collect(),
            }),
            core::Node::Step(index) => {
                let step = &workout.steps()[index.get()];
                Self::Step(StepDocument {
                    id: step.id.clone(),
                    prescription: PrescriptionDocument::from(&step.prescription),
                    label: step.label.clone(),
                    notes: step.notes.clone(),
                    cadence_rpm: step.cadence_rpm.map(Into::into),
                    cues: step
                        .cues
                        .iter()
                        .map(|cue| CueDocument {
                            text: cue.text.clone(),
                            timing: match cue.timing {
                                core::CueTiming::Entry => CueTimingDocument::Entry,
                                core::CueTiming::AtMs(offset) => CueTimingDocument::AtMs(offset),
                            },
                        })
                        .collect(),
                })
            }
        }
    }
}
impl PrescriptionDocument {
    fn into_core(self) -> core::Prescription {
        match self {
            Self::Constant(value) => core::Prescription::Constant {
                end: value.end.into(),
                target: match value.target {
                    TargetDocument::Open => core::Target::Open,
                    TargetDocument::Power(value) => core::Target::Power(match value {
                        PowerDocument::Watts(band) => core::PowerTarget::Watts(band.into()),
                        PowerDocument::FtpBasisPoints(band) => {
                            core::PowerTarget::FtpBasisPoints(band.into())
                        }
                        PowerDocument::Zone(id) => core::PowerTarget::Zone(id),
                    }),
                    TargetDocument::HeartRate(value) => core::Target::HeartRate(match value {
                        HeartRateDocument::Bpm(band) => core::HeartRateTarget::Bpm(band.into()),
                        HeartRateDocument::MaxHrBasisPoints(band) => {
                            core::HeartRateTarget::MaxHrBasisPoints(band.into())
                        }
                        HeartRateDocument::Zone(id) => core::HeartRateTarget::Zone(id),
                    }),
                },
            },
            Self::TimedPowerRamp(value) => core::Prescription::TimedPowerRamp {
                duration_ms: value.duration_ms,
                endpoints: match value.endpoints {
                    EndpointsDocument::Watts(value) => core::PowerEndpoints::Watts {
                        from: value.from,
                        to: value.to,
                    },
                    EndpointsDocument::FtpBasisPoints(value) => {
                        core::PowerEndpoints::FtpBasisPoints {
                            from: value.from,
                            to: value.to,
                        }
                    }
                },
            },
        }
    }
}
impl From<&core::Prescription> for PrescriptionDocument {
    fn from(value: &core::Prescription) -> Self {
        match value {
            core::Prescription::Constant { end, target } => Self::Constant(ConstantDocument {
                end: (*end).into(),
                target: match target {
                    core::Target::Open => TargetDocument::Open,
                    core::Target::Power(value) => TargetDocument::Power(match value {
                        core::PowerTarget::Watts(band) => PowerDocument::Watts((*band).into()),
                        core::PowerTarget::FtpBasisPoints(band) => {
                            PowerDocument::FtpBasisPoints((*band).into())
                        }
                        core::PowerTarget::Zone(id) => PowerDocument::Zone(id.clone()),
                    }),
                    core::Target::HeartRate(value) => TargetDocument::HeartRate(match value {
                        core::HeartRateTarget::Bpm(band) => HeartRateDocument::Bpm((*band).into()),
                        core::HeartRateTarget::MaxHrBasisPoints(band) => {
                            HeartRateDocument::MaxHrBasisPoints((*band).into())
                        }
                        core::HeartRateTarget::Zone(id) => HeartRateDocument::Zone(id.clone()),
                    }),
                },
            }),
            core::Prescription::TimedPowerRamp {
                duration_ms,
                endpoints,
            } => Self::TimedPowerRamp(RampDocument {
                duration_ms: *duration_ms,
                endpoints: match *endpoints {
                    core::PowerEndpoints::Watts { from, to } => {
                        EndpointsDocument::Watts(RampEndpointsDocument { from, to })
                    }
                    core::PowerEndpoints::FtpBasisPoints { from, to } => {
                        EndpointsDocument::FtpBasisPoints(RampEndpointsDocument { from, to })
                    }
                },
            }),
        }
    }
}
impl From<&Workout> for WorkoutDocument {
    fn from(workout: &Workout) -> Self {
        let header = workout.header();
        Self {
            header: HeaderDocument {
                version: header.version,
                id: header.id.clone(),
                name: header.name.clone(),
                sport: match header.sport {
                    core::Sport::Cycling => SportDocument::Cycling,
                },
            },
            nodes: workout
                .nodes()
                .iter()
                .map(|node| NodeDocument::from_core(node, workout))
                .collect(),
        }
    }
}
#[cfg(test)]
mod tests;
