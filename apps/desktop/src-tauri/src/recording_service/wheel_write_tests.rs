use super::*;
use training_core::{
    csc::CscMeasurement,
    revolutions::{CounterReading, WheelCircumference},
};

async fn prepared_wheel(path: PathBuf, origin: crate::ElapsedClock) -> Arc<RecordingService> {
    let service = RecordingService::open(path, origin).await.unwrap();
    service
        .store
        .as_ref()
        .unwrap()
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2100).unwrap()),
        )
        .await
        .unwrap();
    let source = SourceId {
        device_id: "wheel".into(),
        channel: Channel::Csc,
    };
    let at_ms = origin.elapsed_ms();
    crate::test_support::connect(&service, source.clone(), 1, at_ms);
    service.note(SourceInput::Data {
        source,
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
    let loaded = super::wheel_read_tests::wait_for_setting(&service, 2100).await;
    assert!(loaded.wheel_settings[0].wheel_observed);
    service
}

#[tokio::test]
async fn slow_wheel_write_keeps_live_hr_and_pause_responsive_and_applies_after_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let origin = crate::ElapsedClock::now();
    let service = prepared_wheel(dir.path().join("write.sqlite"), origin).await;
    crate::test_support::start(&service, "ride").await.unwrap();
    let store = service.store.as_ref().unwrap();
    let held = store.hold_writer().await;
    let mut write = std::pin::pin!(service.action(Action::Circumference {
        device_id: "wheel".into(),
        value: Some(WheelCircumference::from_mm(2200).unwrap())
    }));
    assert!(futures::poll!(write.as_mut()).is_pending());
    crate::test_support::send_heart_rate(&service, "hr", origin.elapsed_ms(), 126);
    let paused = tokio::time::timeout(Duration::from_secs(2), service.action(Action::Pause))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.state, "paused");
    assert_eq!(paused.wheel_settings[0].circumference_mm, Some(2100));
    assert_eq!(
        paused
            .metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(126.0)
    );
    assert!(futures::poll!(write.as_mut()).is_pending());
    assert!(
        service
            .action(Action::Circumference {
                device_id: "wheel".into(),
                value: None
            })
            .await
            .unwrap_err()
            .contains("still being saved")
    );
    service.note(SourceInput::Disconnected {
        device_id: "wheel".into(),
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    service.note(SourceInput::Connected {
        source: SourceId {
            device_id: "wheel".into(),
            channel: Channel::Csc,
        },
        generation: 2,
        at_ms: origin.elapsed_ms(),
    });
    let reconnecting = service
        .action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(reconnecting.wheel_settings[0].circumference_mm, None);
    drop(held);
    let applied = tokio::time::timeout(Duration::from_secs(2), write)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied.state, "paused");
    assert_eq!(applied.wheel_settings[0].circumference_mm, Some(2200));
    assert!(!applied.wheel_settings[0].wheel_observed);
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2200
    );
    let stable = service
        .action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(stable.wheel_settings[0].circumference_mm, Some(2200));
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
}

#[tokio::test]
async fn failed_wheel_write_preserves_the_active_value_and_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failed.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = prepared_wheel(path.clone(), origin).await;
    let db = rusqlite::Connection::open(&path).unwrap();
    let backup = dir.path().join("backup.sqlite");
    let store = service.store.as_ref().unwrap();
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    db.execute_batch("CREATE TRIGGER fail_setting BEFORE INSERT ON device_settings BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let held = store.hold_writer().await;
    let mut write = std::pin::pin!(service.action(Action::Circumference {
        device_id: "wheel".into(),
        value: Some(WheelCircumference::from_mm(2200).unwrap())
    }));
    assert!(futures::poll!(write.as_mut()).is_pending());
    let pending = tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(pending.wheel_settings[0].circumference_mm, Some(2100));
    assert!(service.restore(candidate).await.is_err());
    assert!(futures::poll!(write.as_mut()).is_pending());
    drop(held);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), write)
            .await
            .unwrap()
            .unwrap_err()
            .contains("could not be saved")
    );
    assert_eq!(
        service.status().wheel_settings[0].circumference_mm,
        Some(2100)
    );
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2100
    );
    db.execute_batch("DROP TRIGGER fail_setting;").unwrap();
    let saved = service
        .action(Action::Circumference {
            device_id: "wheel".into(),
            value: Some(WheelCircumference::from_mm(2200).unwrap()),
        })
        .await
        .unwrap();
    assert_eq!(saved.wheel_settings[0].circumference_mm, Some(2200));
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2200
    );
    let cleared = service
        .action(Action::Circumference {
            device_id: "wheel".into(),
            value: None,
        })
        .await
        .unwrap();
    assert_eq!(cleared.wheel_settings[0].circumference_mm, None);
    assert_eq!(store.circumference("wheel".into()).await.unwrap(), None);
}
