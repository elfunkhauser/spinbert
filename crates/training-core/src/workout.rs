//! Vendor-neutral workout authoring and validation. Wire formats belong to adapters.
mod compile;
mod execution;
mod resolve;
mod settings;
mod validate;
pub use execution::{
    ActiveWorkoutCue, BoundaryReason, CursorToken, Demand, Execution, ExecutionChange,
    ExecutionError, ExecutionFact, ExecutionMode, ExecutionSnapshot, ExecutionState, PauseReason,
    Progress, WorkoutIntent,
};
pub use resolve::{
    ErgChoice, ErgSelection, ResolveError, ResolveErrorKind, ResolvedPrescription, ResolvedTarget,
    ResolvedWorkout,
};
pub use settings::{AthleteSettings, AthleteSettingsDraft, Zone, ZoneBand};

pub(super) const MAX_POWER_WATTS: u32 = 5000;
pub(crate) const MAX_FTP_WATTS: u32 = 2000;
pub const MAX_POWER_BASIS_POINTS: u32 = 100_000;
pub(super) const MAX_HR_BPM: u32 = 300;
pub(super) const MIN_HR_BASIS_POINTS: u32 = 100;
pub(super) const MAX_HR_BASIS_POINTS: u32 = 10_000;
pub const MAX_AUTHORED_NODES: usize = 2048;
pub const MAX_AUTHORED_CUES: u64 = 256;
pub const WORKOUT_CUE_DISPLAY_MS: u64 = 10_000;
pub const MAX_REPEAT_COUNT: u32 = 100;
pub const RESOLUTION_VERSION: u16 = 1;

/// Requires a nonblank identifier of at most 128 bytes.
pub fn check_id(value: &str) -> Result<(), ValidationErrorKind> {
    if value.trim().is_empty() {
        return Err(ValidationErrorKind::Empty);
    }
    if value.len() > 128 {
        return Err(ValidationErrorKind::Limit { maximum: 128 });
    }
    Ok(())
}

pub const DOCUMENT_VERSION: u16 = 1;
pub const MAX_WORKOUT_NAME_CHARS: usize = 120;
pub const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;
pub const MAX_CONTEXT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sport {
    Cycling,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub version: u16,
    pub id: String,
    pub name: String,
    pub sport: Sport,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkoutDraft {
    pub header: Header,
    pub nodes: Vec<NodeDraft>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeDraft {
    Step(Step),
    Repeat {
        id: String,
        count: u32,
        children: Vec<NodeDraft>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    pub lower: u32,
    pub upper: u32,
}
impl Band {
    pub(super) fn check(self, minimum: u32, maximum: u32) -> Result<(), ValidationErrorKind> {
        if self.lower > self.upper {
            return Err(ValidationErrorKind::InvertedBand);
        }
        if self.lower < minimum || self.upper > maximum {
            return Err(ValidationErrorKind::Range {
                minimum: u64::from(minimum),
                maximum: u64::from(maximum),
            });
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    pub prescription: Prescription,
    pub label: String,
    pub notes: String,
    pub cadence_rpm: Option<Band>,
    pub cues: Vec<Cue>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prescription {
    Constant {
        end: EndCondition,
        target: Target,
    },
    TimedPowerRamp {
        duration_ms: u64,
        endpoints: PowerEndpoints,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCondition {
    TimeMs(u64),
    DistanceMm(u64),
    Manual,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Open,
    Power(PowerTarget),
    HeartRate(HeartRateTarget),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerTarget {
    Watts(Band),
    FtpBasisPoints(Band),
    Zone(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartRateTarget {
    Bpm(Band),
    MaxHrBasisPoints(Band),
    Zone(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEndpoints {
    Watts { from: u32, to: u32 },
    FtpBasisPoints { from: u32, to: u32 },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub timing: CueTiming,
    pub text: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueTiming {
    Entry,
    AtMs(u64),
}
impl CueTiming {
    pub fn offset_ms(self) -> u64 {
        match self {
            Self::Entry => 0,
            Self::AtMs(offset) => offset,
        }
    }
}

/// Canonical leaves reference the one authored step table, never repeated text copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Step(StepIndex),
    Repeat {
        id: String,
        count: u32,
        children: Vec<Node>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepIndex(usize);
impl StepIndex {
    pub fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub occurrences: u64,
    pub timed_ms: u64,
    pub distance_mm: u64,
    pub manual_occurrences: u64,
    pub cue_firings: u64,
}

/// Created only by validation; adapters can inspect but cannot mutate its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workout {
    header: Header,
    nodes: Vec<Node>,
    steps: Vec<Step>,
    summary: Summary,
}
impl Workout {
    /// Ordered step references, using the same bounded expansion as execution.
    pub fn step_sequence(&self) -> Vec<StepIndex> {
        compile::expand(self.nodes())
    }

    pub fn validate(draft: WorkoutDraft) -> Result<Self, ValidationError> {
        validate::workout(draft)
    }
    pub fn resolve(
        self,
        settings: AthleteSettings,
        prepared_at_utc_ms: i64,
        selections: Vec<ErgSelection>,
    ) -> Result<ResolvedWorkout, ResolveError> {
        resolve::workout(
            self,
            settings,
            prepared_at_utc_ms,
            resolve::TargetMode::Authored(selections),
        )
    }
    pub fn resolve_by_heart_rate(
        self,
        settings: AthleteSettings,
        prepared_at_utc_ms: i64,
    ) -> Result<ResolvedWorkout, ResolveError> {
        resolve::workout(
            self,
            settings,
            prepared_at_utc_ms,
            resolve::TargetMode::HeartRate,
        )
    }
    /// Number of ordered absolute HR zones needed to ride without a maximum HR.
    pub fn required_heart_rate_zones(&self) -> Option<usize> {
        self.steps().iter().try_fold(0, |count, step| {
            let (_, zone) = resolve::heart_rate_zone(&step.prescription)?;
            Some(count.max(zone + 1))
        })
    }
    pub fn header(&self) -> &Header {
        &self.header
    }
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
    pub fn summary(&self) -> Summary {
        self.summary
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    /// Zero-based positions through the authored node tree; empty for document fields.
    pub path: Vec<usize>,
    pub field: &'static str,
    pub kind: ValidationErrorKind,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationErrorKind {
    UnsupportedVersion,
    Empty,
    DuplicateId,
    InvertedBand,
    InvalidCueOffset,
    MixedZoneBasis,
    OverlappingZones,
    Range { minimum: u64, maximum: u64 },
    Limit { maximum: u64 },
}
