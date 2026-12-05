use crate::sources::SelectionUpdate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionMode {
    Guidance,
    Erg,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    User,
    Recording,
    ManualMode,
    Sleep,
    StorageFailure,
    InputFailure,
    ControlLoss,
    DistanceUnavailable,
}
impl PauseReason {
    pub fn follows_ride(self) -> bool {
        match self {
            Self::Recording | Self::Sleep => true,
            Self::User
            | Self::ManualMode
            | Self::StorageFailure
            | Self::InputFailure
            | Self::ControlLoss
            | Self::DistanceUnavailable => false,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionState {
    Running,
    Paused(PauseReason),
    Completed { at_ms: u64 },
    Stopped,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorToken {
    pub(super) execution_id: String,
    pub(super) revision: u64,
}
impl CursorToken {
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demand {
    PowerMilliwatts(u32),
    /// Discard unsent workout targets and keep the trainer's active setting.
    ReleaseWorkoutControl,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryReason {
    Time,
    Distance,
    Manual,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionFact {
    Started {
        at_ms: u64,
    },
    Advanced {
        first_ordinal: usize,
        last_ordinal: usize,
        reason: BoundaryReason,
        active_start_ms: u64,
        at_ms: u64,
        observed_at_ms: u64,
        missed_cues: usize,
        covered_mm: u64,
        calculated: bool,
    },
    RampEnded {
        at_ms: u64,
        ordinal: usize,
        automatic: bool,
    },
    CueDue {
        ordinal: usize,
        cue_index: usize,
    },
    Paused {
        reason: PauseReason,
        at_ms: u64,
    },
    Resumed {
        at_ms: u64,
    },
    OverrideStarted {
        ordinal: usize,
        milliwatts: u32,
    },
    OverrideEnded {
        ordinal: usize,
    },
    Completed {
        at_ms: u64,
        observed_at_ms: u64,
    },
    Stopped {
        at_ms: u64,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionError {
    InvalidId,
    ClockWentBackwards,
    InvalidTransition,
    StaleCursor,
    ControlUnavailable,
    DistanceUnavailable,
    InvalidPower,
    InvalidCoverage,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWorkoutCue {
    pub step: super::StepIndex,
    pub cue_index: usize,
    pub(super) started_active_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionSnapshot {
    pub cursor: CursorToken,
    pub state: ExecutionState,
    pub mode: ExecutionMode,
    pub ordinal: Option<usize>,
    pub can_finish_ramp: bool,
    pub step_elapsed_ms: u64,
    pub active_cues: Vec<ActiveWorkoutCue>,
    pub active_ms: u64,
    pub distance_mm: u64,
    pub calculated_distance: bool,
    pub override_milliwatts: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionChange {
    pub snapshot: ExecutionSnapshot,
    pub demand: Option<Demand>,
    pub facts: Vec<ExecutionFact>,
    /// Progress may have advanced before a stale Next was rejected. Keep both facts.
    pub rejected: Option<ExecutionError>,
}
pub struct Progress<'a> {
    pub now_ms: u64,
    /// Updates from the host's one persistent canonical SourceSelector.
    pub sources: Option<&'a SelectionUpdate>,
    /// Native ownership/readiness is authoritative; HR freshness cannot satisfy this.
    pub control_ready: bool,
}
pub enum WorkoutIntent<'a> {
    Observe,
    Pause(PauseReason),
    Resume(&'a CursorToken),
    Next(&'a CursorToken),
    OverridePower {
        cursor: &'a CursorToken,
        milliwatts: u32,
    },
    Stop,
}
