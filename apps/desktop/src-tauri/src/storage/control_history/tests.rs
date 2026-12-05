use super::{
    ActivityStore, Connection, ControlProcedure, ControlReceipt, Fault, NativeWrite,
    ProcedureConclusion, ProcedureOrigin, ProcedureResult, ReceiptKind, StoreError, TrainerCommand,
    WriteObservation, WriteResult,
};
use crate::storage::{SampleBatch, database::SCHEMAS};
use training_core::recording::RecordingState;

fn procedure() -> ControlProcedure {
    ControlProcedure {
        version: 1,
        activity_id: "ride".into(),
        device_id: "trainer".into(),
        generation: u64::MAX.to_string(),
        operation: "2".into(),
        command: TrainerCommand::Stop,
        origin: ProcedureOrigin::Manual,
        issued_at_ms: 100,
        issued_utc_ms: 1_000,
        activity_elapsed_ms: 50,
        native_write: None,
        conclusion: None,
        receipts: vec![],
        omitted_receipts_at_least: None,
    }
}
#[tokio::test]
async fn late_stop_evidence_survives_restart_and_never_changes_ride_duration_or_next_ride() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("test.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.create("ride".into(), 950).await.unwrap();
    store
        .append(
            "ride".into(),
            SampleBatch {
                start_utc_ms: None,
                samples: vec![],
                events: vec![],
                elapsed_ms: 50,
                active_ms: 50,
                state: RecordingState::Completed,
                end_utc_ms: Some(1_000),
            },
        )
        .await
        .unwrap();
    let ride = store.activity("ride".into()).await.unwrap();
    let mut value = procedure();
    store.save_control_procedure(value.clone()).await.unwrap();
    store.create("next".into(), 1_005).await.unwrap();
    value.native_write = Some(NativeWrite::Written {
        first_poll_ms: 101,
        observed_ms: 110,
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    value.conclusion = Some(ProcedureConclusion {
        observed_ms: 500,
        result: ProcedureResult::Acknowledged,
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    store.save_control_procedure(value.clone()).await.unwrap();
    let actual = store.activity("ride".into()).await.unwrap();
    assert_eq!(actual.ride.elapsed_ms, ride.ride.elapsed_ms);
    assert_eq!(actual.ride.active_ms, ride.ride.active_ms);
    let observer = Connection::open(&path).unwrap();
    let stored: (i64, i64, i64) = observer
        .query_row(
            "SELECT end_utc_ms,sample_sequence,event_sequence FROM activities WHERE id='ride'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored, (1_000, 0, 0));
    drop(observer);
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value.clone()]
    );
    assert!(
        store
            .with_database(|db| db.control_procedures("next", 0))
            .await
            .unwrap()
            .is_empty()
    );
    store.close().await.unwrap();
    let reopened = ActivityStore::open(path).await.unwrap();
    assert_eq!(
        reopened
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value]
    );
    reopened.close().await.unwrap();
}
#[tokio::test]
async fn evidence_is_monotonic_and_original_command_and_origin_are_immutable() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("test.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    let mut value = procedure();
    value.native_write = Some(NativeWrite::Written {
        first_poll_ms: 101,
        observed_ms: 110,
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    for alteration in 0..5 {
        let mut changed = value.clone();
        match alteration {
            0 => changed.native_write = None,
            1 => changed.command = TrainerCommand::Power { watts: 250 },
            2 => changed.issued_at_ms = 99,
            3 => changed.origin = ProcedureOrigin::Cleanup { execution_id: None },
            _ => changed.native_write = Some(NativeWrite::Unknown),
        }
        assert_eq!(
            store.save_control_procedure(changed).await,
            Err(StoreError::InvalidData)
        );
    }
    value.conclusion = Some(ProcedureConclusion {
        observed_ms: 120,
        result: ProcedureResult::Acknowledged,
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    let mut changed = value.clone();
    changed.conclusion = None;
    assert_eq!(
        store.save_control_procedure(changed).await,
        Err(StoreError::InvalidData)
    );
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value]
    );
    store.close().await.unwrap();
}
#[test]
fn codec_rejects_invented_acknowledgements_invalid_times_counters_and_unknown_fields() {
    let mut value = procedure();
    value.native_write = Some(NativeWrite::Unknown);
    value.conclusion = Some(ProcedureConclusion {
        observed_ms: 200,
        result: ProcedureResult::Acknowledged,
    });
    assert_eq!(value.validate(), Err(StoreError::InvalidData));
    value.conclusion = Some(ProcedureConclusion {
        observed_ms: 200,
        result: ProcedureResult::Invalidated {
            reason: Fault::Interrupted,
        },
    });
    value.validate().unwrap();
    for mutation in ["unknown", "version", "counter", "time", "command"] {
        let mut document = serde_json::to_value(&value).unwrap();
        match mutation {
            "unknown" => document["ignored"] = true.into(),
            "version" => document["version"] = 3.into(),
            "counter" => document["generation"] = "01".into(),
            "time" => document["conclusion"]["observedMs"] = 99.into(),
            _ => document["command"]["watts"] = 200.into(),
        }
        assert_eq!(
            ControlProcedure::decode(&document.to_string()),
            Err(StoreError::InvalidData),
            "{mutation}"
        );
    }
    assert_eq!(
        NativeWrite::try_from(WriteObservation::Unknown).unwrap(),
        NativeWrite::Unknown
    );
    assert_eq!(
        NativeWrite::try_from(WriteObservation::Observed {
            result: WriteResult::Written,
            first_poll_ms: None,
            observed_ms: 100
        }),
        Err(StoreError::InvalidData)
    );
}

#[tokio::test]
async fn backup_restore_preserves_evidence_and_rejects_corruption_without_replacing_live_data() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    let value = procedure();
    store.save_control_procedure(value.clone()).await.unwrap();
    store.recover().await.unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    store.delete_activity("ride".into()).await.unwrap();
    assert!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap()
            .is_empty()
    );
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    store.restore(candidate).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value.clone()]
    );
    let connection = Connection::open(&backup).unwrap();
    connection
        .execute("UPDATE control_procedures SET operation='3'", [])
        .unwrap();
    drop(connection);
    assert!(store.prepare_restore(backup).await.is_err());
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value]
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn old_schema_restore_clears_absent_history_and_keeps_recovery_copy() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    for version in 1..=5 {
        store.create("ride".into(), 1).await.unwrap();
        store.save_control_procedure(procedure()).await.unwrap();
        store.recover().await.unwrap();
        let path = directory.path().join(format!("v{version}.sqlite"));
        let old = Connection::open(&path).unwrap();
        for schema in &SCHEMAS[..version as usize] {
            old.execute_batch(schema).unwrap();
        }
        drop(old);
        let candidate = store.prepare_restore(path).await.unwrap();
        let recovery = store.restore(candidate).await.unwrap();
        assert!(
            store
                .with_database(|db| db.control_procedures("ride", 0))
                .await
                .unwrap()
                .is_empty()
        );
        let preserved = Connection::open(recovery).unwrap();
        assert_eq!(
            preserved
                .query_row("SELECT count(*) FROM control_procedures", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    store.close().await.unwrap();
}
#[tokio::test]
async fn history_is_bounded_and_foreign_activity_or_workout_origins_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    assert!(store.save_control_procedure(procedure()).await.is_err());
    assert!(
        store.rides(0).await.unwrap().is_empty(),
        "idle controls never create rides"
    );
    store.create("ride".into(), 1).await.unwrap();
    let mut invalid = procedure();
    invalid.origin = ProcedureOrigin::Workout {
        execution_id: "missing".into(),
        ordinal: Some(0),
    };
    assert_eq!(
        store.save_control_procedure(invalid).await,
        Err(StoreError::InvalidData)
    );
    for operation in 1..=51 {
        let mut value = procedure();
        value.operation = operation.to_string();
        store.save_control_procedure(value).await.unwrap();
    }
    let first = store
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    assert_eq!(first.len(), 50);
    assert_eq!(first[0].operation, "1");
    assert_eq!(first[49].operation, "50");
    let next = store
        .with_database(|db| db.control_procedures("ride", 50))
        .await
        .unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].operation, "51");
    store.close().await.unwrap();
}

#[tokio::test]
async fn workout_evidence_requires_its_exact_context_activity_and_existing_occurrence() {
    use super::super::workout_contexts::{ActivityAssociation, tests::context};
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    store
        .commit_workout_context(
            context("ride", "execution", "workout", 240),
            ActivityAssociation::Create { start_utc_ms: 1 },
        )
        .await
        .unwrap();
    store.create("other".into(), 1).await.unwrap();
    let mut value = procedure();
    value.origin = ProcedureOrigin::Workout {
        execution_id: "execution".into(),
        ordinal: Some(0),
    };
    store.save_control_procedure(value.clone()).await.unwrap();
    let mut changed = value.clone();
    changed.activity_id = "other".into();
    assert_eq!(
        store.save_control_procedure(changed).await,
        Err(StoreError::InvalidData)
    );
    value.operation = "3".into();
    value.origin = ProcedureOrigin::Workout {
        execution_id: "execution".into(),
        ordinal: Some(1),
    };
    assert_eq!(
        store.save_control_procedure(value).await,
        Err(StoreError::InvalidData)
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn failed_schema_six_migration_keeps_the_original_schema_and_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v5.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..5] {
        connection.execute_batch(schema).unwrap();
    }
    connection.execute_batch("CREATE TABLE control_procedures(keep TEXT); INSERT INTO control_procedures VALUES('original');").unwrap();
    drop(connection);
    assert!(ActivityStore::open(path.clone()).await.is_err());
    let connection = Connection::open(path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    assert_eq!(
        connection
            .query_row("SELECT keep FROM control_procedures", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "original"
    );
}

#[tokio::test]
async fn invalidation_does_not_discard_a_later_native_completion() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("test.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    let mut value = procedure();
    value.conclusion = Some(ProcedureConclusion {
        observed_ms: 120,
        result: ProcedureResult::Invalidated {
            reason: Fault::Interrupted,
        },
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    value.native_write = Some(NativeWrite::Written {
        first_poll_ms: 110,
        observed_ms: 130,
    });
    store.save_control_procedure(value.clone()).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value]
    );
    store.close().await.unwrap();
}

fn receipt(received: u64, observed: u64) -> ControlReceipt {
    ControlReceipt {
        kind: ReceiptKind::Indication,
        received_ms: received,
        observed_ms: observed,
        byte_length: 3,
        bytes_prefix: vec![0x80, 8, 1],
    }
}
#[tokio::test]
async fn version_one_history_keeps_missing_receipts_and_version_two_receipts_survive_restore() {
    let legacy = procedure();
    let legacy_json = serde_json::to_string(&legacy).unwrap();
    assert!(!legacy_json.contains("receipts"));
    assert_eq!(ControlProcedure::decode(&legacy_json).unwrap(), legacy);
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    store.save_control_procedure(legacy.clone()).await.unwrap();
    let mut current = procedure();
    current.version = 2;
    current.operation = "3".into();
    current.receipts = vec![receipt(105, 110)];
    store.save_control_procedure(current.clone()).await.unwrap();
    current.receipts.push(ControlReceipt {
        kind: ReceiptKind::Status,
        received_ms: 115,
        observed_ms: 120,
        byte_length: 2,
        bytes_prefix: vec![2, 1],
    });
    store.save_control_procedure(current.clone()).await.unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.recover().await.unwrap();
    store.backup(backup.clone()).await.unwrap();
    store.delete_activity("ride".into()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    store.restore(candidate).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![legacy, current]
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn receipt_prefixes_are_append_only_and_omission_counts_cannot_regress() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    let mut value = procedure();
    value.version = 2;
    value.receipts = (0..8).map(|n| receipt(105 + n, 115 + n)).collect();
    value.omitted_receipts_at_least = Some(2);
    store.save_control_procedure(value.clone()).await.unwrap();
    for alteration in 0..3 {
        let mut changed = value.clone();
        match alteration {
            0 => changed.receipts[0].bytes_prefix[1] = 5,
            1 => {
                changed.receipts.pop();
            }
            _ => changed.omitted_receipts_at_least = Some(1),
        }
        assert_eq!(
            store.save_control_procedure(changed).await,
            Err(StoreError::InvalidData)
        );
    }
    value.omitted_receipts_at_least = Some(3);
    store.save_control_procedure(value.clone()).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap(),
        vec![value]
    );
    store.close().await.unwrap();
}
#[test]
fn receipts_validate_clock_order_prefix_lengths_versions_and_omission_bounds() {
    let mut value = procedure();
    value.version = 2;
    value.receipts = vec![receipt(90, 110)];
    // A delayed pre-issue packet remains raw evidence, never a confirmation by itself.
    value.validate().unwrap();
    for alteration in 0..7 {
        let mut changed = value.clone();
        match alteration {
            0 => changed.receipts[0].received_ms = 111,
            1 => changed.receipts[0].observed_ms = 99,
            2 => changed.receipts[0].byte_length = 4,
            3 => changed.receipts.push(receipt(90, 109)),
            4 => changed.receipts = vec![receipt(90, 110); 9],
            5 => changed.version = 1,
            _ => changed.omitted_receipts_at_least = Some(1),
        }
        assert_eq!(changed.validate(), Err(StoreError::InvalidData));
    }
    let mut document = serde_json::to_value(&value).unwrap();
    document["receipts"][0]["inferredAcknowledgement"] = true.into();
    assert_eq!(
        ControlProcedure::decode(&document.to_string()),
        Err(StoreError::InvalidData)
    );
}
