use super::*;
use crate::{ble::BleError, sensors::MeasurementProtocol};
#[test]
fn mixed_streams_and_equal_generation_numbers_cannot_cross_device_links() {
    let mut state = SessionState {
        primary_device: Some("trainer-a".into()),
        ..SessionState::default()
    };
    state.core.begin_connection(0).unwrap();
    let generation = connect_test_sensor(&mut state, "trainer-a", vec![MeasurementProtocol::Ftms]);

    let hr = connect_test_sensor(&mut state, "strap", vec![MeasurementProtocol::HeartRate]);

    state.ingest(TransportEvent::Notification {
        device_id: "trainer-a".into(),
        generation,
        received_at_ms: 100,
        bytes: vec![0x40, 0, 0, 0, 183, 0],
    });
    state.ingest(TransportEvent::SensorNotification {
        device_id: "strap".into(),
        generation: hr,
        protocol: MeasurementProtocol::HeartRate,
        received_at_ms: 100,
        bytes: vec![0, 142],
    });
    let meter = connect_test_sensor(
        &mut state,
        "meter",
        vec![MeasurementProtocol::CyclingPower, MeasurementProtocol::Csc],
    );

    for (protocol, bytes) in [
        (MeasurementProtocol::CyclingPower, vec![0, 0, 180, 0]),
        (MeasurementProtocol::Csc, vec![2, 10, 0, 0, 4]),
    ] {
        state.ingest(TransportEvent::SensorNotification {
            device_id: "meter".into(),
            generation: meter,
            protocol,
            received_at_ms: 100,
            bytes,
        });
    }
    assert_eq!(
        state
            .sensors
            .statuses()
            .into_iter()
            .find(|s| s.device_id == "meter")
            .unwrap()
            .reported_roles,
        vec![
            crate::sensors::SensorRole::Power,
            crate::sensors::SensorRole::Cadence
        ]
    );
    assert_eq!(state.core.snapshot().power.unwrap().watts, 183);
    state.ingest(TransportEvent::Disconnected {
        device_id: "strap".into(),
        generation: hr,
        error: Some(BleError::PermissionDenied),
    });
    assert_eq!(
        state.core.snapshot().connection,
        training_core::session::ConnectionState::Connected
    );
    assert_eq!(
        state
            .sensors
            .statuses()
            .into_iter()
            .find(|s| s.device_id == "strap")
            .unwrap()
            .error,
        Some(BleError::PermissionDenied)
    );
    // Another trainer starts at transport generation 1, while legacy projection is generation 2.
    state.sensors.disconnect("trainer-a", generation, None);
    state.primary_device = Some("trainer-b".into());
    state.core.begin_connection(200).unwrap();
    let next = connect_test_sensor(&mut state, "trainer-b", vec![MeasurementProtocol::Ftms]);
    assert_eq!(next, generation);
    state.ingest(TransportEvent::Notification {
        device_id: "trainer-a".into(),
        generation,
        received_at_ms: 300,
        bytes: vec![0x40, 0, 0, 0, 99, 0],
    });
    state.ingest(TransportEvent::Disconnected {
        device_id: "trainer-a".into(),
        generation,
        error: None,
    });
    assert_eq!(
        state.core.snapshot().connection,
        training_core::session::ConnectionState::Connected
    );
    assert_eq!(state.core.snapshot().power, None);
    state.ingest(TransportEvent::Notification {
        device_id: "trainer-b".into(),
        generation: next,
        received_at_ms: 400,
        bytes: vec![0x40, 0, 0, 0, 184, 0],
    });
    assert_eq!(state.core.snapshot().power.unwrap().watts, 184);
}
