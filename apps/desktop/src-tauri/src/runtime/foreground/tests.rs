use super::*;
use crate::{
    control_io::{ControlEvent, simulator::Scenario},
    test_support::{eventually, start},
};
use training_core::ftms::{
    control::ProcedureResult,
    procedure::{Command, Outcome, State},
    targets::Target,
};

const TRAINER: &str = "simulated-ftms";
const SENSOR: &str = "simulated-hr";

async fn setup() -> (
    tempfile::TempDir,
    Arc<SessionRuntime>,
    Arc<RecordingService>,
) {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    (directory, runtime, service)
}

fn foreground(runtime: &SessionRuntime) -> u64 {
    runtime.set_backgrounded(false);
    runtime.lock().unwrap().foreground_revision().unwrap()
}

fn report_disconnect(runtime: &SessionRuntime, id: &str) {
    runtime
        .lock()
        .unwrap()
        .ingest(TransportEvent::Disconnected {
            device_id: id.into(),
            generation: 1,
            error: None,
        });
}

async fn transport_loss(runtime: &SessionRuntime, id: &str, generation: u64) {
    runtime
        .transport()
        .await
        .unwrap()
        .disconnect_device(id)
        .await
        .unwrap();
    runtime
        .events
        .send(TransportEvent::Disconnected {
            device_id: id.into(),
            generation,
            error: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn unexpected_loss_reconnects_a_sensor_with_fresh_telemetry() {
    let (_directory, runtime, service) = setup().await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    transport_loss(&runtime, SENSOR, 1).await;
    eventually(|| runtime.lock().unwrap().reconnect_notice(SENSOR)).await;
    eventually(|| {
        (runtime
            .lock()
            .unwrap()
            .sensors
            .connected_device(SENSOR, 2)
            .is_some()
            && metric(&service, "heart_rate").is_some())
        .then_some(())
    })
    .await;
    report_disconnect(&runtime, SENSOR);
    assert!(runtime.lock().unwrap().sensors.matches(SENSOR, 2));
    assert!(runtime.lock().unwrap().reconnect_notice(SENSOR).is_none());
}

#[tokio::test]
async fn absent_sensor_exhausts_its_retry_window() {
    let (_directory, runtime, _service) = setup().await;
    // The simulator cannot rediscover this previously connected device.
    let id = "unavailable-strap";
    connect_test_sensor(
        &mut runtime.lock().unwrap(),
        id,
        vec![crate::sensors::MeasurementProtocol::HeartRate],
    );
    transport_loss(&runtime, id, 1).await;
    let notice = eventually(|| runtime.lock().unwrap().reconnect_notice(id)).await;
    assert!(notice.contains("Reconnecting"));
    await_reconnect_expiry(&runtime, id).await;
    let generation = runtime.lock().unwrap().sensors.generation(id).unwrap();
    // Five attempts at approximately 1, 3, 7, 15 and 23 seconds.
    assert!((3..=6).contains(&generation));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        runtime.lock().unwrap().sensors.generation(id),
        Some(generation)
    );
}

async fn await_reconnect_expiry(runtime: &SessionRuntime, id: &str) {
    tokio::time::timeout(Duration::from_secs(35), async {
        loop {
            if runtime
                .lock()
                .unwrap()
                .reconnect_notice(id)
                .is_some_and(|message| message.contains("Couldn’t reconnect"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}

#[cfg(all(debug_assertions, desktop))]
#[tokio::test]
async fn simulated_trainer_refuses_to_return_until_reconnect_expires() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    runtime.simulate_trainer_loss(false).await.unwrap();
    let notice = eventually(|| runtime.lock().unwrap().reconnect_notice(TRAINER)).await;
    assert!(notice.contains("Reconnecting"));
    await_reconnect_expiry(&runtime, TRAINER).await;
    let state = runtime.lock().unwrap();
    assert!(state.sensors.generation(TRAINER).unwrap() > 1);
    assert_eq!(
        state.core.snapshot().connection,
        training_core::session::ConnectionState::Disconnected
    );
}

#[tokio::test]
async fn rider_disconnect_and_sleep_cancel_sensor_retries() {
    let (_directory, runtime, service) = setup().await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    runtime.disconnect_sensor(SENSOR).await.unwrap();
    transport_loss(&runtime, SENSOR, 1).await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert!(runtime.lock().unwrap().reconnect_notice(SENSOR).is_none());
    assert_eq!(runtime.lock().unwrap().sensors.generation(SENSOR), Some(1));

    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    transport_loss(&runtime, SENSOR, 2).await;
    eventually(|| runtime.lock().unwrap().reconnect_notice(SENSOR)).await;
    service.set_suspended(true);
    service.set_suspended(false);
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(runtime.lock().unwrap().sensors.generation(SENSOR), Some(2));
    assert!(runtime.lock().unwrap().reconnect_notice(SENSOR).is_none());
}

#[tokio::test]
async fn shutdown_cancels_a_pending_sensor_retry() {
    let (_directory, runtime, service) = setup().await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    transport_loss(&runtime, SENSOR, 1).await;
    eventually(|| runtime.lock().unwrap().reconnect_notice(SENSOR)).await;
    runtime.finish_for_exit().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let state = runtime.lock().unwrap();
    assert!(state.reconnect_notice(SENSOR).is_none());
    assert_eq!(state.sensors.generation(SENSOR), Some(1));
}

#[tokio::test]
async fn returning_trainer_streams_until_rider_confirms_control() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    #[cfg(all(debug_assertions, desktop))]
    runtime.simulate_trainer_loss(true).await.unwrap();
    #[cfg(not(all(debug_assertions, desktop)))]
    transport_loss(&runtime, TRAINER, 1).await;
    eventually(|| service.control_state()?.confirmation_required.then_some(())).await;
    assert!(runtime.lock().unwrap().sensors.generation(TRAINER).unwrap() > 1);
    eventually(|| {
        runtime
            .lock()
            .unwrap()
            .reconnect_notice(TRAINER)
            .is_none()
            .then_some(())
    })
    .await;
    eventually(|| metric(&service, "power")).await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
    assert!(service.reacquire_generation().is_none());
    service.reset_before_disconnect(2).await.unwrap();
    assert!(indications(&runtime, 2).await.is_empty());

    service.trainer_command(2, Command::Acquire).await.unwrap();
    eventually(|| {
        (service.control_state()?.ready && service.control_snapshot()?.state == State::Owned)
            .then_some(())
    })
    .await;
    assert!(
        service
            .control_snapshot()
            .unwrap()
            .acknowledged_target
            .is_none()
    );
}

fn metric(service: &RecordingService, name: &str) -> Option<f64> {
    service
        .status()
        .metrics
        .into_iter()
        .find(|metric| metric.metric == name)?
        .value
}

async fn indications(runtime: &SessionRuntime, link: u64) -> Vec<Vec<u8>> {
    let transport = runtime.transport().await.unwrap();
    let Transport::Simulated(simulator) = &*transport else {
        panic!("expected simulator");
    };
    simulator
        .control_indications
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            ControlEvent::Indication {
                generation, bytes, ..
            } if *generation == link => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}

async fn connect_loaded_trainer(runtime: &SessionRuntime, service: &RecordingService) {
    runtime.connect(TRAINER, Some(100)).await.unwrap();
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(Target::Power(100))).then_some(())
    })
    .await;
}

async fn await_trainer_confirmation(service: &RecordingService, generation: u64) {
    eventually(|| {
        let control = service.control_state()?;
        (control.confirmation_required && control.snapshot.generation == generation).then_some(())
    })
    .await;
}

#[tokio::test]
async fn background_and_return_keep_healthy_equipment_control_and_recording_active() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    start(&service, "mobile-ride").await.unwrap();
    let revision = service.control_fence().revision().unwrap();
    let before = indications(&runtime, 1).await;

    runtime.set_backgrounded(true);
    eventually(|| (service.status().active_ms.parse::<u64>().unwrap() >= 500).then_some(())).await;
    assert!(metric(&service, "power").is_some());
    assert!(metric(&service, "heart_rate").is_some());
    assert_eq!(service.control_fence().revision(), Some(revision));

    runtime.set_backgrounded(false);
    {
        let state = runtime.lock().unwrap();
        assert_eq!(state.foreground_revision(), None);
        assert!(state.sensors.matches(TRAINER, 1));
        assert!(state.sensors.matches(SENSOR, 1));
    }
    let status = service.status();
    assert_eq!(status.state, "recording");
    assert_eq!(status.pause_reason, None);
    assert_eq!(status.active_ms, status.elapsed_ms);
    assert_eq!(status.activity_id.as_deref(), Some("mobile-ride"));
    let control = service.control_snapshot().unwrap();
    assert_eq!(control.state, State::Owned);
    assert_eq!(control.acknowledged_target, Some(Target::Power(100)));
    assert_eq!(indications(&runtime, 1).await, before);
    assert_eq!(service.unconfirmed_stop_generation(), None);
}

#[tokio::test]
async fn silent_trainer_reconnects_once_and_leaves_the_fresh_sensor_connected() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    runtime.set_backgrounded(true);
    // Stop packets without reporting a disconnection to the runtime.
    runtime
        .transport()
        .await
        .unwrap()
        .disconnect_device(TRAINER)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(
        training_core::activity::Metric::Power.freshness_ms(),
    ))
    .await;

    let revision = foreground(&runtime);
    assert!(runtime.lock().unwrap().sensors.matches(TRAINER, 1));
    assert!(runtime.lock().unwrap().sensors.matches(SENSOR, 1));
    assert!(metric(&service, "heart_rate").is_some());
    let (first, duplicate) = tokio::join!(
        runtime.recover_equipment(revision),
        runtime.recover_equipment(revision),
    );
    first.unwrap();
    duplicate.unwrap();
    runtime.set_backgrounded(false);
    runtime.recover_equipment(revision).await.unwrap();

    await_trainer_confirmation(&service, 2).await;
    assert!(indications(&runtime, 2).await.is_empty());
    eventually(|| metric(&service, "power")).await;
    eventually(|| metric(&service, "heart_rate")).await;
    assert!(runtime.lock().unwrap().sensors.matches(TRAINER, 2));
    assert!(runtime.lock().unwrap().sensors.matches(SENSOR, 1));
    assert_eq!(runtime.lock().unwrap().foreground_revision(), None);
}

#[tokio::test]
async fn real_disconnect_on_return_reconnects_once_and_ignores_old_events() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    runtime.set_backgrounded(true);
    report_disconnect(&runtime, TRAINER);
    let revision = foreground(&runtime);
    runtime.recover_equipment(revision).await.unwrap();
    report_disconnect(&runtime, TRAINER);
    eventually(|| metric(&service, "power")).await;
    await_trainer_confirmation(&service, 2).await;
    assert!(indications(&runtime, 2).await.is_empty());
    assert!(runtime.lock().unwrap().sensors.matches(TRAINER, 2));
}

#[tokio::test]
async fn a_new_background_transition_cancels_queued_recovery() {
    let (_directory, runtime, service) = setup().await;
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    runtime.set_backgrounded(true);
    report_disconnect(&runtime, SENSOR);
    let revision = foreground(&runtime);
    let transport = runtime.transport.lock().await;
    let mut recovery = std::pin::pin!(runtime.recover_equipment(revision));
    assert!(futures::poll!(recovery.as_mut()).is_pending());
    runtime.set_backgrounded(true);
    drop(transport);
    recovery.await.unwrap();
    assert_eq!(runtime.lock().unwrap().sensors.generation(SENSOR), Some(1));

    let next = foreground(&runtime);
    assert_ne!(revision, next);
    runtime.recover_equipment(next).await.unwrap();
    eventually(|| metric(&service, "heart_rate")).await;
    assert!(runtime.lock().unwrap().sensors.matches(SENSOR, 2));
}

#[tokio::test]
async fn telemetry_resuming_while_recovery_waits_for_transport_keeps_both_links() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.connect(TRAINER, None).await.unwrap();
    runtime.connect_sensor(SENSOR).await.unwrap();
    {
        let mut transport = runtime.transport().await.unwrap();
        transport.disconnect_device(TRAINER).await.unwrap();
        transport.disconnect_device(SENSOR).await.unwrap();
    }
    runtime.initialize_recording(directory.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let (writer, mut responses, _) = crate::control_io::simulator::connection(
        1,
        service.control_fence(),
        runtime.origin,
        Scenario::Acknowledge,
    );
    service.note_control(ControlEvent::Ready {
        device_id: TRAINER.into(),
        generation: 1,
        requested_at_ms: runtime.origin.elapsed_ms(),
        capabilities: crate::control_io::simulator::CAPABILITIES,
        writer,
    });
    service.note_control(responses.recv().await.unwrap());
    eventually(|| (service.control_snapshot()?.state == State::Owned).then_some(())).await;
    service
        .trainer_command(1, Command::Power(100))
        .await
        .unwrap();
    service.note_control(responses.recv().await.unwrap());
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(Target::Power(100))).then_some(())
    })
    .await;
    let fence = service.control_fence().revision();

    runtime.set_backgrounded(true);
    tokio::time::sleep(Duration::from_millis(
        training_core::activity::Metric::HeartRate.freshness_ms(),
    ))
    .await;
    let revision = foreground(&runtime);
    let transport = runtime.transport.lock().await;
    let mut recovery = std::pin::pin!(runtime.recover_equipment(revision));
    assert!(futures::poll!(recovery.as_mut()).is_pending());
    {
        let mut state = runtime.lock().unwrap();
        let received_at_ms = runtime.origin.elapsed_ms();
        state.ingest(TransportEvent::Notification {
            device_id: TRAINER.into(),
            generation: 1,
            received_at_ms,
            bytes: vec![0x40, 0, 0, 0, 100, 0],
        });
        state.ingest(TransportEvent::SensorNotification {
            device_id: SENSOR.into(),
            generation: 1,
            protocol: crate::sensors::MeasurementProtocol::HeartRate,
            received_at_ms,
            bytes: vec![0, 110],
        });
    }
    drop(transport);
    tokio::select! {
        biased;
        response = responses.recv() => panic!("unexpected trainer response: {response:?}"),
        result = recovery => result.unwrap(),
    }
    let state = runtime.lock().unwrap();
    assert!(state.sensors.matches(TRAINER, 1));
    assert!(state.sensors.matches(SENSOR, 1));
    assert_eq!(service.control_fence().revision(), fence);
    let control = service.control_snapshot().unwrap();
    assert_eq!(control.state, State::Owned);
    assert_eq!(control.acknowledged_target, Some(Target::Power(100)));
}

#[tokio::test]
async fn manual_disconnect_or_connect_takes_precedence_over_queued_recovery() {
    for reconnect in [false, true] {
        let (_directory, runtime, service) = setup().await;
        runtime.connect_sensor(SENSOR).await.unwrap();
        eventually(|| metric(&service, "heart_rate")).await;
        runtime.set_backgrounded(true);
        report_disconnect(&runtime, SENSOR);
        let revision = foreground(&runtime);
        let transport = runtime.transport.lock().await;
        let mut recovery = std::pin::pin!(runtime.recover_equipment(revision));
        assert!(futures::poll!(recovery.as_mut()).is_pending());
        let mut manual = std::pin::pin!(async {
            if reconnect {
                runtime.connect_sensor(SENSOR).await.unwrap();
            } else {
                runtime.disconnect_sensor(SENSOR).await.unwrap();
            }
        });
        assert!(futures::poll!(manual.as_mut()).is_pending());
        drop(transport);
        recovery.await.unwrap();
        manual.await;
        let state = runtime.lock().unwrap();
        assert!(!state.sensors.matches(SENSOR, 1));
        assert_eq!(state.sensors.matches(SENSOR, 2), reconnect);
        assert_eq!(
            state.sensors.generation(SENSOR),
            Some(if reconnect { 2 } else { 1 })
        );
    }
}

#[tokio::test]
async fn rejected_reset_keeps_the_stop_warning_and_blocks_starting_power() {
    let (_directory, runtime, service) = setup().await;
    connect_loaded_trainer(&runtime, &service).await;
    runtime.set_backgrounded(true);
    if let Transport::Simulated(simulator) = &mut *runtime.transport().await.unwrap() {
        simulator.control_scenario = Scenario::RejectReset;
    }
    report_disconnect(&runtime, TRAINER);
    let revision = foreground(&runtime);
    runtime.recover_equipment(revision).await.unwrap();
    eventually(|| service.control_state()?.confirmation_required.then_some(())).await;
    assert!(indications(&runtime, 2).await.is_empty());
    service.trainer_command(2, Command::Acquire).await.unwrap();
    eventually(|| {
        let control = service.control_state()?;
        (control.snapshot.generation == 2
            && control.outcome
                == Some(Outcome::Rejected {
                    command: Command::Reset,
                    result: ProcedureResult::Failed,
                }))
        .then_some(())
    })
    .await;
    assert_eq!(service.unconfirmed_stop_generation(), Some(1));
    assert_eq!(
        indications(&runtime, 2).await,
        [vec![0x80, 0, 1], vec![0x80, 1, 4]]
    );
    eventually(|| metric(&service, "power")).await;
}

#[tokio::test]
async fn a_recycled_trainer_gets_no_automatic_target_during_an_active_ride() {
    let (_directory, runtime, service) = setup().await;
    runtime.connect(TRAINER, None).await.unwrap();
    runtime.connect_sensor(SENSOR).await.unwrap();
    eventually(|| metric(&service, "power")).await;
    start(&service, "mobile-ride").await.unwrap();
    runtime.set_backgrounded(true);
    report_disconnect(&runtime, TRAINER);
    let revision = foreground(&runtime);
    assert_eq!(service.status().state, "recording");
    runtime.recover_equipment(revision).await.unwrap();
    await_trainer_confirmation(&service, 2).await;
    eventually(|| metric(&service, "power")).await;
    eventually(|| metric(&service, "heart_rate")).await;
    // Wait past the normal starting-power settling time.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(indications(&runtime, 2).await.is_empty());
    let recording = service.status();
    assert_eq!(recording.state, "recording");
    assert_eq!(recording.pause_reason, None);
    assert_eq!(recording.activity_id.as_deref(), Some("mobile-ride"));
    assert!(runtime.lock().unwrap().sensors.matches(SENSOR, 1));
}
