use super::*;
use rusqlite::Connection;
use training_core::{
    csc::CscMeasurement,
    revolutions::{CounterReading, WheelCircumference},
};

#[tokio::test]
async fn slow_restore_preserves_live_input_fences_mutations_and_reloads_restored_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("current.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    let store = service.store.as_ref().unwrap();
    store
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2100).unwrap()),
        )
        .await
        .unwrap();
    crate::test_support::start(&service, "old").await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    let incoming = ActivityStore::open(dir.path().join("incoming.sqlite"))
        .await
        .unwrap();
    incoming.create("incoming".into(), 500).await.unwrap();
    incoming
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2300).unwrap()),
        )
        .await
        .unwrap();
    let backup = dir.path().join("backup.sqlite");
    incoming.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert_eq!(candidate.recovered, 1);
    let duplicate = incoming.prepare_restore(backup).await.unwrap();
    let held = store.hold_writer().await;
    let mut restore = std::pin::pin!(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    let wheel = SourceId {
        device_id: "wheel".into(),
        channel: Channel::Csc,
    };
    let hr = SourceId {
        device_id: "hr".into(),
        channel: Channel::HeartRate,
    };
    let at_ms = origin.elapsed_ms();
    for source in [&wheel, &hr] {
        crate::test_support::connect(&service, source.clone(), 1, at_ms);
    }
    service.note(SourceInput::Data {
        source: wheel,
        generation: 1,
        at_ms,
        measurement: Measurement::Csc(CscMeasurement {
            wheel: Some(CounterReading {
                revolutions: 1,
                event_time: 100,
            }),
            crank: None,
        }),
    });
    service.note(SourceInput::Data {
        source: hr,
        generation: 1,
        at_ms,
        measurement: Measurement::HeartRate(training_core::heart_rate::HeartRateMeasurement {
            beats_per_minute: 127,
            sensor_contact: training_core::heart_rate::SensorContact::Detected,
            energy_expended_kj: None,
            rr_intervals_1024ths: Vec::new(),
        }),
    });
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
    assert_eq!(live.state, "completed");
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(127.0)
    );
    assert_eq!(live.wheel_settings[0].circumference_mm, None);
    assert!(live.wheel_settings[0].wheel_observed);
    for action in [
        Action::Start {
            activity_id: "too-early".into(),
            start_utc_ms: 3000,
        },
        Action::Delete {
            activity_id: "old".into(),
        },
        Action::Circumference {
            device_id: "wheel".into(),
            value: None,
        },
    ] {
        assert!(
            service
                .action(action)
                .await
                .unwrap_err()
                .contains("restore is still pending")
        );
    }
    assert!(
        service
            .restore(duplicate)
            .await
            .unwrap_err()
            .contains("restore is still pending")
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(2), service.action(Action::Pause))
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(
        service
            .action(Action::Finish { end_utc_ms: 3000 })
            .await
            .unwrap()
            .state,
        "completed"
    );
    assert!(futures::poll!(restore.as_mut()).is_pending());
    drop(held);
    let retained = tokio::time::timeout(Duration::from_secs(3), restore)
        .await
        .unwrap()
        .unwrap();
    assert!(retained.exists());
    let prior = Connection::open(retained).unwrap();
    assert_eq!(
        prior
            .query_row(
                "SELECT count(*) FROM activities WHERE id='old' AND state='completed'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    let restored = super::wheel_read_tests::wait_for_setting(&service, 2300).await;
    assert_eq!(restored.state, "idle");
    assert_eq!(restored.activity_id, None);
    assert_eq!(restored.recovered_activities, 1);
    assert_eq!(
        restored
            .metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(127.0)
    );
    let db = Connection::open(path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='incoming' AND state='interrupted'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id IN ('old','too-early')",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    service
        .action(Action::Start {
            activity_id: "after".into(),
            start_utc_ms: 4000,
        })
        .await
        .unwrap();
    service
        .action(Action::Finish { end_utc_ms: 5000 })
        .await
        .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='after' AND state='completed'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[tokio::test]
async fn failed_restore_preserves_saved_capture_and_live_input_then_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failure.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    let store = service.store.as_ref().unwrap();
    let backup = dir.path().join("empty.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    crate::test_support::start(&service, "old").await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER fail_restore BEFORE DELETE ON activities BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let held = store.hold_writer().await;
    let mut restore = std::pin::pin!(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    crate::test_support::send_heart_rate(&service, "hr", origin.elapsed_ms(), 129);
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
        Some(129.0)
    );
    drop(held);
    assert!(
        tokio::time::timeout(Duration::from_secs(3), restore)
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(service.status().state, "completed");
    assert_eq!(service.status().activity_id.as_deref(), Some("old"));
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM activities WHERE id='old' AND state='completed'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    db.execute_batch("DROP TRIGGER fail_restore;").unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    service.restore(candidate).await.unwrap();
    assert_eq!(service.status().state, "idle");
    assert_eq!(
        service
            .status()
            .metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(129.0)
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM activities", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
