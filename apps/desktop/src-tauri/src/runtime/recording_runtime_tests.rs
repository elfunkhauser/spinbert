use super::*;
use crate::{ble::BleError, sensors::MeasurementProtocol};

#[test]
fn recording_input_failure_keeps_storage_healthy_in_the_snapshot() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.service().unwrap().unwrap();
        crate::test_support::start(&service, "ride").await.unwrap();
        crate::test_support::connect(
            &service,
            SourceId {
                device_id: "strap".into(),
                channel: SourceChannel::HeartRate,
            },
            1,
            u64::MAX,
        );
        crate::test_support::eventually(|| (service.status().state == "interrupted").then_some(()))
            .await;

        let (sent, mut snapshots) = mpsc::unbounded_channel();
        let channel = Channel::new(move |body| {
            sent.send(body.deserialize::<serde_json::Value>().unwrap())
                .unwrap();
            Ok(())
        });
        let mut state = runtime.lock().unwrap();
        state.watcher = Some(Watcher {
            id: "watch".into(),
            channel,
            pending: None,
        });
        state.publish();
        let snapshot = snapshots.try_recv().unwrap();
        assert_eq!(snapshot["recording"]["storage"], "healthy");
        assert_eq!(snapshot["error"]["code"]["type"], "internal");
        assert_eq!(
            snapshot["error"]["message"],
            "Recording interrupted: input time or buffer discontinuity."
        );
    });
}

#[test]
fn native_parsed_telemetry_and_close_finalize_the_same_activity() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime
            .recording_action(Action::Start {
                activity_id: "ride".into(),
                start_utc_ms: 1,
            })
            .await
            .unwrap();
        {
            let mut state = runtime.lock().unwrap();
            let generation =
                connect_test_sensor(&mut state, "strap", vec![MeasurementProtocol::HeartRate]);

            state.ingest(TransportEvent::SensorNotification {
                device_id: "strap".into(),
                generation,
                protocol: crate::sensors::MeasurementProtocol::HeartRate,
                received_at_ms: runtime.origin.elapsed_ms(),
                bytes: vec![0, 120],
            });
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        let observer = rusqlite::Connection::open(dir.path().join("activities.sqlite")).unwrap();
        observer.execute_batch("CREATE TRIGGER fail_close BEFORE UPDATE ON activities WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected close failure'); END;").unwrap();
        assert_eq!(runtime.finish_for_exit().await, Err(ExitError::Recording));
        {
            let state = runtime.lock().unwrap();
            assert_eq!(
                state.recording.as_ref().unwrap().status().state,
                "finishing"
            );
            assert!(matches!(
                state.recording_error.as_ref().unwrap().code,
                ErrorCode::Storage
            ));
        }
        observer.execute_batch("DROP TRIGGER fail_close;").unwrap();
        runtime.cancel_exit();
        runtime.finish_for_exit().await.unwrap();
        let status = {
            let state = runtime.lock().unwrap();
            state.recording.as_ref().unwrap().status()
        };
        assert_eq!(status.state, "completed");
        assert_eq!(status.activity_id.as_deref(), Some("ride"));
        assert_eq!(status.elapsed_ms, status.persisted_through_ms);
        let (saved, hr): (String, f64) = observer.query_row(
            "SELECT a.state,s.heart_rate FROM activities a JOIN activity_samples s ON a.id=s.activity_id WHERE s.heart_rate IS NOT NULL LIMIT 1",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).unwrap();
        assert_eq!(saved, "completed");
        assert!((hr - 120.0).abs() < 1e-9);
        // Closing again does not create another recording or repeat finalization.
        assert_eq!(
            runtime.finish_recording().await.unwrap().activity_id,
            status.activity_id
        );
        assert_eq!(
            observer
                .query_row("SELECT count(*) FROM activities", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    });
}
#[test]
fn permission_or_adapter_loss_does_not_end_recording() {
    tauri::async_runtime::block_on(async {
        for error in [BleError::PermissionDenied, BleError::AdapterOff] {
            let dir = tempfile::tempdir().unwrap();
            let runtime = SessionRuntime::new(true);
            runtime.initialize_recording(dir.path().into()).await;
            runtime
                .recording_action(Action::Start {
                    activity_id: "sensor-loss".into(),
                    start_utc_ms: 1,
                })
                .await
                .unwrap();
            let generation = {
                let mut state = runtime.lock().unwrap();
                let generation = connect_test_sensor(
                    &mut state,
                    "simulated-hr",
                    vec![MeasurementProtocol::HeartRate],
                );
                state.ingest(TransportEvent::SensorNotification {
                    device_id: "simulated-hr".into(),
                    generation,
                    protocol: crate::sensors::MeasurementProtocol::HeartRate,
                    received_at_ms: runtime.origin.elapsed_ms(),
                    bytes: vec![0, 120],
                });
                generation
            };
            let before = runtime
                .recording_action(Action::Preference {
                    metric: training_core::sources::Metric::HeartRate,
                    source: None,
                })
                .await
                .unwrap();
            assert_eq!(before.state, "recording");
            assert_eq!(
                before
                    .metrics
                    .iter()
                    .find(|m| m.metric == "heart_rate")
                    .unwrap()
                    .value,
                Some(120.0)
            );
            tokio::time::sleep(Duration::from_millis(120)).await;
            runtime
                .lock()
                .unwrap()
                .ingest(TransportEvent::Disconnected {
                    device_id: "simulated-hr".into(),
                    generation,
                    error: Some(error),
                });
            let lost = runtime
                .recording_action(Action::Preference {
                    metric: training_core::sources::Metric::HeartRate,
                    source: None,
                })
                .await
                .unwrap();
            assert_eq!(lost.state, "recording");
            assert_eq!(
                lost.metrics
                    .iter()
                    .find(|m| m.metric == "heart_rate")
                    .unwrap()
                    .value,
                None
            );
            tokio::time::sleep(Duration::from_millis(120)).await;
            runtime.finish_recording().await.unwrap();
            let finished = runtime.lock().unwrap().recording.as_ref().unwrap().status();
            assert_eq!(finished.state, "completed");
            assert!(
                finished.active_ms.parse::<u64>().unwrap() > lost.active_ms.parse::<u64>().unwrap()
            );
            let observer =
                rusqlite::Connection::open(dir.path().join("activities.sqlite")).unwrap();
            let (state, known, missing): (String, i64, i64) = observer.query_row(
                "SELECT a.state, sum(s.heart_rate IS NOT NULL), sum(s.heart_rate IS NULL) FROM activities a JOIN activity_samples s ON a.id=s.activity_id GROUP BY a.id",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).unwrap();
            assert_eq!(state, "completed");
            assert!(known > 0 && missing > 0);
            assert_eq!(
                observer
                    .query_row("SELECT count(*) FROM activities", [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    });
}

#[test]
fn start_retries_a_busy_library_and_saves_after_it_is_released() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("activities.sqlite");
        let holder = training_desktop::storage::ActivityStore::open(path)
            .await
            .unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(directory.path().into()).await;
        let start = || Action::Start {
            activity_id: "retry-ride".into(),
            start_utc_ms: 1000,
        };
        let error = runtime.recording_action(start()).await.unwrap_err();
        assert!(error.message.contains("Close any other open copy"));
        holder.close().await.unwrap();
        let started = runtime.recording_action(start()).await.unwrap();
        assert_eq!(started.state, "recording");
        runtime
            .recording_action(Action::Finish { end_utc_ms: 2000 })
            .await
            .unwrap();
        let store = runtime.store().unwrap().unwrap();
        assert_eq!(store.rides(0).await.unwrap()[0].state, "completed");
    });
}

#[test]
fn storage_startup_failure_keeps_live_hr_and_rejects_recording() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("not-a-directory");
        std::fs::write(&blocked, b"owned failure fixture").unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(blocked).await;
        {
            let mut state = runtime.lock().unwrap();
            let generation = connect_test_sensor(
                &mut state,
                "simulated-hr",
                vec![MeasurementProtocol::HeartRate],
            );
            state.ingest(TransportEvent::SensorNotification {
                device_id: "simulated-hr".into(),
                generation,
                protocol: crate::sensors::MeasurementProtocol::HeartRate,
                received_at_ms: runtime.origin.elapsed_ms(),
                bytes: vec![0, 121],
            });
        }
        let live = runtime
            .recording_action(Action::Preference {
                metric: training_core::sources::Metric::HeartRate,
                source: None,
            })
            .await
            .unwrap();
        assert_eq!(live.storage, "unavailable");
        {
            let mut state = runtime.lock().unwrap();
            state.watcher = Some(Watcher {
                id: "watch".into(),
                channel: Channel::new(|body| {
                    let snapshot = body.deserialize::<serde_json::Value>().unwrap();
                    assert_eq!(snapshot["recording"]["storage"], "unavailable");
                    assert!(snapshot["error"].is_null());
                    Ok(())
                }),
                pending: None,
            });
            state.publish();
            assert!(state.watcher.as_ref().unwrap().pending.is_some());
            state.watcher = None;
        }
        assert_eq!(
            live.metrics
                .iter()
                .find(|m| m.metric == "heart_rate")
                .unwrap()
                .value,
            Some(121.0)
        );
        assert!(
            runtime
                .recording_action(Action::Start {
                    activity_id: "never-created".into(),
                    start_utc_ms: 1
                })
                .await
                .is_err()
        );
        let state = runtime.lock().unwrap();
        let status = state.recording.as_ref().unwrap().status();
        assert_eq!(status.state, "idle");
        assert!(status.activity_id.is_none());
    });
}
