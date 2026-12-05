use super::*;
use crate::{
    storage::workout_contexts::ActivityAssociation,
    workout_context::{ContextMode, PreparedContext},
    workout_document::WorkoutDocument,
};
use serde_json::json;
use training_core::workout::*;

fn context() -> PreparedContext {
    let plan = WorkoutDocument::decode_json(r#"{"header":{"version":1,"id":"original-events-r1","name":"Original event sample","sport":"cycling"},"nodes":[{"step":{"id":"power","prescription":{"constant":{"end":{"time_ms":1000},"target":{"power":{"watts":{"lower":150,"upper":150}}}}},"label":"","notes":"","cadenceRpm":null,"cues":[]}}]}"#).unwrap().resolve(AthleteSettings::validate(crate::test_support::athlete(None)).unwrap(), 0, vec![]).unwrap();
    PreparedContext::new(
        "ride".into(),
        "execution".into(),
        plan,
        ContextMode::Guidance,
    )
    .unwrap()
}

#[tokio::test]
async fn canonical_workout_events_survive_failed_atomic_batch_retry_backup_and_history_export() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("events.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let committed = store
        .commit_workout_context(
            context(),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    let mut capture = Capture::default();
    capture.start("ride".into(), 10000).unwrap();
    let (mut execution, change) = Execution::start(
        committed.context().plan().clone(),
        "execution".into(),
        ExecutionMode::Guidance,
        Progress {
            now_ms: 10000,
            sources: None,
            control_ready: false,
        },
    )
    .unwrap();
    capture.workout_change(&change).unwrap();
    let first = prepared(&capture, None, None).0;
    store.append("ride".into(), first).await.unwrap();
    capture.acknowledge("ride", 0, 2, 0, 0, false).unwrap();
    capture.advance(11500).unwrap();
    let change = execution.update(
        Progress {
            now_ms: 11500,
            sources: capture.selection(),
            control_ready: false,
        },
        WorkoutIntent::Observe,
    );
    capture.workout_change(&change).unwrap();
    capture.finish(11500).unwrap();
    let final_batch = prepared(&capture, Some(1_700_000_001_500), None).0;
    assert_eq!(
        final_batch
            .events
            .iter()
            .map(|e| (e.sequence, e.elapsed_ms))
            .collect::<Vec<_>>(),
        vec![(3, 1500), (4, 1500), (5, 1500)]
    );
    let observer = rusqlite::Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_fact BEFORE INSERT ON activity_events WHEN NEW.sequence=4 BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(
        store
            .append("ride".into(), final_batch.clone())
            .await
            .is_err()
    );
    assert_eq!(
        observer
            .query_row("SELECT count(*) FROM activity_events", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        observer
            .query_row("SELECT count(*) FROM activity_samples", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    observer.execute_batch("DROP TRIGGER fail_fact").unwrap();
    store.append("ride".into(), final_batch).await.unwrap();
    let events: Vec<(i64, i64, String)> = observer
        .prepare("SELECT sequence,elapsed_ms,payload FROM activity_events ORDER BY sequence")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(events.len(), 5);
    let transition: serde_json::Value = serde_json::from_str(&events[2].2).unwrap();
    assert_eq!(transition["fact"]["atMs"], 1000);
    assert_eq!(transition["fact"]["observedAtMs"], 1500);
    assert_eq!(transition["fact"]["activeStartMs"], 0);
    assert_eq!(transition["executionId"], "execution");
    let fit = store.export_fit("ride".into()).await.unwrap();
    assert!(!fit.bytes.is_empty());
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let restored = ActivityStore::open(directory.path().join("restored.sqlite"))
        .await
        .unwrap();
    let candidate = restored.prepare_restore(backup.clone()).await.unwrap();
    restored.restore(candidate).await.unwrap();
    assert_eq!(
        restored
            .with_database(|db| db.workout_context_ids("ride", 0))
            .await
            .unwrap(),
        vec!["execution"]
    );
    assert_eq!(
        restored.export_fit("ride".into()).await.unwrap().bytes,
        fit.bytes
    );
    // Even a structurally valid fact must refer to this activity's actual context.
    let backup_db = rusqlite::Connection::open(&backup).unwrap();
    let mut foreign = transition;
    foreign["executionId"] = json!("foreign-execution");
    backup_db
        .execute(
            "UPDATE activity_events SET payload=?1 WHERE sequence=3",
            [foreign.to_string()],
        )
        .unwrap();
    drop(backup_db);
    assert!(restored.prepare_restore(backup).await.is_err());
}

#[tokio::test]
async fn workout_event_without_its_activity_context_rolls_back_the_entire_append() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("foreign.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store
        .commit_workout_context(
            context(),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    store.create("other".into(), 1000).await.unwrap();
    let batch = SampleBatch {
        start_utc_ms: None,
        samples: vec![],
        events: vec![StoredEvent {
            sequence: 1,
            elapsed_ms: 0,
            payload: crate::storage::events::workout_events::payload(
                "execution",
                &ExecutionFact::Started { at_ms: 0 },
                0,
            ),
        }],
        elapsed_ms: 0,
        active_ms: 0,
        state: RecordingState::Recording,
        end_utc_ms: None,
    };
    assert_eq!(
        store
            .append("other".into(), batch.clone())
            .await
            .unwrap_err(),
        StoreError::InvalidData
    );
    assert!(store.append("ride".into(), batch).await.is_ok());
    let observer = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        observer
            .query_row(
                "SELECT count(*) FROM activity_events WHERE activity_id='other'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}
