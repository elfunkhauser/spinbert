use super::{BoundaryReason, ExecutionFact, PauseReason, execution_id, payload};
use serde_json::json;

#[test]
fn stable_fact_encoding_preserves_nominal_observed_and_active_times_and_distance_provenance() {
    let value = payload(
        "execution",
        &ExecutionFact::Advanced {
            first_ordinal: 2,
            last_ordinal: 8000,
            reason: BoundaryReason::Time,
            active_start_ms: 12000,
            at_ms: 61200,
            observed_at_ms: 62200,
            missed_cues: 300,
            covered_mm: 1000000,
            calculated: true,
        },
        10000,
    );
    assert_eq!(
        value,
        json!({"version":1,"kind":"workout","executionId":"execution","fact":{
            "action":"advanced","firstOrdinal":2,"lastOrdinal":8000,"reason":"time",
            "activeStartMs":12000,"atMs":51200,"observedAtMs":52200,
            "missedCues":300,"coveredMm":1000000,"calculated":true
        }})
    );
    assert_eq!(execution_id(&value).as_deref(), Some("execution"));
    let longest_id = "\\\"".repeat(64);
    let mut largest = value;
    largest["executionId"] = json!(longest_id);
    assert!(largest.to_string().len() < 4096);
}

#[test]
fn every_fact_round_trips_and_unknown_semantics_fail() {
    let mut facts = vec![
        ExecutionFact::Started { at_ms: 200 },
        ExecutionFact::CueDue {
            ordinal: 0,
            cue_index: 15,
        },
        ExecutionFact::Resumed { at_ms: 300 },
        ExecutionFact::OverrideStarted {
            ordinal: 1,
            milliwatts: 180750,
        },
        ExecutionFact::OverrideEnded { ordinal: 1 },
        ExecutionFact::Completed {
            at_ms: 400,
            observed_at_ms: 500,
        },
        ExecutionFact::Stopped { at_ms: 600 },
    ];
    for reason in [
        PauseReason::User,
        PauseReason::Recording,
        PauseReason::ManualMode,
        PauseReason::Sleep,
        PauseReason::StorageFailure,
        PauseReason::InputFailure,
        PauseReason::ControlLoss,
        PauseReason::DistanceUnavailable,
    ] {
        facts.push(ExecutionFact::Paused { reason, at_ms: 300 });
    }
    for fact in facts {
        let value = payload("e", &fact, 100);
        assert_eq!(execution_id(&value).as_deref(), Some("e"));
        let mut unknown = value.clone();
        unknown["fact"]["extra"] = json!(1);
        assert_eq!(execution_id(&unknown), None);
    }
    let mut value = payload("e", &ExecutionFact::Started { at_ms: 200 }, 100);
    assert_eq!(value["fact"], json!({"action":"started","atMs":100}));
    for (field, invalid) in [
        ("version", json!(2)),
        ("kind", json!("timer")),
        ("executionId", json!("")),
    ] {
        let mut invalid_value = value.clone();
        invalid_value[field] = invalid;
        assert_eq!(execution_id(&invalid_value), None);
    }
    value["fact"]["action"] = json!("future_semantics");
    assert_eq!(execution_id(&value), None);
}
