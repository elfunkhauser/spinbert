use super::*;
use crate::test_support::eventually;
use training_core::ftms::procedure::Command;
use training_core::ftms::targets::Target;
use training_core::session::ConnectionState;
use training_desktop::control_dispatch::DispatchError;

fn owned_snapshot(
    service: &training_desktop::recording_service::RecordingService,
) -> Option<training_core::ftms::procedure::Snapshot> {
    use training_core::ftms::procedure::State;
    let status = service.control_state()?;
    (status.ready && status.snapshot.state == State::Owned).then_some(status.snapshot)
}

#[tokio::test]
async fn starting_power_is_applied_again_after_an_idle_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let id = "simulated-ftms";
    for watts in [0, 2001] {
        let error = runtime.connect(id, Some(watts)).await.unwrap_err();
        assert_eq!(
            error.message,
            "Starting power must be between 1 and 2000 W."
        );
    }
    let mut generation = 0;
    for _ in 0..2 {
        runtime.connect(id, Some(100)).await.unwrap();
        generation = eventually(|| {
            owned_snapshot(&service).filter(|snapshot| {
                snapshot.generation > generation
                    && snapshot.acknowledged_target == Some(Target::Power(100))
            })
        })
        .await
        .generation;
        assert_eq!(runtime.disconnect_sensor(id).await.unwrap(), None);
    }
}

#[tokio::test]
async fn reconnecting_after_link_loss_during_a_free_ride_waits_for_control_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let id = "simulated-ftms";
    runtime.connect(id, None).await.unwrap();
    let mut generation = eventually(|| owned_snapshot(&service)).await.generation;
    crate::test_support::start(&service, "ride").await.unwrap();

    for recording_state in ["recording", "paused"] {
        if recording_state == "paused" {
            runtime.recording_action(Action::Pause).await.unwrap();
        }
        let transport_generation = runtime.lock().unwrap().sensors.generation(id).unwrap();
        runtime
            .events
            .send(TransportEvent::Disconnected {
                device_id: id.into(),
                generation: transport_generation,
                error: Some(crate::ble::BleError::Transport),
            })
            .await
            .unwrap();
        eventually(|| {
            (service.control_snapshot()?.state
                == training_core::ftms::procedure::State::Disconnected)
                .then_some(())
        })
        .await;

        runtime.connect(id, Some(100)).await.unwrap();
        let returned = eventually(|| {
            service
                .control_state()
                .filter(|s| s.snapshot.generation > generation && s.confirmation_required)
        })
        .await;
        generation = returned.snapshot.generation;
        assert!(returned.snapshot.requested_target.is_none());
        assert!(returned.snapshot.acknowledged_target.is_none());
        service
            .trainer_command(generation, Command::Acquire)
            .await
            .unwrap();
        eventually(|| owned_snapshot(&service)).await;
        assert_eq!(service.status().state, recording_state);
    }
}

#[test]
fn closing_while_recording_is_idle_still_revokes_manual_control() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.lock().unwrap().recording.clone().unwrap();
        assert_eq!(service.status().state, "idle");
        let fence = service.control_fence();
        let permit = fence.arm(fence.revision().unwrap()).unwrap();
        runtime.finish_for_exit().await.unwrap();
        assert_eq!(service.status().state, "idle");
        assert_eq!(
            fence.submit(permit, Command::Power(183), async {}).await,
            Err(DispatchError::NotSubmitted)
        );
    });
}

#[test]
fn quitting_after_a_rejected_reset_warns_and_keeps_the_trainer_connected_for_retry() {
    use crate::control_io::{ControlEvent, simulator};
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.connect("simulated-ftms", None).await.unwrap();
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.service().unwrap().unwrap();
        let generation = runtime.lock().unwrap().core.snapshot().generation;
        let (writer, mut responses, _) = simulator::connection(
            generation,
            service.control_fence(),
            runtime.origin,
            simulator::Scenario::RejectReset,
        );
        service.note_control(ControlEvent::Ready {
            device_id: "simulated-ftms".into(),
            generation,
            requested_at_ms: runtime.origin.elapsed_ms(),
            capabilities: simulator::CAPABILITIES,
            writer,
        });
        service.note_control(responses.recv().await.unwrap());
        eventually(|| {
            (service.control_snapshot()?.state == training_core::ftms::procedure::State::Owned)
                .then_some(())
        })
        .await;
        let responder = tokio::spawn({
            let service = service.clone();
            async move {
                let mut retry = false;
                while let Some(mut event) = responses.recv().await {
                    if let ControlEvent::Indication { bytes, .. } = &mut event
                        && bytes == &[0x80, 1, 4]
                    {
                        if retry {
                            bytes[2] = 1;
                        }
                        retry = true;
                    }
                    service.note_control(event);
                }
            }
        });

        let warning = runtime.finish_for_exit().await.unwrap_err().warning();
        assert_eq!(warning.0, "Trainer reset not confirmed");
        assert_eq!(
            runtime.lock().unwrap().core.snapshot().connection,
            ConnectionState::Connected
        );
        runtime.finish_for_exit().await.unwrap();
        assert_eq!(
            service.control_state().unwrap().outcome,
            Some(training_core::ftms::procedure::Outcome::Acknowledged(
                Command::Reset
            ))
        );
        responder.abort();
    });
}

#[test]
fn staying_after_a_failed_shutdown_disconnect_keeps_the_trainer_connected() {
    tauri::async_runtime::block_on(async {
        let runtime = SessionRuntime::new(true);
        let id = "simulated-ftms";
        let strap = "simulated-hr";
        runtime.connect(id, None).await.unwrap();
        runtime.connect_sensor(strap).await.unwrap();
        // The connect calls enqueue events that the runtime ingests separately.
        eventually(|| {
            let state = runtime.lock().unwrap();
            (state.core.snapshot().connection == ConnectionState::Connected
                && state
                    .sensors
                    .statuses()
                    .iter()
                    .any(|sensor| sensor.device_id == strap && sensor.connected))
            .then_some(())
        })
        .await;
        {
            let mut transport = runtime.transport.lock().await;
            let Some(Transport::Simulated(simulator)) = transport.as_mut() else {
                panic!("expected simulator");
            };
            simulator.reject_disconnect = Some(id);
        }

        runtime.finish_for_exit().await.unwrap();
        runtime.disconnect_after_reset().await.unwrap_err();
        // The shutdown dialog's Stay branch cancels exit and leaves the runtime running.
        runtime.cancel_exit();

        let transport = runtime.transport.lock().await;
        let Some(Transport::Simulated(simulator)) = transport.as_ref() else {
            panic!("expected simulator");
        };
        assert!(simulator.tasks.contains_key(id));
        assert!(!simulator.tasks.contains_key(strap));
        let state = runtime.lock().unwrap();
        assert_eq!(state.core.snapshot().connection, ConnectionState::Connected);
        assert_eq!(
            state.info.as_ref().map(|info| info.device.id.as_str()),
            Some(id)
        );
        assert!(
            state
                .sensors
                .statuses()
                .iter()
                .any(|sensor| sensor.device_id == id && sensor.connected)
        );
        assert!(
            state
                .sensors
                .statuses()
                .iter()
                .any(|sensor| sensor.device_id == strap && !sensor.connected)
        );
    });
}

#[test]
fn preparing_to_restart_finishes_then_resets_and_disconnects_the_trainer() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime.connect("simulated-ftms", None).await.unwrap();
        let service = runtime.service().unwrap().unwrap();
        let generation =
            eventually(|| owned_snapshot(&service).map(|snapshot| snapshot.generation)).await;
        service
            .trainer_command(generation, Command::Power(200))
            .await
            .unwrap();
        eventually(|| {
            (service.control_snapshot()?.acknowledged_target == Some(Target::Power(200)))
                .then_some(())
        })
        .await;
        let app = tauri::test::mock_builder()
            .manage(runtime.clone())
            .manage(std::sync::atomic::AtomicU8::new(0))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();

        assert_eq!(crate::prepare_shutdown(app.handle(), true).await, Ok(true));
        assert_eq!(service.unconfirmed_stop_generation(), None);
        assert!(runtime.lock().unwrap().primary_device.is_none());
    });
}

#[test]
fn trainer_disconnect_revokes_before_waiting_for_a_busy_transport_but_hr_disconnect_does_not() {
    tauri::async_runtime::block_on(async {
        for id in ["simulated-hr", "simulated-ftms"] {
            let dir = tempfile::tempdir().unwrap();
            let runtime = SessionRuntime::new(true);
            runtime.initialize_recording(dir.path().into()).await;
            runtime.lock().unwrap().primary_device = Some("simulated-ftms".into());
            let service = runtime.lock().unwrap().recording.clone().unwrap();
            let fence = service.control_fence();
            let permit = fence.arm(fence.revision().unwrap()).unwrap();
            // Hold the actual lock that a slow scan/connect owns.
            let busy_transport = runtime.transport.lock().await;
            let mut disconnect = std::pin::pin!(runtime.disconnect_sensor(id));
            assert!(futures::poll!(disconnect.as_mut()).is_pending());
            let submitted = fence.submit(permit, Command::Power(183), async {}).await;
            assert_eq!(
                submitted,
                if id == "simulated-ftms" {
                    Err(DispatchError::NotSubmitted)
                } else {
                    Ok(())
                }
            );
            drop(busy_transport);
            disconnect.await.unwrap();
        }
    });
}

#[test]
fn closing_or_replacing_a_link_waits_for_trainer_reset_during_erg() {
    use training_core::ftms::procedure::State;
    tauri::async_runtime::block_on(async {
        for reconnect in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let runtime = SessionRuntime::new(true);
            runtime.initialize_recording(dir.path().into()).await;
            runtime.connect("simulated-ftms", None).await.unwrap();
            let service = runtime.service().unwrap().unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                let generation =
                    eventually(|| owned_snapshot(&service).map(|snapshot| snapshot.generation))
                        .await;
                runtime
                    .recording_action(Action::Start {
                        activity_id: "ride".into(),
                        start_utc_ms: utc_ms().unwrap(),
                    })
                    .await
                    .unwrap();
                service
                    .trainer_command(generation, Command::Power(200))
                    .await
                    .unwrap();
                eventually(|| {
                    (service.control_snapshot().unwrap().acknowledged_target
                        == Some(Target::Power(200)))
                    .then_some(())
                })
                .await;
                if reconnect {
                    runtime.connect("simulated-ftms", None).await.unwrap();
                } else {
                    runtime.disconnect().await.unwrap();
                }
                eventually(|| {
                    let snapshot = service.control_snapshot().unwrap();
                    (snapshot.state == State::Disconnected || snapshot.generation > generation)
                        .then_some(())
                })
                .await;
                runtime.finish_recording().await.unwrap();
                service.await_control_history().await.unwrap();
                let history = service
                    .store
                    .as_ref()
                    .unwrap()
                    .control_history("ride".into(), Default::default())
                    .await
                    .unwrap();
                let reset = history
                    .procedures
                    .iter()
                    .find(|procedure| {
                        procedure.command == "Reset"
                            && procedure.generation == generation.to_string()
                    })
                    .unwrap();
                assert_eq!(reset.conclusion, "Trainer acknowledged");
            })
            .await
            .unwrap();
        }
    });
}

#[tokio::test]
async fn trainer_disconnect_requires_pausing_the_ride_but_heart_rate_disconnect_does_not() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let trainer = "simulated-ftms";
    runtime.connect(trainer, None).await.unwrap();
    runtime.connect_sensor("simulated-hr").await.unwrap();
    let generation = eventually(|| owned_snapshot(&service)).await.generation;
    service
        .trainer_command(generation, Command::Power(200))
        .await
        .unwrap();
    eventually(|| {
        owned_snapshot(&service)
            .filter(|snapshot| snapshot.acknowledged_target == Some(Target::Power(200)))
    })
    .await;
    crate::test_support::start(&service, "ride").await.unwrap();

    let error = runtime.disconnect_sensor(trainer).await.unwrap_err();
    assert_eq!(error.message, "Pause the ride to disconnect the trainer.");
    assert_eq!(service.status().state, "recording");
    assert_eq!(
        runtime.lock().unwrap().core.snapshot().connection,
        ConnectionState::Connected
    );
    assert_eq!(
        owned_snapshot(&service).unwrap().acknowledged_target,
        Some(Target::Power(200))
    );
    assert_eq!(
        runtime.disconnect_sensor("simulated-hr").await.unwrap(),
        None
    );

    assert_eq!(
        runtime.recording_action(Action::Pause).await.unwrap().state,
        "paused"
    );
    assert_eq!(runtime.disconnect_sensor(trainer).await.unwrap(), None);
    assert_eq!(service.status().state, "paused");
    assert_eq!(
        runtime.lock().unwrap().core.snapshot().connection,
        ConnectionState::Disconnected
    );
}

#[test]
fn full_disconnect_closes_sensors_after_generation_changes_during_reset() {
    use training_core::ftms::procedure::State;
    use training_desktop::control_io::{ControlEvent, simulator};
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.connect("simulated-ftms", None).await.unwrap();
        runtime.connect_sensor("simulated-hr").await.unwrap();
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.service().unwrap().unwrap();
        let generation = runtime.lock().unwrap().core.snapshot().generation;
        let (writer, mut responses, _) = simulator::connection(
            generation,
            service.control_fence(),
            runtime.origin,
            simulator::Scenario::Acknowledge,
        );
        service.note_control(ControlEvent::Ready {
            device_id: "simulated-ftms".into(),
            generation,
            requested_at_ms: runtime.origin.elapsed_ms(),
            capabilities: simulator::CAPABILITIES,
            writer,
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            assert!(matches!(
                responses.recv().await,
                Some(ControlEvent::Indication { ref bytes, .. }) if bytes == &[0x80, 0, 1]
            ));
            service.note_control(ControlEvent::Indication {
                generation,
                received_at_ms: runtime.origin.elapsed_ms(),
                bytes: vec![0x80, 0, 1],
            });
            eventually(|| (service.control_snapshot()?.state == State::Owned).then_some(())).await;

            let mut disconnect = std::pin::pin!(runtime.disconnect());
            assert!(futures::poll!(disconnect.as_mut()).is_pending());
            let reset = responses.recv().await.unwrap();
            assert!(
                matches!(&reset, ControlEvent::Indication { bytes, .. } if bytes == &[0x80, 1, 1])
            );
            runtime
                .lock()
                .unwrap()
                .core
                .begin_connection(runtime.origin.elapsed_ms())
                .unwrap();
            service.note_control(reset);
            disconnect.await.unwrap();

            let state = runtime.lock().unwrap();
            assert_eq!(
                state.core.snapshot().connection,
                training_core::session::ConnectionState::Disconnected
            );
            let sensors = state.sensors.statuses();
            assert_eq!(sensors.len(), 2);
            assert!(
                sensors
                    .iter()
                    .all(|sensor| !sensor.connected && !sensor.connecting)
            );
        })
        .await
        .unwrap();
    });
}

#[test]
fn simulator_connect_control_close_and_reconnect_share_the_real_runtime() {
    use training_core::ftms::procedure::State;
    use training_core::ftms::targets::SimulationParameters;
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime.connect("simulated-ftms", None).await.unwrap();
        let service = runtime.lock().unwrap().recording.clone().unwrap();
        tokio::time::timeout(Duration::from_secs(12), async {
            let generation = eventually(|| owned_snapshot(&service)).await.generation;
            assert_eq!(service.control_snapshot().unwrap().requested_target, None);
            let measured = || runtime.lock().unwrap().core.snapshot().power.map(|p| p.watts);
            let baseline = eventually(measured).await;
            assert!((150..=190).contains(&baseline));
            service
                .trainer_command(generation, Command::Power(200))
                .await
                .unwrap();
            eventually(|| {
                (service.control_snapshot().unwrap().acknowledged_target
                    == Some(Target::Power(200)))
                .then_some(())
            })
            .await;
            let erg = eventually(|| measured().filter(|watts| (195..=205).contains(watts))).await;
            service
                .trainer_command(generation, Command::Stop)
                .await
                .unwrap();
            eventually(|| (!service.control_snapshot().unwrap().stop_required).then_some(())).await;
            let free_ride = eventually(|| measured().filter(|&watts| watts <= 190)).await;
            service
                .trainer_command(generation, Command::Simulation(SimulationParameters::for_grade(300)))
                .await
                .unwrap();
            let uphill = eventually(|| measured().filter(|&watts| watts >= 300)).await;
            eprintln!("Simulated FTMS runtime: free ride {baseline} W, ERG 200 W measured {erg} W, after Stop {free_ride} W, 3% grade {uphill} W");
            service
                .trainer_command(generation, Command::Stop)
                .await
                .unwrap();
            eventually(|| (!service.control_snapshot().unwrap().stop_required).then_some(())).await;
            service.note_control(training_desktop::control_io::ControlEvent::Status {
                generation,
                received_at_ms: runtime.origin.elapsed_ms(),
                bytes: vec![0x01],
            });
            let status = eventually(|| {
                let status = service.control_state().unwrap();
                (status.snapshot.state == State::Owned
                    && status.outcome
                        == Some(training_core::ftms::procedure::Outcome::Acknowledged(
                            Command::Acquire,
                        )))
                .then_some(status)
            })
            .await;
            assert_eq!(status.snapshot.requested_target, None);
            assert_eq!(status.snapshot.acknowledged_target, None);
            assert_eq!(status.snapshot.generation, generation);
            let old_generation = service.control_snapshot().unwrap().generation;
            // The simulator is still stopped after the injected Reset and reacquisition.
            // Exit cleanup must surface its rejected second Stop.
            assert!(matches!(runtime.finish_for_exit().await, Err(ExitError::Control)));
            assert_eq!(service.unconfirmed_stop_generation(), Some(old_generation));
            runtime.cancel_exit();
            runtime.disconnect().await.unwrap();
            runtime.connect("simulated-ftms", None).await.unwrap();
            let status = eventually(|| {
                owned_snapshot(&service).filter(|status| status.generation > old_generation)
            })
            .await;
            assert_eq!(status.requested_target, None);
            assert_eq!(status.acknowledged_target, None);
            runtime.disconnect().await.unwrap();
        })
        .await
        .expect("simulated runtime did not converge");
    });
}

#[tokio::test]
async fn reconnect_after_resistance_or_grade_records_initial_control_without_replaying_targets() {
    use training_core::ftms::targets::SimulationParameters;
    for command in [
        Command::Resistance(100),
        Command::Simulation(SimulationParameters::for_grade(300)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime.connect("simulated-ftms", None).await.unwrap();
        let service = runtime.service().unwrap().unwrap();
        let generation = eventually(|| owned_snapshot(&service)).await.generation;
        runtime
            .recording_action(Action::Start {
                activity_id: "ride".into(),
                start_utc_ms: utc_ms().unwrap(),
            })
            .await
            .unwrap();
        service.trainer_command(generation, command).await.unwrap();
        eventually(|| {
            (service.control_snapshot()?.acknowledged_target == command.target()).then_some(())
        })
        .await;
        runtime.disconnect().await.unwrap();
        runtime.connect("simulated-ftms", None).await.unwrap();
        let next =
            eventually(|| owned_snapshot(&service).filter(|s| s.generation > generation)).await;
        // Let the runtime poll the newly owned generation and flush procedure evidence.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let snapshot = service.control_snapshot().unwrap();
        assert!(
            snapshot.pending.is_none()
                && snapshot.queued.is_none()
                && snapshot.requested_target.is_none()
        );
        service.await_control_history().await.unwrap();
        let history = service
            .store
            .as_ref()
            .unwrap()
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap();
        let writes: Vec<_> = history
            .iter()
            .filter(|p| p.generation == next.generation.to_string())
            .map(|p| p.command)
            .collect();
        use crate::trainer_command::TrainerCommand::{Acquire, Reset};
        assert_eq!(writes, [Acquire, Reset, Acquire]);
    }
}

#[tokio::test]
async fn disconnect_after_a_missing_reset_response_warns_once_and_closes_the_link() {
    use training_core::ftms::procedure::State;
    use training_desktop::control_io::{ControlEvent, simulator};
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.connect("simulated-ftms", None).await.unwrap();
    runtime.initialize_recording(dir.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let generation = runtime.lock().unwrap().core.snapshot().generation;
    let (writer, mut responses, _) = simulator::connection(
        generation,
        service.control_fence(),
        runtime.origin,
        simulator::Scenario::Acknowledge,
    );
    service.note_control(ControlEvent::Ready {
        device_id: "simulated-ftms".into(),
        generation,
        requested_at_ms: runtime.origin.elapsed_ms(),
        capabilities: simulator::CAPABILITIES,
        writer,
    });
    service.note_control(responses.recv().await.unwrap());
    eventually(|| (service.control_snapshot()?.state == State::Owned).then_some(())).await;
    service
        .trainer_command(generation, Command::Power(300))
        .await
        .unwrap();
    service.note_control(responses.recv().await.unwrap());
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(Target::Power(300))).then_some(())
    })
    .await;
    let mut disconnect = std::pin::pin!(runtime.disconnect_sensor("simulated-ftms"));
    assert!(futures::poll!(disconnect.as_mut()).is_pending());
    assert!(
        matches!(responses.recv().await, Some(ControlEvent::Indication { bytes, .. }) if bytes == [0x80,1,1])
    );
    assert_eq!(
        runtime.lock().unwrap().core.snapshot().connection,
        ConnectionState::Connected
    );
    // Drop the Reset indication. The procedure deadline must still permit disconnection.
    let warning = tokio::time::timeout(Duration::from_secs(22), disconnect)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        warning.as_deref(),
        Some(crate::recording_service::STOP_UNCONFIRMED)
    );
    assert_eq!(
        runtime.lock().unwrap().core.snapshot().connection,
        training_core::session::ConnectionState::Disconnected
    );
    assert_eq!(
        runtime.disconnect_sensor("simulated-ftms").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn disconnect_while_unowned_attempts_acquire_before_reset_and_closes_after_rejection() {
    use training_core::ftms::procedure::Outcome;
    use training_desktop::control_io::{ControlEvent, simulator};

    for result in [1, 5] {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        let id = "simulated-ftms";
        runtime.connect(id, None).await.unwrap();
        runtime.initialize_recording(dir.path().into()).await;
        let service = runtime.service().unwrap().unwrap();
        let generation = runtime.lock().unwrap().core.snapshot().generation;
        let (writer, mut responses, _) = simulator::connection(
            generation,
            service.control_fence(),
            runtime.origin,
            simulator::Scenario::Acknowledge,
        );
        service.note_control(ControlEvent::Ready {
            device_id: id.into(),
            generation,
            requested_at_ms: runtime.origin.elapsed_ms(),
            capabilities: simulator::CAPABILITIES,
            writer,
        });
        assert!(
            matches!(responses.recv().await, Some(ControlEvent::Indication { bytes, .. }) if bytes == [0x80, 0, 1])
        );
        service.note_control(ControlEvent::Indication {
            generation,
            received_at_ms: runtime.origin.elapsed_ms(),
            bytes: vec![0x80, 0, 5],
        });
        eventually(|| {
            matches!(
                service.control_state()?.outcome,
                Some(Outcome::Rejected {
                    command: Command::Acquire,
                    ..
                })
            )
            .then_some(())
        })
        .await;

        let mut disconnect = std::pin::pin!(runtime.disconnect_sensor(id));
        assert!(futures::poll!(disconnect.as_mut()).is_pending());
        assert!(
            matches!(responses.recv().await, Some(ControlEvent::Indication { bytes, .. }) if bytes == [0x80, 0, 1])
        );
        assert!(responses.try_recv().is_err());
        service.note_control(ControlEvent::Indication {
            generation,
            received_at_ms: runtime.origin.elapsed_ms(),
            bytes: vec![0x80, 0, result],
        });
        if result == 1 {
            let reset = responses.recv().await.unwrap();
            assert!(
                matches!(&reset, ControlEvent::Indication { bytes, .. } if bytes == &[0x80, 1, 1])
            );
            assert!(futures::poll!(disconnect.as_mut()).is_pending());
            assert_eq!(
                runtime.lock().unwrap().core.snapshot().connection,
                ConnectionState::Connected
            );
            service.note_control(reset);
        }
        assert_eq!(disconnect.await.unwrap().is_none(), result == 1);
        assert_eq!(
            runtime.lock().unwrap().core.snapshot().connection,
            ConnectionState::Disconnected
        );
        assert!(responses.try_recv().is_err());
    }
}

#[tokio::test]
async fn finishing_a_ride_leaves_confirmed_control_and_trainer_telemetry_connected() {
    use training_core::{ftms::procedure::State, session::ConnectionState};
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    if let Transport::Simulated(simulator) = &mut *runtime.transport().await.unwrap() {
        simulator.control_scenario =
            training_desktop::control_io::simulator::Scenario::DropStopResponse;
    }
    runtime.connect("simulated-ftms", Some(100)).await.unwrap();
    let generation = eventually(|| {
        service.control_snapshot().and_then(|snapshot| {
            (snapshot.acknowledged_target == Some(Target::Power(100)))
                .then_some(snapshot.generation)
        })
    })
    .await;

    crate::test_support::start(&service, "ride").await.unwrap();
    assert_eq!(runtime.finish_recording().await.unwrap().state, "completed");
    let control = service.control_snapshot().unwrap();
    assert_eq!(control.state, State::Owned);
    assert_eq!(control.acknowledged_target, Some(Target::Power(100)));
    assert!(control.pending.is_none() && control.queued.is_none());
    assert_eq!(service.unconfirmed_stop_generation(), None);
    let packets = runtime.lock().unwrap().core.snapshot().received_packets;
    eventually(|| {
        let state = runtime.lock().unwrap();
        let telemetry = state.core.snapshot();
        assert_eq!(telemetry.connection, ConnectionState::Connected);
        assert_eq!(telemetry.generation, generation);
        (telemetry.received_packets > packets).then_some(())
    })
    .await;
}

#[tokio::test]
async fn disconnect_waiting_behind_reconnect_preserves_the_new_link() {
    let runtime = SessionRuntime::new(true);
    let id = "simulated-ftms";
    runtime.connect(id, None).await.unwrap();
    let busy = runtime.transport.lock().await;
    let mut reconnect = std::pin::pin!(runtime.connect(id, None));
    let mut disconnect = std::pin::pin!(runtime.disconnect_sensor(id));
    assert!(futures::poll!(reconnect.as_mut()).is_pending());
    assert!(futures::poll!(disconnect.as_mut()).is_pending());
    drop(busy);
    reconnect.await.unwrap();
    assert!(matches!(
        disconnect.await.unwrap_err().code,
        ErrorCode::Cancelled
    ));
    assert!(runtime.lock().unwrap().sensors.matches(id, 2));
    eventually(|| runtime.lock().unwrap().core.snapshot().power).await;
}

#[tokio::test]
async fn disconnect_warns_when_a_malformed_power_response_prevents_reset() {
    use training_core::ftms::procedure::{Fault, State};
    use training_desktop::control_io::{ControlEvent, simulator};
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    let id = "simulated-ftms";
    runtime.connect(id, None).await.unwrap();
    runtime.initialize_recording(dir.path().into()).await;
    let service = runtime.service().unwrap().unwrap();
    let generation = runtime.lock().unwrap().core.snapshot().generation;
    let (writer, mut responses, _) = simulator::connection(
        generation,
        service.control_fence(),
        runtime.origin,
        simulator::Scenario::MalformedPowerResponse,
    );
    service.note_control(ControlEvent::Ready {
        device_id: id.into(),
        generation,
        requested_at_ms: runtime.origin.elapsed_ms(),
        capabilities: simulator::CAPABILITIES,
        writer,
    });
    service.note_control(responses.recv().await.unwrap());
    eventually(|| (service.control_snapshot()?.state == State::Owned).then_some(())).await;
    service
        .trainer_command(generation, Command::Power(300))
        .await
        .unwrap();
    service.note_control(responses.recv().await.unwrap());
    eventually(|| {
        (service.control_snapshot()?.state == State::Uncertain(Fault::InvalidResponse))
            .then_some(())
    })
    .await;
    assert!(service.control_snapshot().unwrap().stop_required);
    assert_eq!(service.unconfirmed_stop_generation(), None);
    assert_eq!(
        runtime.disconnect_sensor(id).await.unwrap().as_deref(),
        Some(crate::recording_service::STOP_UNCONFIRMED)
    );
    assert_eq!(runtime.disconnect_sensor(id).await.unwrap(), None);
}

#[tokio::test]
async fn simulator_reports_repeated_start_and_stop_as_failed_operations() {
    use training_core::ftms::{control::ProcedureResult, procedure::Outcome};
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    runtime.connect("simulated-ftms", None).await.unwrap();
    let service = runtime.service().unwrap().unwrap();
    let generation = eventually(|| owned_snapshot(&service)).await.generation;
    for command in [Command::Power(300), Command::Start, Command::Stop] {
        service
            .trainer_command_at(generation, command, None, Some(Target::Power(300)))
            .await
            .unwrap();
        eventually(|| {
            (service.control_state()?.outcome == Some(Outcome::Acknowledged(command))).then_some(())
        })
        .await;
        if command == Command::Power(300) {
            continue;
        }
        service
            .trainer_command_at(generation, command, None, Some(Target::Power(300)))
            .await
            .unwrap();
        let status = eventually(|| {
            let status = service.control_state()?;
            (status.snapshot.pending.is_none() && status.snapshot.queued.is_none())
                .then_some(status)
        })
        .await;
        assert_eq!(
            status.outcome,
            Some(Outcome::Rejected {
                command,
                result: ProcedureResult::Failed
            })
        );
        assert!(manual_control::TrainerControl::project(status).control_failed);
    }
}
