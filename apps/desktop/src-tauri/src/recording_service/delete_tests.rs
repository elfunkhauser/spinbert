use super::*;
use rusqlite::Connection;

#[tokio::test]
async fn slow_deletion_keeps_live_input_responsive_and_fences_restore_and_id_reuse() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delete.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    crate::test_support::start(&service, "old").await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    let store = service.store.as_ref().unwrap();
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let held = store.hold_writer().await;
    let mut deletion = std::pin::pin!(service.action(Action::Delete {
        activity_id: "old".into()
    }));
    assert!(futures::poll!(deletion.as_mut()).is_pending());
    crate::test_support::send_heart_rate(&service, "hr", origin.elapsed_ms(), 123);
    let live = tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(123.0)
    );
    assert!(futures::poll!(deletion.as_mut()).is_pending());
    assert!(
        service
            .action(Action::Start {
                activity_id: "old".into(),
                start_utc_ms: 3000
            })
            .await
            .unwrap_err()
            .contains("being deleted")
    );
    assert!(
        service
            .action(Action::Delete {
                activity_id: "old".into()
            })
            .await
            .unwrap_err()
            .contains("deletion is still pending")
    );
    assert!(service.restore(candidate).await.is_err());
    let finished = service
        .action(Action::Finish { end_utc_ms: 3000 })
        .await
        .unwrap();
    assert_eq!(finished.state, "completed");
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities WHERE id='old'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        1
    );
    drop(held);
    tokio::time::timeout(Duration::from_secs(2), deletion)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities WHERE id='old'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
    assert!(
        service
            .action(Action::Start {
                activity_id: "old".into(),
                start_utc_ms: 3000
            })
            .await
            .is_err()
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities WHERE id='old'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
    service
        .action(Action::Start {
            activity_id: "new".into(),
            start_utc_ms: 3000,
        })
        .await
        .unwrap();
    service
        .action(Action::Finish { end_utc_ms: 4000 })
        .await
        .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='new' AND state='completed'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn failed_deletion_preserves_saved_ride_and_does_not_block_another_rides_pause() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("delete-failure.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    crate::test_support::start(&service, "old").await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    service
        .action(Action::Start {
            activity_id: "current".into(),
            start_utc_ms: 3000,
        })
        .await
        .unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON activities BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut deletion = std::pin::pin!(service.action(Action::Delete {
        activity_id: "old".into()
    }));
    assert!(futures::poll!(deletion.as_mut()).is_pending());
    let paused = tokio::time::timeout(Duration::from_secs(2), service.action(Action::Pause))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.state, "paused");
    assert_eq!(paused.activity_id.as_deref(), Some("current"));
    assert!(futures::poll!(deletion.as_mut()).is_pending());
    drop(held);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), deletion)
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='old' AND state='completed'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    db.execute_batch("DROP TRIGGER fail_delete;").unwrap();
    let deleted = service
        .action(Action::Delete {
            activity_id: "old".into(),
        })
        .await
        .unwrap();
    assert_eq!(deleted.state, "paused");
    assert_eq!(deleted.activity_id.as_deref(), Some("current"));
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities WHERE id='old'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
    service
        .action(Action::Finish { end_utc_ms: 4000 })
        .await
        .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='current' AND state='completed'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}
