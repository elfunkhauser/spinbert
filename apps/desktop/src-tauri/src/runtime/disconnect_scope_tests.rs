use super::*;
use crate::sensors::MeasurementProtocol;

#[tokio::test]
async fn rider_disconnect_forgets_only_that_devices_metric_choices_on_restart() {
    use training_core::sources::Metric;
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    runtime.connect_sensor("simulated-hr").await.unwrap();
    for (metric, device_id) in [
        (Metric::HeartRate, "simulated-hr"),
        (Metric::Power, "pedals"),
    ] {
        runtime
            .recording_action(Action::Preference {
                metric,
                source: Some(SourceId {
                    device_id: device_id.into(),
                    channel: if metric == Metric::HeartRate {
                        SourceChannel::HeartRate
                    } else {
                        SourceChannel::CyclingPower
                    },
                }),
            })
            .await
            .unwrap();
    }
    runtime.disconnect_sensor("simulated-hr").await.unwrap();
    runtime
        .service()
        .unwrap()
        .unwrap()
        .store
        .as_ref()
        .unwrap()
        .close()
        .await
        .unwrap();
    drop(runtime);
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let status = runtime
        .recording_action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1,
        })
        .await
        .unwrap();
    assert!(
        status
            .metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .preferred
            .is_none()
    );
    assert_eq!(
        status
            .metrics
            .iter()
            .find(|m| m.metric == "power")
            .unwrap()
            .preferred
            .as_ref()
            .unwrap()
            .device_id,
        "pedals"
    );
}

#[test]
fn full_disconnect_allows_the_previous_primary_to_connect_as_a_sensor() {
    tauri::async_runtime::block_on(async {
        let runtime = SessionRuntime::new(true);
        runtime.connect("simulated-ftms", None).await.unwrap();
        runtime.disconnect().await.unwrap();

        let sensor = runtime.connect_sensor("simulated-ftms").await.unwrap();
        assert_eq!(sensor.device.id, "simulated-ftms");
        runtime.disconnect().await.unwrap();
    });
}

#[test]
fn individual_disconnect_preserves_other_devices_and_shutdown_closes_all() {
    tauri::async_runtime::block_on(async {
        let runtime = SessionRuntime::new(true);
        {
            let mut state = runtime.lock().unwrap();
            state.core.begin_connection(0).unwrap();
            state.primary_device = Some("simulated-ftms".into());
            connect_test_sensor(
                &mut state,
                "simulated-ftms",
                vec![MeasurementProtocol::Ftms],
            );
            connect_test_sensor(&mut state, "strap", vec![MeasurementProtocol::HeartRate]);
        }
        runtime.disconnect_sensor("simulated-ftms").await.unwrap();
        {
            let state = runtime.lock().unwrap();
            assert_eq!(
                state.core.snapshot().connection,
                training_core::session::ConnectionState::Disconnected
            );
            assert!(
                state
                    .sensors
                    .statuses()
                    .into_iter()
                    .find(|s| s.device_id == "strap")
                    .unwrap()
                    .connected
            );
        }
        runtime.disconnect().await.unwrap();
        assert!(
            runtime
                .lock()
                .unwrap()
                .sensors
                .statuses()
                .iter()
                .all(|s| !s.connected && !s.connecting)
        );
    });
}
