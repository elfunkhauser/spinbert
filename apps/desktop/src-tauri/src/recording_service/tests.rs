use super::*;
use rusqlite::Connection;

#[tokio::test]
async fn remembered_metric_waits_for_its_device_after_restart() {
    let (dir, service) = crate::test_support::service().await;
    let strap = SourceId {
        device_id: "strap".into(),
        channel: Channel::HeartRate,
    };
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: Some(strap),
        })
        .await
        .unwrap();
    service.store.as_ref().unwrap().close().await.unwrap();
    drop(service);

    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(dir.path().join("owner.sqlite"), origin)
        .await
        .unwrap();
    crate::test_support::send_heart_rate(&service, "other", origin.elapsed_ms(), 109);
    let missing = crate::test_support::start(&service, "ride").await.unwrap();
    let hr = missing
        .metrics
        .iter()
        .find(|m| m.metric == "heart_rate")
        .unwrap();
    assert_eq!(hr.value, None);
    assert_eq!(hr.preferred.as_ref().unwrap().device_id, "strap");
    crate::test_support::eventually(|| {
        (service.status().active_ms.parse::<u64>().unwrap() > 0).then_some(())
    })
    .await;
    crate::test_support::send_heart_rate(&service, "strap", origin.elapsed_ms(), 133);
    crate::test_support::eventually(|| {
        service
            .status()
            .metrics
            .into_iter()
            .any(|m| m.metric == "heart_rate" && m.value == Some(133.0))
            .then_some(())
    })
    .await;
    let status = service.action(Action::Pause).await.unwrap();
    let hr = status
        .metrics
        .iter()
        .find(|m| m.metric == "heart_rate")
        .unwrap();
    assert_eq!(hr.value, Some(133.0));
    assert_eq!(hr.source.as_ref().unwrap().device_id, "strap");
    service
        .action(Action::Finish { end_utc_ms: 2_000 })
        .await
        .unwrap();
    let db = Connection::open(dir.path().join("owner.sqlite")).unwrap();
    let (missing, selected, alternate): (i64, i64, i64) = db.query_row(
        "SELECT count(*) FILTER (WHERE heart_rate IS NULL), count(*) FILTER (WHERE heart_rate=133), count(*) FILTER (WHERE heart_rate=109) FROM activity_samples",
        [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();
    assert!(missing > 0 && selected > 0);
    assert_eq!(alternate, 0);
}

#[cfg(all(unix, desktop))]
#[tokio::test]
async fn storage_directory_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("app-data");
    // An existing install's directory may already be readable by other users.
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = data.join("activities.sqlite");
    let _service = RecordingService::open(path, crate::ElapsedClock::now())
        .await
        .unwrap();
    let mode = std::fs::metadata(&data).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[tokio::test]
async fn old_remote_resume_cannot_resume_the_next_ride() {
    let (_directory, service) = crate::test_support::service().await;
    crate::test_support::start(&service, "earlier-ride")
        .await
        .unwrap();
    service.action(Action::Pause).await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    crate::test_support::start(&service, "current-ride")
        .await
        .unwrap();
    service.action(Action::Pause).await.unwrap();

    assert_eq!(
        service
            .action_for_ride(Action::Resume, Some("earlier-ride".into()))
            .await
            .unwrap_err(),
        "The ride changed. Check the current ride and retry."
    );
    assert_eq!(service.status().state, "paused");
    assert_eq!(
        service
            .action_for_ride(Action::Resume, Some("current-ride".into()))
            .await
            .unwrap()
            .state,
        "recording"
    );
}

#[tokio::test]
async fn finalization_failure_and_retry_preserve_one_activity_and_saved_truth() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("record.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    let source = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    crate::test_support::connect(&service, source.clone(), 1, origin.elapsed_ms());
    let started = crate::test_support::start(&service, "ride").await.unwrap();
    assert_eq!(started.state, "recording");
    let at = origin.elapsed_ms();
    service.note(SourceInput::Data {
        source,
        generation: 1,
        at_ms: at,
        measurement: Measurement::Ftms(training_core::ftms::IndoorBikeRecord {
            power: Some(training_core::ftms::PowerSample {
                watts: 100,
                received_at_ms: at,
            }),
            ..Default::default()
        }),
    });
    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_finish BEFORE UPDATE ON activities WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected write failure'); END;").unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .is_err()
    );
    let failed = service.status();
    assert_eq!(failed.state, "finishing");
    assert_ne!(failed.storage, "healthy");
    assert_ne!(failed.state, "completed");
    assert_eq!(
        observer
            .query_row("SELECT state FROM activities WHERE id='ride'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
        "recording"
    );
    observer.execute_batch("DROP TRIGGER fail_finish;").unwrap();
    let saved = service
        .action(Action::Finish { end_utc_ms: 3000 })
        .await
        .unwrap();
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.pending_fragments, 0);
    assert_eq!(saved.pending_events, 0);
    assert_eq!(saved.elapsed_ms, saved.persisted_through_ms);
    let duplicate = service
        .action(Action::Finish { end_utc_ms: 4000 })
        .await
        .unwrap();
    assert_eq!(duplicate.activity_id, saved.activity_id);
    assert_eq!(
        observer
            .query_row("SELECT count(*) FROM activities", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        observer
            .query_row(
                "SELECT end_utc_ms FROM activities WHERE id='ride'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2000
    );
}
#[tokio::test]
async fn bounded_input_overflow_interrupts_instead_of_growing() {
    let (_directory, service) = crate::test_support::service().await;
    let origin = service.origin;
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    for i in 0..1000 {
        service.note(SourceInput::Connected {
            source: SourceId {
                device_id: format!("sensor-{i}"),
                channel: Channel::HeartRate,
            },
            generation: 1,
            at_ms: origin.elapsed_ms(),
        });
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let status = service.status();
    assert_eq!(status.state, "interrupted");
    assert!(status.pending_fragments <= 1024);
    assert!(status.pending_events <= 256);
    assert!(status.error.is_some());
}
#[tokio::test]
async fn snapshot_carries_ride_totals_and_recovery_summarizes_saved_samples() {
    use training_core::{
        activity::Quality,
        ftms::{IndoorBikeRecord, MetricSample, PowerSample},
        heart_rate::decode_measurement,
    };

    let trainer = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    let strap = SourceId {
        device_id: "strap".into(),
        channel: Channel::HeartRate,
    };
    let mut capture = Capture::default();
    capture.connect_source(trainer.clone(), 1, 0).unwrap();
    capture.connect_source(strap.clone(), 1, 0).unwrap();
    capture.start("ride".into(), 0).unwrap();
    capture
        .receive(
            &trainer,
            1,
            0,
            &Measurement::Ftms(IndoorBikeRecord {
                power: Some(PowerSample {
                    watts: 200,
                    received_at_ms: 0,
                }),
                cadence: Some(MetricSample {
                    value: 90.0,
                    received_at_ms: 0,
                    quality: Quality::Measured,
                }),
                ..Default::default()
            }),
        )
        .unwrap();
    capture
        .receive(
            &strap,
            1,
            0,
            &Measurement::HeartRate(decode_measurement(&[0, 140]).unwrap()),
        )
        .unwrap();
    capture.checkpoint(1_000).unwrap();
    let live = project(&capture, &None, 0, "healthy", "inactive", None, true);
    assert_eq!(
        serde_json::to_value(live).unwrap()["rideTotals"],
        serde_json::json!({
            "avgPower": 200.0, "avgHeartRate": 140.0, "avgCadence": 90.0, "workKj": 0.2
        })
    );

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ride.sqlite");
    let store = Arc::new(ActivityStore::open(path.clone()).await.unwrap());
    store.create("ride".into(), 1).await.unwrap();
    let (batch, sources) = prepared(&capture, None, None);
    launch(store.clone(), "ride".into(), batch, sources, 1_000, 0)
        .task
        .await
        .unwrap()
        .unwrap();
    store.close().await.unwrap();

    let reopened = RecordingService::open(path, crate::ElapsedClock::now())
        .await
        .unwrap();
    let idle = reopened.status();
    assert_eq!(idle.state, "idle");
    assert_eq!(idle.recovered_activities, 1);
    assert_eq!(
        serde_json::to_value(idle).unwrap()["rideTotals"],
        serde_json::json!({
            "avgPower": null, "avgHeartRate": null, "avgCadence": null, "workKj": null
        })
    );
    let store = reopened.store.as_ref().unwrap();
    let recovered = store.activity("ride".into()).await.unwrap();
    assert_eq!(recovered.ride.state, "interrupted");
    assert_eq!(recovered.metrics[0].mean, Some(200.0));
    assert_eq!(recovered.metrics[1].mean, Some(140.0));
    assert_eq!(recovered.metrics[2].mean, Some(90.0));
    assert_eq!(recovered.work_kj, Some(0.2));
    store.close().await.unwrap();
}

#[tokio::test]
async fn healthy_checkpoints_are_confirmed_within_the_loss_budget_and_recover_idle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("checkpoints.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(2300)).await;
    let status = service.status();
    let durable = status.persisted_through_ms.parse::<u64>().unwrap();
    assert!(durable >= 1000);
    assert!(status.elapsed_ms.parse::<u64>().unwrap() - durable < 10_000);
    service
        .action(Action::Finish { end_utc_ms: 3000 })
        .await
        .unwrap();
    service.store.as_ref().unwrap().close().await.unwrap();
    drop(service);
    let reopened = RecordingService::open(path, crate::ElapsedClock::now())
        .await
        .unwrap();
    assert_eq!(reopened.status().state, "idle");
    assert_eq!(reopened.status().recovered_activities, 0);
}

#[tokio::test]
async fn busy_writer_retries_are_bounded_and_finish_can_retry_after_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("busy.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    let lock = Connection::open(&path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let finish = tokio::time::timeout(
        Duration::from_secs(6),
        service.action(Action::Finish { end_utc_ms: 2000 }),
    )
    .await
    .unwrap();
    assert!(finish.is_err());
    let failed = service.status();
    assert_eq!(failed.state, "finishing");
    assert_eq!(failed.persisted_through_ms, "0");
    assert_ne!(failed.storage, "healthy");
    // The read side stays responsive while the owned writer is blocked.
    assert!(failed.pending_events <= 256);
    lock.execute_batch("ROLLBACK;").unwrap();
    let saved = tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Finish { end_utc_ms: 3000 }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.persisted_through_ms, saved.elapsed_ms);
}
#[tokio::test]
async fn paused_checkpoints_and_resume_keep_samples_in_order() {
    let (_directory, service) = crate::test_support::service().await;
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    service.action(Action::Pause).await.unwrap();
    crate::test_support::eventually(|| {
        let paused = service.status();
        (paused.state == "paused"
            && paused.persisted_through_ms.parse::<u64>().unwrap() >= 1000
            && paused.elapsed_ms.parse::<u64>().unwrap() >= 1200)
            .then_some(())
    })
    .await;
    service.action(Action::Resume).await.unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    let saved = service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    assert_eq!(saved.state, "completed");
    assert!(saved.active_ms.parse::<u64>().unwrap() < 500);
    assert!(saved.elapsed_ms.parse::<u64>().unwrap() >= 1200);
    assert_eq!(saved.pending_fragments, 0);
}

#[tokio::test]
async fn idle_live_sources_wait_for_the_selected_channel_until_automatic_is_chosen() {
    let (_directory, service) = crate::test_support::service().await;
    let origin = service.origin;
    for (id, bpm) in [("strap", 120), ("watch", 130)] {
        let source = SourceId {
            device_id: id.into(),
            channel: Channel::HeartRate,
        };
        let at_ms = origin.elapsed_ms();
        crate::test_support::connect(&service, source.clone(), 1, at_ms);
        service.note(SourceInput::Data {
            source,
            generation: 1,
            at_ms,
            measurement: Measurement::HeartRate(
                training_core::heart_rate::decode_measurement(&[0, bpm]).unwrap(),
            ),
        });
    }
    let watch = SourceId {
        device_id: "watch".into(),
        channel: Channel::HeartRate,
    };
    let live = service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: Some(watch.clone()),
        })
        .await
        .unwrap();
    assert_eq!(live.state, "idle");
    let hr = live
        .metrics
        .iter()
        .find(|m| m.metric == "heart_rate")
        .unwrap();
    assert_eq!(hr.value, Some(130.0));
    assert_eq!(hr.source.as_ref().unwrap().device_id, "watch");
    assert_eq!(hr.candidates.len(), 2);
    service.note(SourceInput::Disconnected {
        device_id: "watch".into(),
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    let missing = service.status();
    let hr = missing
        .metrics
        .iter()
        .find(|m| m.metric == "heart_rate")
        .unwrap();
    assert_eq!(hr.value, None);
    assert_eq!(hr.preferred.as_ref().unwrap().device_id, "watch");
    assert!(hr.source.is_none());
    assert!(
        !hr.candidates
            .iter()
            .find(|c| c.device_id == "watch")
            .unwrap()
            .available
    );
    let automatic = service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    let hr = automatic
        .metrics
        .iter()
        .find(|m| m.metric == "heart_rate")
        .unwrap();
    assert_eq!(hr.value, Some(120.0));
    assert_eq!(hr.source.as_ref().unwrap().device_id, "strap");
}
#[tokio::test]
async fn interrupted_unsaved_data_can_retry_without_becoming_completed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("retry.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_write BEFORE UPDATE ON activities BEGIN SELECT RAISE(ABORT,'injected write failure'); END;").unwrap();
    for i in 0..1000 {
        service.note(SourceInput::Connected {
            source: SourceId {
                device_id: format!("sensor-{i}"),
                channel: Channel::HeartRate,
            },
            generation: 1,
            at_ms: origin.elapsed_ms(),
        });
    }
    let failed = crate::test_support::eventually(|| {
        let status = service.status();
        (status.state == "interrupted" && status.storage == "failed").then_some(status)
    })
    .await;
    assert!(failed.pending_events > 0);
    observer.execute_batch("DROP TRIGGER fail_write;").unwrap();
    let saved = tokio::time::timeout(
        Duration::from_secs(2),
        service.action(Action::Finish { end_utc_ms: 2000 }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(saved.state, "interrupted");
    assert_eq!(saved.pending_events, 0);
    assert_eq!(saved.pending_fragments, 0);
    assert_eq!(
        observer
            .query_row("SELECT state FROM activities WHERE id='ride'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
        "interrupted"
    );
}

#[tokio::test]
async fn delete_cannot_race_an_active_or_unsaved_recording() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rides.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    crate::test_support::start(&service, "ride").await.unwrap();
    assert!(
        service
            .action(Action::Delete {
                activity_id: "ride".into()
            })
            .await
            .is_err()
    );
    service.action(Action::Pause).await.unwrap();
    assert!(
        service
            .action(Action::Delete {
                activity_id: "ride".into()
            })
            .await
            .is_err()
    );
    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_finish BEFORE UPDATE ON activities WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(
        service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .is_err()
    );
    assert!(
        service
            .action(Action::Delete {
                activity_id: "ride".into()
            })
            .await
            .is_err()
    );
    observer.execute_batch("DROP TRIGGER fail_finish;").unwrap();
    service
        .action(Action::Finish { end_utc_ms: 3000 })
        .await
        .unwrap();
    service
        .action(Action::Delete {
            activity_id: "ride".into(),
        })
        .await
        .unwrap();
    assert!(
        service
            .store
            .as_ref()
            .unwrap()
            .rides(0)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn restore_rejects_recording_pause_and_failed_finish_then_resets_saved_capture() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rides.sqlite");
    let service = RecordingService::open(path.clone(), crate::ElapsedClock::now())
        .await
        .unwrap();
    let store = service.store.as_ref().unwrap();
    let backup = dir.path().join("empty.sqlite");
    store.backup(backup.clone()).await.unwrap();
    crate::test_support::start(&service, "ride").await.unwrap();
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert!(service.restore(candidate).await.is_err());
    service.action(Action::Pause).await.unwrap();
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert!(service.restore(candidate).await.is_err());
    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_finish BEFORE UPDATE ON activities WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
    assert!(
        service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .is_err()
    );
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert!(service.restore(candidate).await.is_err());
    observer.execute_batch("DROP TRIGGER fail_finish").unwrap();
    service
        .action(Action::Finish { end_utc_ms: 3000 })
        .await
        .unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert!(service.restore(candidate).await.unwrap().exists());
    assert!(store.rides(0).await.unwrap().is_empty());
    service
        .action(Action::Start {
            activity_id: "after-restore".into(),
            start_utc_ms: 4000,
        })
        .await
        .unwrap();
    assert_eq!(
        service.status().activity_id.as_deref(),
        Some("after-restore")
    );
    service
        .action(Action::Finish { end_utc_ms: 5000 })
        .await
        .unwrap();
}

#[tokio::test]
async fn wheel_settings_persist_across_reconnect_and_reopen() {
    use training_core::{
        csc::CscMeasurement,
        revolutions::{CounterReading, WheelCircumference},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wheel.sqlite");
    let origin = crate::ElapsedClock::now();
    let service = RecordingService::open(path.clone(), origin).await.unwrap();
    let source = SourceId {
        device_id: "wheel".into(),
        channel: Channel::Csc,
    };
    crate::test_support::connect(&service, source.clone(), 1, 0);
    service.note(SourceInput::Data {
        source: source.clone(),
        generation: 1,
        at_ms: 0,
        measurement: Measurement::Csc(CscMeasurement {
            wheel: Some(CounterReading {
                revolutions: 1,
                event_time: 0,
            }),
            crank: None,
        }),
    });
    service.note(SourceInput::Connected {
        source: SourceId {
            device_id: "wheel".into(),
            channel: Channel::CyclingPower,
        },
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    let value = Some(WheelCircumference::from_mm(2100).unwrap());
    let saved = service
        .action(Action::Circumference {
            device_id: "wheel".into(),
            value,
        })
        .await
        .unwrap();
    assert_eq!(saved.wheel_settings[0].circumference_mm, Some(2100));
    assert!(saved.wheel_settings[0].wheel_observed);
    service.note(SourceInput::Disconnected {
        device_id: "wheel".into(),
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    crate::test_support::connect(&service, source.clone(), 2, origin.elapsed_ms());
    super::wheel_read_tests::wait_for_setting(&service, 2100).await;
    assert_eq!(
        service.status().wheel_settings[0].circumference_mm,
        Some(2100)
    );
    assert!(!service.status().wheel_settings[0].wheel_observed);
    service.store.as_ref().unwrap().close().await.unwrap();
    drop(service);
    let origin = crate::ElapsedClock::now();
    let reopened = RecordingService::open(path, origin).await.unwrap();
    crate::test_support::connect(&reopened, source, 1, 0);
    super::wheel_read_tests::wait_for_setting(&reopened, 2100).await;
    assert_eq!(
        reopened.status().wheel_settings[0].circumference_mm,
        Some(2100)
    );
}

#[tokio::test]
async fn crank_only_cannot_configure_a_wheel() {
    let (_directory, service) = crate::test_support::service().await;
    let source = SourceId {
        device_id: "crank".into(),
        channel: Channel::Csc,
    };
    crate::test_support::connect(&service, source.clone(), 1, 0);
    service.note(SourceInput::Data {
        source,
        generation: 1,
        at_ms: 0,
        measurement: Measurement::Csc(training_core::csc::CscMeasurement {
            wheel: None,
            crank: Some(training_core::revolutions::CounterReading {
                revolutions: 1,
                event_time: 0,
            }),
        }),
    });
    assert!(
        service
            .action(Action::Circumference {
                device_id: "crank".into(),
                value: Some(training_core::revolutions::WheelCircumference::from_mm(2100).unwrap())
            })
            .await
            .is_err()
    );
    assert_eq!(
        service
            .store
            .as_ref()
            .unwrap()
            .circumference("crank".into())
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn pause_and_finish_keep_dispatch_armed_while_the_recording_owner_is_busy() {
    use crate::control_dispatch::DispatchFence;
    use training_core::ftms::procedure::Command as ControlCommand;
    for action in [Action::Pause, Action::Finish { end_utc_ms: 1 }] {
        // A real bounded actor mailbox whose consumer deliberately has not run yet.
        let (tx, mut rx) = mpsc::channel(1);
        let input = Arc::new(Shared::default());
        let service = RecordingService {
            store: Default::default(),
            tx,
            status: Arc::default(),
            input,
            origin: crate::ElapsedClock::now(),
        };
        let fence: Arc<DispatchFence> = service.control_fence();
        let permit = fence.arm(fence.revision().unwrap()).unwrap();
        let mut request = std::pin::pin!(service.action(action));
        assert!(futures::poll!(request.as_mut()).is_pending());
        assert_eq!(
            fence
                .submit(permit, ControlCommand::Power(183), async {})
                .await,
            Ok(())
        );
        let Some(Command::Action(_, _, _, _, reply)) = rx.recv().await else {
            panic!("expected pending actor action");
        };
        reply.send(Ok(RecordingStatus::default())).unwrap();
        request.await.unwrap();
    }
}

#[tokio::test]
async fn a_full_actor_mailbox_revokes_dispatch_at_the_failed_send_boundary() {
    use crate::control_dispatch::DispatchError;
    use training_core::ftms::procedure::Command as ControlCommand;
    let (tx, _rx) = mpsc::channel(1);
    let service = RecordingService {
        store: Default::default(),
        tx,
        status: Arc::default(),
        input: Arc::default(),
        origin: crate::ElapsedClock::now(),
    };
    let fence = service.control_fence();
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    for _ in 0..2 {
        service.note(SourceInput::Disconnected {
            device_id: "trainer".into(),
            generation: 1,
            at_ms: 0,
        });
    }
    assert!(service.input.overflow.load(Ordering::SeqCst));
    assert_eq!(
        fence
            .submit(permit, ControlCommand::Power(183), async {})
            .await,
        Err(DispatchError::NotSubmitted)
    );
}

#[tokio::test]
async fn dropping_the_service_revokes_even_if_its_actor_has_not_drained() {
    use crate::control_dispatch::DispatchError;
    use training_core::ftms::procedure::Command as ControlCommand;
    let (tx, _rx) = mpsc::channel(1);
    let service = RecordingService {
        store: Default::default(),
        tx,
        status: Arc::default(),
        input: Arc::default(),
        origin: crate::ElapsedClock::now(),
    };
    let fence = service.control_fence();
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    drop(service);
    assert_eq!(
        fence
            .submit(permit, ControlCommand::Power(183), async {})
            .await,
        Err(DispatchError::NotSubmitted)
    );
}

#[tokio::test]
async fn calculated_and_mixed_distance_survive_recording_restart_backup_and_fit_diagnostics() {
    use crate::storage::history::DistanceMethod;
    use training_core::{
        activity::Quality,
        ftms::{IndoorBikeRecord, MetricSample},
    };
    let mut capture = Capture::default();
    let source = SourceId {
        device_id: "synthetic-speed".into(),
        channel: Channel::Ftms,
    };
    capture.connect_source(source.clone(), 1, 0).unwrap();
    capture.start("distance-ride".into(), 0).unwrap();
    let measurement = |speed: Option<f64>, distance: Option<f64>, at| {
        Measurement::Ftms(IndoorBikeRecord {
            speed: speed.map(|value| MetricSample {
                value,
                received_at_ms: at,
                quality: Quality::Estimated,
            }),
            distance: distance.map(|value| MetricSample {
                value,
                received_at_ms: at,
                quality: Quality::Estimated,
            }),
            ..Default::default()
        })
    };
    capture
        .receive(&source, 1, 0, &measurement(Some(10.0), None, 0))
        .unwrap();
    capture.checkpoint(1_000).unwrap();
    let submitted = capture.samples()[0].clone();
    assert_eq!(submitted.distance.as_ref().unwrap().value, 10.0);
    let (speed_batch, _) = prepared(&capture, None, None);
    assert!(
        speed_batch
            .events
            .iter()
            .any(|e| e.payload["distanceMethod"] == "speed_time")
    );
    capture.advance(3_000).unwrap();
    assert_eq!(
        capture
            .samples()
            .back()
            .unwrap()
            .distance
            .as_ref()
            .unwrap()
            .value,
        30.0
    );
    let stale = project(&capture, &None, 0, "healthy", "inactive", None, true);
    let stale_distance = stale
        .metrics
        .iter()
        .find(|m| m.metric == "distance")
        .unwrap();
    assert_eq!(stale_distance.value, Some(30.0));
    assert!(!stale_distance.source.as_ref().unwrap().available);
    capture.pause(3_000).unwrap();
    capture.resume(4_000).unwrap();
    capture
        .receive(&source, 1, 4_000, &measurement(None, Some(100.0), 4_000))
        .unwrap();
    capture
        .receive(&source, 1, 5_000, &measurement(None, Some(105.0), 5_000))
        .unwrap();
    capture.finish(5_000).unwrap();
    assert_eq!(capture.samples()[0], submitted);
    let last = capture.samples().back().unwrap().distance.as_ref().unwrap();
    assert_eq!(last.value, 35.0);
    assert_eq!(last.coverage_ms, 4_000);
    let live = project(&capture, &None, 0, "healthy", "inactive", None, true);
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "distance")
            .unwrap()
            .distance_method,
        Some(DistanceMethod::Mixed)
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("record.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let utc = 1_760_000_000_000;
    store.create("distance-ride".into(), utc).await.unwrap();
    let (batch, sources) = prepared(&capture, Some(utc + 5_000), None);
    for (id, metadata) in sources {
        store
            .source_metadata("distance-ride".into(), id, metadata)
            .await
            .unwrap();
    }
    store.append("distance-ride".into(), batch).await.unwrap();
    store.close().await.unwrap();
    let store = ActivityStore::open(path).await.unwrap();
    let saved = store.activity("distance-ride".into()).await.unwrap();
    assert_eq!(saved.distance_m, Some(35.0));
    assert_eq!(saved.distance_coverage_ms, "4000");
    assert_eq!(saved.distance_method, Some(DistanceMethod::Mixed));
    assert_eq!(saved.distance_sources, ["synthetic-speed · Ftms"]);
    let encoded = store.export_fit("distance-ride".into()).await.unwrap();
    assert!(
        encoded
            .warnings
            .iter()
            .any(|w| w.contains("partly calculated from speed and active time"))
    );
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let restored = ActivityStore::open(dir.path().join("restored.sqlite"))
        .await
        .unwrap();
    let candidate = restored.prepare_restore(backup).await.unwrap();
    restored.restore(candidate).await.unwrap();
    let saved = restored.activity("distance-ride".into()).await.unwrap();
    assert_eq!(saved.distance_m, Some(35.0));
    assert_eq!(saved.distance_method, Some(DistanceMethod::Mixed));
    store.close().await.unwrap();
    restored.close().await.unwrap();
}

#[tokio::test]
async fn virtual_speed_survives_history_fit_and_backup_with_original_trainer_samples() {
    use crate::storage::history::DistanceMethod;
    use training_core::activity::Quality;
    use training_core::ftms::{IndoorBikeRecord, MetricSample, PowerSample};
    let mut capture = Capture::default();
    let source = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    capture.connect_source(source.clone(), 1, 0).unwrap();
    capture.set_virtual_speed(Some((75.0, 0.0)), 0).unwrap();
    capture.start("virtual-ride".into(), 0).unwrap();
    for at in [0, 1000] {
        capture
            .receive(
                &source,
                1,
                at,
                &Measurement::Ftms(IndoorBikeRecord {
                    power: Some(PowerSample {
                        watts: 200,
                        received_at_ms: at,
                    }),
                    speed: Some(MetricSample {
                        value: 20.0,
                        received_at_ms: at,
                        quality: Quality::Measured,
                    }),
                    distance: Some(MetricSample {
                        value: 1000.0 + at as f64,
                        received_at_ms: at,
                        quality: Quality::Measured,
                    }),
                    ..Default::default()
                }),
            )
            .unwrap();
    }
    capture.finish(2000).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("record.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let utc = 1_760_000_000_000;
    store.create("virtual-ride".into(), utc).await.unwrap();
    let (batch, sources) = prepared(&capture, Some(utc + 2000), None);
    for (id, metadata) in sources {
        store
            .source_metadata("virtual-ride".into(), id, metadata)
            .await
            .unwrap();
    }
    store.append("virtual-ride".into(), batch).await.unwrap();
    store.close().await.unwrap();
    let store = ActivityStore::open(path).await.unwrap();
    let saved = store.activity("virtual-ride".into()).await.unwrap();
    assert_eq!(saved.distance_method, Some(DistanceMethod::VirtualSpeed));
    assert!((saved.distance_m.unwrap() - 18.746).abs() < 0.002);
    let samples = store
        .with_database(|db| db.samples("virtual-ride"))
        .await
        .unwrap();
    assert_eq!(samples[0].trainer_speed.as_ref().unwrap().value, 20.0);
    assert!((samples[0].speed.as_ref().unwrap().value - 9.373).abs() < 0.001);
    let fit = store.export_fit("virtual-ride".into()).await.unwrap();
    assert!(fit.warnings.iter().any(|w| w.contains("virtual speed")));
    let records = fitparser::from_bytes(&fit.bytes).unwrap();
    let records: Vec<_> = records
        .iter()
        .filter(|r| r.kind() == fitparser::profile::MesgNum::Record)
        .collect();
    let field = |index: usize, name: &str| {
        records[index]
            .fields()
            .iter()
            .find(|f| f.name() == name)
            .unwrap()
            .value()
            .clone()
    };
    assert_eq!(field(0, "enhanced_speed"), fitparser::Value::Float64(9.373));
    assert_eq!(field(1, "distance"), fitparser::Value::Float64(18.75));
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let restored = ActivityStore::open(dir.path().join("restored.sqlite"))
        .await
        .unwrap();
    let candidate = restored.prepare_restore(backup).await.unwrap();
    restored.restore(candidate).await.unwrap();
    assert_eq!(
        restored
            .with_database(|db| db.samples("virtual-ride"))
            .await
            .unwrap(),
        samples
    );
    assert_eq!(
        restored
            .activity("virtual-ride".into())
            .await
            .unwrap()
            .distance_method,
        Some(DistanceMethod::VirtualSpeed)
    );
    restored.close().await.unwrap();
    store.close().await.unwrap();
}
