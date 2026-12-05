//! Versioned storage adapter. Domain facts carry no serialization dependency.
use serde::{Deserialize, Serialize};
use training_core::workout::{BoundaryReason, ExecutionFact, PauseReason};

#[derive(Serialize, Deserialize)]
#[serde(remote = "PauseReason", rename_all = "snake_case")]
enum PauseDocument {
    User,
    Recording,
    ManualMode,
    Sleep,
    StorageFailure,
    InputFailure,
    ControlLoss,
    DistanceUnavailable,
}
#[derive(Serialize, Deserialize)]
#[serde(remote = "BoundaryReason", rename_all = "snake_case")]
enum BoundaryDocument {
    Time,
    Distance,
    Manual,
}
#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ExecutionFact",
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FactDocument {
    Started {
        at_ms: u64,
    },
    Advanced {
        first_ordinal: usize,
        last_ordinal: usize,
        #[serde(with = "BoundaryDocument")]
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
        #[serde(with = "PauseDocument")]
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
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EventDocument {
    version: u8,
    kind: String,
    execution_id: String,
    #[serde(with = "FactDocument")]
    fact: ExecutionFact,
}

pub(crate) fn payload(
    execution_id: &str,
    fact: &ExecutionFact,
    activity_start_ms: u64,
) -> serde_json::Value {
    let mut fact = fact.clone();
    match &mut fact {
        ExecutionFact::Advanced {
            at_ms,
            observed_at_ms,
            ..
        }
        | ExecutionFact::Completed {
            at_ms,
            observed_at_ms,
        } => {
            *at_ms = at_ms.saturating_sub(activity_start_ms);
            *observed_at_ms = observed_at_ms.saturating_sub(activity_start_ms);
        }
        ExecutionFact::RampEnded { at_ms, .. }
        | ExecutionFact::Started { at_ms }
        | ExecutionFact::Paused { at_ms, .. }
        | ExecutionFact::Resumed { at_ms }
        | ExecutionFact::Stopped { at_ms } => *at_ms = at_ms.saturating_sub(activity_start_ms),
        ExecutionFact::CueDue { .. }
        | ExecutionFact::OverrideStarted { .. }
        | ExecutionFact::OverrideEnded { .. } => {}
    }
    serde_json::to_value(EventDocument {
        version: 1,
        kind: "workout".into(),
        execution_id: execution_id.into(),
        fact,
    })
    .expect("workout facts contain only validated strings and integers")
}

pub(crate) fn decode(value: &serde_json::Value) -> Option<(String, ExecutionFact)> {
    let document = EventDocument::deserialize(value).ok()?;
    if document.version != 1 || document.kind != "workout" {
        return None;
    }
    training_core::workout::Execution::validate_id(&document.execution_id).ok()?;
    Some((document.execution_id, document.fact))
}
pub(crate) fn execution_id(value: &serde_json::Value) -> Option<String> {
    decode(value).map(|(id, _)| id)
}

#[cfg(test)]
mod tests;
