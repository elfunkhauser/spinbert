use super::*;
use rusqlite::Connection;

#[tokio::test]
async fn slow_start_keeps_live_sources_responsive_and_excludes_preparation_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("start.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = std::pin::pin!(crate::test_support::start(&service, "ride"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    crate::test_support::send_heart_rate(&service, "hr", origin.elapsed_ms(), 120);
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
    assert_eq!(live.state, "idle");
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(120.0)
    );
    assert!(futures::poll!(start.as_mut()).is_pending());
    assert!(
        crate::test_support::start(&service, "duplicate")
            .await
            .is_err()
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    drop(held);
    let started = tokio::time::timeout(Duration::from_secs(2), start)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.state, "recording");
    assert_eq!(started.active_ms, "0");
    let saved = service
        .action(Action::Finish { end_utc_ms: 5000 })
        .await
        .unwrap();
    assert_eq!(saved.state, "completed");
    let db = Connection::open(&path).unwrap();
    let start_utc: i64 = db
        .query_row(
            "SELECT start_utc_ms FROM activities WHERE id='ride'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        start_utc >= 1020,
        "the actual start anchor must exclude the preparation wait"
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn finish_during_start_preparation_prevents_a_late_start_and_retires_the_reserved_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cancel-start.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = std::pin::pin!(crate::test_support::start(&service, "cancelled"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    let mut finish = std::pin::pin!(service.action(Action::Finish { end_utc_ms: 2000 }));
    assert!(futures::poll!(finish.as_mut()).is_pending());
    tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Preference {
            metric: Metric::Power,
            source: None,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(futures::poll!(start.as_mut()).is_pending());
    assert!(futures::poll!(finish.as_mut()).is_pending());
    drop(held);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), start)
            .await
            .unwrap()
            .is_err()
    );
    let saved = tokio::time::timeout(Duration::from_secs(2), finish)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.state, "interrupted");
    assert_eq!(saved.active_ms, "0");
    assert_eq!(saved.elapsed_ms, "0");
    assert_eq!(saved.pending_fragments, 0);
    assert_eq!(saved.pending_events, 0);
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT state FROM activities WHERE id='cancelled'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "interrupted"
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM activity_samples", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    service
        .action(Action::Start {
            activity_id: "next".into(),
            start_utc_ms: 3000,
        })
        .await
        .unwrap();
    service
        .action(Action::Finish { end_utc_ms: 4000 })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_disposed_start_request_does_not_start_recording_when_creation_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disposed-start.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = Box::pin(crate::test_support::start(&service, "disposed"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Preference {
            metric: Metric::Power,
            source: None,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    drop(start);
    drop(held);
    // Finish is also the ordered shutdown barrier for a creation whose caller vanished.
    let saved = tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Finish { end_utc_ms: 2000 }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(saved.state, "interrupted");
    assert_eq!(saved.active_ms, "0");
    assert_eq!(saved.pending_events, 0);
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT state FROM activities WHERE id='disposed'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "interrupted"
    );
}

#[tokio::test]
async fn failed_creation_releases_pending_finish_without_starting_or_fabricating_activity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failed-start.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER reject_start BEFORE INSERT ON activities BEGIN SELECT RAISE(ABORT,'injected create failure'); END").unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = std::pin::pin!(crate::test_support::start(&service, "failed"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    let mut finish = std::pin::pin!(service.action(Action::Finish { end_utc_ms: 2000 }));
    assert!(futures::poll!(finish.as_mut()).is_pending());
    tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Preference {
            metric: Metric::Power,
            source: None,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    drop(held);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), start)
            .await
            .unwrap()
            .is_err()
    );
    let idle = tokio::time::timeout(Duration::from_secs(2), finish)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(idle.state, "idle");
    assert_eq!(idle.activity_id, None);
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER reject_start").unwrap();
    service
        .action(Action::Start {
            activity_id: "retry".into(),
            start_utc_ms: 3000,
        })
        .await
        .unwrap();
    service
        .action(Action::Finish { end_utc_ms: 4000 })
        .await
        .unwrap();
}
