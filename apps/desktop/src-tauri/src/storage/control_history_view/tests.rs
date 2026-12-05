use super::{
    ActivityStore, ControlHistoryOffsets, ControlProcedure, HistoricalEventDetail, NativeWrite,
    ProcedureOrigin, ProcedureResult, TrainerCommand, fact, procedure,
};
use crate::storage::control_history::{ControlReceipt, ProcedureConclusion, ReceiptKind};
use crate::storage::{SampleBatch, StoredEvent};
use rusqlite::Connection;
use training_core::{
    ftms::{
        control::{Features, PowerRange},
        procedure::{Capabilities, ControlSession, State},
        targets::Target,
    },
    recording::RecordingState,
};
fn baseline() -> serde_json::Value {
    let mut session = ControlSession::default();
    session
        .connected(
            1,
            Capabilities {
                features: Features {
                    measurement_bits: 0,
                    target_bits: 1 << 3,
                },
                power_range: Some(PowerRange {
                    minimum_watts: 50,
                    maximum_watts: 600,
                    increment_watts: 1,
                }),
                inclination_range: None,
                resistance_limits: None,
                simulation_limits: None,
            },
            0,
        )
        .unwrap();
    let mut snapshot = session.snapshot();
    snapshot.state = State::Owned;
    snapshot.requested_target = Some(Target::Power(183));
    snapshot.acknowledged_target = Some(Target::Power(173));
    crate::storage::events::trainer_baseline_events::payload("trainer", snapshot, true)
}
async fn saved(store: &ActivityStore, id: &str, events: Vec<StoredEvent>) {
    store.create(id.into(), 1000).await.unwrap();
    store
        .append(
            id.into(),
            SampleBatch {
                start_utc_ms: None,
                samples: vec![],
                events,
                elapsed_ms: 1000,
                active_ms: 1000,
                state: RecordingState::Completed,
                end_utc_ms: Some(2000),
            },
        )
        .await
        .unwrap();
}
fn evidence(id: &str, operation: u64) -> ControlProcedure {
    ControlProcedure {
        version: 2,
        activity_id: id.into(),
        device_id: "trainer".into(),
        generation: u64::MAX.to_string(),
        operation: operation.to_string(),
        command: TrainerCommand::Power { watts: 185 },
        origin: ProcedureOrigin::Manual,
        issued_at_ms: 10,
        issued_utc_ms: 900,
        activity_elapsed_ms: 0,
        native_write: Some(NativeWrite::Written {
            first_poll_ms: 10,
            observed_ms: 20,
        }),
        conclusion: Some(ProcedureConclusion {
            observed_ms: 1210,
            result: ProcedureResult::Acknowledged,
        }),
        receipts: vec![ControlReceipt {
            kind: ReceiptKind::Indication,
            received_ms: 1209,
            observed_ms: 1210,
            byte_length: 3,
            bytes_prefix: vec![0x80, 5, 1],
        }],
        omitted_receipts_at_least: None,
    }
}
#[tokio::test]
async fn projection_distinguishes_observations_requests_transport_and_late_ack_without_changing_measurements()
 {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("view.sqlite"))
        .await
        .unwrap();
    let event = |sequence, elapsed_ms, payload| StoredEvent {
        sequence,
        elapsed_ms,
        payload,
    };
    saved(
        &store,
        "ride",
        vec![
            event(
                1,
                0,
                serde_json::json!({"version":1,"kind":"timer","action":"Started"}),
            ),
            event(2, 0, baseline()),
            event(
                3,
                1000,
                crate::storage::events::trainer_request_events::payload(
                    "trainer",
                    u64::MAX,
                    training_core::ftms::procedure::Command::Power(185),
                ),
            ),
            event(
                4,
                1000,
                crate::storage::events::trainer_request_events::payload(
                    "trainer",
                    u64::MAX,
                    training_core::ftms::procedure::Command::Power(185),
                ),
            ),
        ],
    )
    .await;
    store
        .save_control_procedure(evidence("ride", u64::MAX))
        .await
        .unwrap();
    let page = store
        .control_history("ride".into(), ControlHistoryOffsets::default())
        .await
        .unwrap();
    let baseline = page.baseline.unwrap();
    assert_eq!(baseline.requested.as_deref(), Some("ERG 183 W"));
    assert_eq!(baseline.acknowledged.as_deref(), Some("ERG 173 W"));
    assert_eq!(page.events.len(), 2);
    assert_eq!(page.events[0].sequence, "3");
    assert!(
        matches!(&page.events[0].detail,HistoricalEventDetail::Request{command,generation,..} if command=="ERG 185 W" && generation=="18446744073709551615")
    );
    assert_eq!(page.procedures.len(), 1);
    let procedure = &page.procedures[0];
    assert_eq!(procedure.operation, "18446744073709551615");
    assert!(procedure.before_recording);
    assert_eq!(procedure.native_write, "Bluetooth write completed");
    assert_eq!(procedure.transport_observed_utc_ms.as_deref(), Some("910"));
    assert_eq!(procedure.conclusion, "Trainer acknowledged");
    assert_eq!(procedure.concluded_utc_ms.as_deref(), Some("2100"));
    assert_eq!(procedure.receipts[0].received_utc_ms, "2099");
    assert_eq!(procedure.receipts[0].prefix_hex, "80 05 01");
    let activity = store.activity("ride".into()).await.unwrap();
    assert_eq!(activity.ride.elapsed_ms, 1000);
    assert!(activity.metrics.iter().all(|metric| metric.mean.is_none()));
    assert!(
        store
            .control_history("missing".into(), ControlHistoryOffsets::default())
            .await
            .is_err()
    );
}
#[tokio::test]
async fn events_and_procedures_page_independently_and_legacy_unknown_evidence_stays_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("paging.sqlite"))
        .await
        .unwrap();
    let events = (1..=60)
        .map(|sequence| StoredEvent {
            sequence,
            elapsed_ms: sequence,
            payload: crate::storage::events::trainer_request_events::payload(
                "trainer",
                1,
                training_core::ftms::procedure::Command::Power(183),
            ),
        })
        .collect();
    saved(&store, "ride", events).await;
    for operation in 1..=51 {
        let mut value = evidence("ride", operation);
        value.version = 1;
        value.native_write = None;
        value.conclusion = None;
        value.receipts.clear();
        store.save_control_procedure(value).await.unwrap();
    }
    let first = store
        .control_history("ride".into(), ControlHistoryOffsets::default())
        .await
        .unwrap();
    assert!(first.baseline.is_none());
    assert_eq!(first.events.len(), 50);
    assert_eq!(first.procedures.len(), 50);
    assert_eq!(first.procedures[0].conclusion, "No recorded conclusion");
    assert!(!first.procedures[0].receipt_tracking);
    assert_eq!(
        first.procedures[0].native_write,
        "No transport result recorded"
    );
    let next = store
        .control_history(
            "ride".into(),
            ControlHistoryOffsets {
                events: 50,
                procedures: 50,
                workouts: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(next.events.len(), 10);
    assert_eq!(next.events[0].sequence, "51");
    assert_eq!(next.procedures.len(), 1);
    assert_eq!(next.procedures[0].operation, "51");
    let dir_connection = Connection::open(dir.path().join("paging.sqlite")).unwrap();
    dir_connection.execute("UPDATE activity_events SET payload=json_set(payload,'$.command.extra',1) WHERE activity_id='ride' AND sequence=1",[]).unwrap();
    assert!(
        store
            .control_history("ride".into(), ControlHistoryOffsets::default())
            .await
            .is_err()
    );
}
#[test]
fn receipt_time_overflow_and_unrepresentable_interval_numbers_fail_instead_of_panicking() {
    let mut value = evidence("ride", 1);
    value.issued_utc_ms = i64::MAX;
    assert!(procedure(value, 0).is_err());
    assert!(
        fact(training_core::workout::ExecutionFact::OverrideEnded {
            ordinal: usize::MAX
        })
        .is_err()
    );
}
