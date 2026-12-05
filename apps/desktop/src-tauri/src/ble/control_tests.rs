use super::*;

#[test]
fn control_queue_overflow_reports_loss_for_the_transport_generation() {
    tauri::async_runtime::block_on(async {
        let (events, mut incoming) = mpsc::channel(1);
        let frame = || TransportEvent::Control {
            device_id: "trainer".into(),
            generation: 3,
            event: ControlEvent::Status {
                generation: 19,
                received_at_ms: 100,
                bytes: vec![0xff],
            },
        };
        events.try_send(frame()).unwrap();
        let forward = forward_event(&events, frame());
        futures::pin_mut!(forward);
        assert!(futures::poll!(forward.as_mut()).is_pending());
        assert!(matches!(
            incoming.recv().await,
            Some(TransportEvent::Control {
                generation: 3,
                event: ControlEvent::Status { generation: 19, .. },
                ..
            })
        ));
        assert!(!forward.await);
        assert!(
            matches!(incoming.recv().await, Some(TransportEvent::Disconnected { device_id, generation: 3, error: Some(BleError::Overflow) }) if device_id == "trainer")
        );
        drop(incoming);
        assert!(!forward_event(&events, frame()).await);
    });
}

#[test]
fn advertised_modes_validate_both_range_layouts_and_optional_grade_bounds() {
    let mut info = crate::simulator::info();
    info.feature_bytes = Some(vec![1, 0x40, 0, 0, 0x0c, 0xa0, 0, 0]);
    for (bytes, min, max, step) in [
        (vec![1, 20, 1], 100, 200, 100),
        (vec![0, 20, 1], 0, 200, 100),
        (vec![0, 0, 100, 0, 1, 0], 0, 100, 1),
    ] {
        info.supported_resistance_range_bytes = Some(bytes);
        let caps = info.control_capabilities().unwrap();
        let limits = caps.resistance_limits.unwrap();
        assert_eq!(limits.minimum_tenths, min);
        assert_eq!(limits.maximum_tenths, max);
        assert_eq!(limits.increment_tenths, step);
        assert!(caps.inclination_range.is_none());
    }
    for bad in [
        vec![],
        vec![0, 20, 0],
        vec![20, 0, 1],
        vec![0; 5],
        vec![0, 0, 0, 1, 1, 0],
    ] {
        info.supported_resistance_range_bytes = Some(bad);
        assert!(
            info.control_capabilities()
                .unwrap()
                .resistance_limits
                .is_none()
        );
    }
    info.supported_inclination_range_bytes = None;
    let limits = info
        .control_capabilities()
        .unwrap()
        .simulation_limits
        .unwrap();
    assert_eq!(
        (
            limits.minimum_grade_hundredths_percent,
            limits.maximum_grade_hundredths_percent
        ),
        (-1000, 1000)
    );
    info.supported_inclination_range_bytes = Some(vec![]);
    assert!(
        info.control_capabilities()
            .unwrap()
            .simulation_limits
            .is_none()
    );
}

#[test]
fn conflicting_or_implausible_incline_disables_both_grade_modes() {
    let mut info = crate::simulator::info();
    for range in [
        None,
        Some(vec![0, 0, 0xff, 0x7f, 1, 0]),
        Some(vec![0x05, 0xff, 0, 0, 1, 0]),
    ] {
        info.supported_inclination_range_bytes = range;
        let caps = info.control_capabilities().unwrap();
        assert!(caps.features.targets_inclination() && caps.features.simulates_indoor_bike());
        assert!(caps.inclination_range.is_none() && caps.simulation_limits.is_none());
    }
}
