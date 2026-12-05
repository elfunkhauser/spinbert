use super::*;
use training_core::{
    csc::CscMeasurement,
    revolutions::{CounterReading, WheelCircumference},
};

pub(super) async fn wait_for_setting(service: &RecordingService, mm: u16) -> RecordingStatus {
    tokio::time::timeout(Duration::from_secs(2), async {
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        crate::test_support::eventually(|| {
            let status = service.status();
            status
                .wheel_settings
                .iter()
                .any(|s| s.device_id == "wheel" && s.circumference_mm == Some(mm))
                .then_some(status)
        })
        .await
    })
    .await
    .expect("the stored wheel setting must eventually load")
}

#[tokio::test]
async fn slow_wheel_read_does_not_block_live_hr_or_recording_pause() {
    let (_directory, service) = crate::test_support::service().await;
    let origin = service.origin;
    let store = service.store.as_ref().unwrap();
    store
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2100).unwrap()),
        )
        .await
        .unwrap();
    crate::test_support::start(&service, "ride").await.unwrap();
    let held = store.hold_writer().await;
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
            crank: Some(CounterReading {
                revolutions: 1,
                event_time: 100,
            }),
        }),
    });
    service.note(SourceInput::Data {
        source: hr,
        generation: 1,
        at_ms,
        measurement: Measurement::HeartRate(training_core::heart_rate::HeartRateMeasurement {
            beats_per_minute: 125,
            sensor_contact: training_core::heart_rate::SensorContact::Detected,
            energy_expended_kj: None,
            rr_intervals_1024ths: Vec::new(),
        }),
    });
    let paused = tokio::time::timeout(Duration::from_secs(2), service.action(Action::Pause))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.state, "paused");
    assert_eq!(
        paused
            .metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(125.0)
    );
    assert_eq!(
        paused
            .metrics
            .iter()
            .find(|m| m.metric == "speed")
            .unwrap()
            .value,
        None
    );
    assert_eq!(paused.wheel_settings[0].circumference_mm, None);
    assert!(paused.wheel_settings[0].wheel_observed);
    drop(held);
    let loaded = wait_for_setting(&service, 2100).await;
    assert_eq!(loaded.state, "paused");
    assert_eq!(
        loaded
            .metrics
            .iter()
            .find(|m| m.metric == "speed")
            .unwrap()
            .value,
        None
    );
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
}

#[tokio::test]
async fn reconnect_replaces_pending_wheel_read_and_applies_only_the_new_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reconnect.sqlite");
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
    let held = store.hold_writer().await;
    let source = SourceId {
        device_id: "wheel".into(),
        channel: Channel::Csc,
    };
    crate::test_support::connect(&service, source.clone(), 1, origin.elapsed_ms());
    service
        .action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        })
        .await
        .unwrap();
    service.note(SourceInput::Disconnected {
        device_id: "wheel".into(),
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    crate::test_support::connect(&service, source.clone(), 2, origin.elapsed_ms());
    // A late disconnect for the retired connection must not cancel generation two's read.
    service.note(SourceInput::Disconnected {
        device_id: "wheel".into(),
        generation: 1,
        at_ms: origin.elapsed_ms(),
    });
    let pending = service
        .action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(pending.wheel_settings[0].circumference_mm, None);
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE device_settings SET wheel_circumference_mm=2200 WHERE device_id='wheel'",
            [],
        )
        .unwrap();
    drop(held);
    assert_eq!(
        wait_for_setting(&service, 2200).await.wheel_settings[0].circumference_mm,
        Some(2200)
    );
    service.note(SourceInput::Disconnected {
        device_id: "wheel".into(),
        generation: 2,
        at_ms: origin.elapsed_ms(),
    });
    let disconnected = service
        .action(Action::Preference {
            metric: Metric::Cadence,
            source: None,
        })
        .await
        .unwrap();
    assert!(disconnected.wheel_settings.is_empty());
}

#[tokio::test]
async fn wheel_read_failure_leaves_derived_speed_unavailable_without_stopping_live_input() {
    let (_directory, service) = crate::test_support::service().await;
    let origin = service.origin;
    service.store.as_ref().unwrap().close().await.unwrap();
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
    let failed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let status = service
                .action(Action::Preference {
                    metric: Metric::Cadence,
                    source: None,
                })
                .await
                .unwrap();
            if status
                .error
                .as_deref()
                .is_some_and(|e| e.contains("Wheel configuration could not be loaded"))
            {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(failed.state, "idle");
    assert_eq!(failed.wheel_settings[0].circumference_mm, None);
    assert!(failed.wheel_settings[0].wheel_observed);
    assert_eq!(
        failed
            .metrics
            .iter()
            .find(|m| m.metric == "speed")
            .unwrap()
            .value,
        None
    );
    assert_eq!(
        failed
            .metrics
            .iter()
            .find(|m| m.metric == "distance")
            .unwrap()
            .value,
        None
    );
}
