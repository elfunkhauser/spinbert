use super::*;
use crate::{ElapsedClock, recording_service::RecordingService};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc};
use training_core::ftms::targets::Target;
use training_core::ftms::{control::ProcedureResult, procedure::Fault};

pub(in crate::recording_service) struct Rig {
    pub(in crate::recording_service) service: Arc<RecordingService>,
    pub(in crate::recording_service) writer: ControlWriter,
    pub(in crate::recording_service) calls: mpsc::Receiver<Vec<u8>>,
    pub(in crate::recording_service) release: Arc<Notify>,
    pub(in crate::recording_service) _directory: tempfile::TempDir,
}
impl Rig {
    pub(in crate::recording_service) async fn new(block_opcode: Option<u8>) -> Self {
        Self::with_capabilities(block_opcode, crate::test_support::erg_capabilities()).await
    }

    pub(in crate::recording_service) async fn with_capabilities(
        block_opcode: Option<u8>,
        capabilities: training_core::ftms::procedure::Capabilities,
    ) -> Self {
        Self::with_control(block_opcode, capabilities, None).await
    }

    async fn with_control(
        block_opcode: Option<u8>,
        capabilities: training_core::ftms::procedure::Capabilities,
        connect: Option<ConnectControl>,
    ) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let origin = ElapsedClock::now();
        let service = RecordingService::open(directory.path().join("control.sqlite"), origin)
            .await
            .unwrap();
        let (sent, calls) = mpsc::channel(16);
        let release = Arc::new(Notify::new());
        let notified = release.clone();
        let first = Arc::new(AtomicBool::new(true));
        let writer = ControlWriter::spawn(
            1,
            service.control_fence(),
            move || origin.elapsed_ms(),
            move |bytes| {
                let sent = sent.clone();
                let notified = notified.clone();
                let first = first.clone();
                async move {
                    let block = block_opcode == bytes.first().copied()
                        && first.swap(false, Ordering::SeqCst);
                    sent.try_send(bytes).unwrap();
                    if block {
                        notified.notified().await;
                    }
                    Ok(())
                }
            },
        );
        let event = ControlEvent::Ready {
            device_id: "synthetic-trainer".into(),
            generation: 1,
            requested_at_ms: 0,
            capabilities,
            writer: writer.clone(),
        };
        if let Some(connect) = connect {
            service.note_control_connection(event, connect);
        } else {
            service.note_control(event);
        }
        let rig = Self {
            service,
            writer,
            calls,
            release,
            _directory: directory,
        };
        rig.wait(|status| status.snapshot.state == State::Unowned)
            .await;
        rig
    }
    pub(in crate::recording_service) async fn wait(
        &self,
        predicate: impl Fn(ControlStatus) -> bool,
    ) -> ControlStatus {
        crate::test_support::eventually(|| {
            let status = self.service.control_state().unwrap();
            predicate(status).then_some(status)
        })
        .await
    }
    pub(super) async fn wait_for_power(&self, watts: i16) -> ControlStatus {
        self.wait(|status| status.snapshot.acknowledged_target == Some(Target::Power(watts)))
            .await
    }
    pub(in crate::recording_service) fn ack(&self, opcode: u8, result: u8) {
        self.service.note_control(ControlEvent::Indication {
            generation: 1,
            received_at_ms: self.service.origin.elapsed_ms(),
            bytes: vec![0x80, opcode, result],
        });
    }
    pub(in crate::recording_service) async fn acquire(&mut self) {
        let accepted = self
            .service
            .trainer_command(1, Command::Acquire)
            .await
            .unwrap();
        assert_eq!(accepted.snapshot.state, State::Unowned);
        assert_eq!(self.next().await, vec![0]);
        self.ack(0, 1);
        if !accepted.ready {
            assert_eq!(self.next().await, [1]);
            assert!(!self.service.control_state().unwrap().ready);
            self.ack(1, 1);
            assert_eq!(self.next().await, [0]);
            assert!(!self.service.control_state().unwrap().ready);
            self.ack(0, 1);
        }
        self.wait(|status| status.snapshot.state == State::Owned && status.ready)
            .await;
    }
    pub(in crate::recording_service) async fn next(&mut self) -> Vec<u8> {
        tokio::time::timeout(Duration::from_secs(2), self.calls.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

#[tokio::test]
async fn starting_power_is_written_once_after_the_initial_control_sequence() {
    for (starting_power, supports_erg, expected) in [
        (Some(100), true, Some(100)),
        (None, true, None),
        (Some(100), false, None),
        (Some(1), true, Some(50)),
        (Some(2000), true, Some(600)),
    ] {
        let mut capabilities = crate::control_io::simulator::CAPABILITIES;
        if !supports_erg {
            capabilities.features.target_bits = 0;
            capabilities.power_range = None;
        }
        let mut rig = Rig::with_control(
            None,
            capabilities,
            Some(ConnectControl::Automatic(starting_power)),
        )
        .await;
        assert!(!rig.service.control_state().unwrap().ready);
        rig.acquire().await;
        if let Some(watts) = expected {
            let [low, high] = i16::to_le_bytes(watts);
            assert_eq!(rig.next().await, [5, low, high]);
            let requested = rig.service.control_snapshot().unwrap();
            assert_eq!(requested.requested_target, Some(Target::Power(watts)));
            assert_eq!(requested.acknowledged_target, None);
            rig.ack(5, 1);
            rig.wait_for_power(watts).await;
        } else {
            let status = rig
                .wait(|status| status.snapshot.state == State::Owned)
                .await;
            assert_eq!(status.snapshot.requested_target, None);
        }
        let quiet_ms = if expected.is_none() {
            STARTING_POWER_SETTLE_MS + 150
        } else {
            100
        };
        assert!(
            tokio::time::timeout(Duration::from_millis(quiet_ms), rig.calls.recv())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn starting_power_waits_for_the_d100_acquisition_reset_burst() {
    let mut rig = Rig::with_control(
        Some(0),
        crate::test_support::erg_capabilities(),
        Some(ConnectControl::Automatic(Some(100))),
    )
    .await;
    rig.service
        .trainer_command(1, Command::Acquire)
        .await
        .unwrap();
    assert_eq!(rig.next().await, [0]);
    rig.release.notify_one();
    let written = rig.wait(|status| status.write_observation.is_some()).await;
    assert_eq!(written.snapshot.state, State::Unowned);
    assert!(rig.calls.try_recv().is_err());
    rig.ack(0, 1);
    assert_eq!(rig.next().await, [1]);
    rig.ack(1, 1);
    assert_eq!(rig.next().await, [0]);
    rig.ack(0, 1);
    rig.wait(|status| status.ready).await;

    // The D100 sends three single-byte Reset statuses after confirming Acquire.
    for delay_ms in [61, 181, 260] {
        assert!(
            tokio::time::timeout(Duration::from_millis(delay_ms), rig.calls.recv())
                .await
                .is_err(),
            "Starting power was written before the startup Reset burst finished"
        );
        assert!(
            !rig.service
                .observe_control_status(&rig.writer, &[0x01], true)
        );
    }

    assert_eq!(rig.next().await, [0x05, 0x64, 0x00]);
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        None
    );
    rig.ack(0x05, 0x01);
    rig.wait_for_power(100).await;
}

#[tokio::test]
async fn starting_recording_preserves_confirmed_starting_power_without_a_control_write() {
    let mut rig = Rig::with_control(
        None,
        crate::test_support::erg_capabilities(),
        Some(ConnectControl::Automatic(Some(100))),
    )
    .await;
    rig.acquire().await;
    assert_eq!(rig.next().await, [0x05, 100, 0]);
    rig.ack(0x05, 0x01);
    rig.wait_for_power(100).await;

    let ride = crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    assert_eq!(ride.state, "recording");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), rig.calls.recv())
            .await
            .is_err()
    );
    let control = rig.service.control_snapshot().unwrap();
    assert_eq!(control.state, State::Owned);
    assert_eq!(control.acknowledged_target, Some(Target::Power(100)));
}

#[tokio::test]
async fn machine_reset_status_without_a_control_point_ack_does_not_enable_control() {
    let mut rig = Rig::with_control(
        None,
        crate::test_support::erg_capabilities(),
        Some(ConnectControl::Automatic(Some(100))),
    )
    .await;
    rig.service
        .trainer_command(1, Command::Acquire)
        .await
        .unwrap();
    assert_eq!(rig.next().await, [0]);
    rig.ack(0, 1);
    assert_eq!(rig.next().await, [1]);
    assert!(rig.service.observe_control_status(&rig.writer, &[1], true));
    rig.service.note_control(ControlEvent::Status {
        generation: 1,
        received_at_ms: rig.service.origin.elapsed_ms(),
        bytes: vec![1],
    });
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(100))
            .await
            .unwrap_err(),
        ControlError::Unavailable
    );
    assert!(!rig.service.control_state().unwrap().ready);
    assert!(rig.calls.try_recv().is_err());
    rig.ack(1, 4);
    let failed = rig
        .wait(|s| {
            matches!(
                s.outcome,
                Some(Outcome::Rejected {
                    command: Command::Reset,
                    result: ProcedureResult::Failed,
                })
            )
        })
        .await;
    assert!(!failed.ready);
    assert_eq!(rig.service.reacquire_generation(), None);
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn a_rejected_acquire_is_not_retried() {
    let mut rig = Rig::new(None).await;
    assert_eq!(rig.service.reacquire_generation(), Some(1));
    rig.service
        .trainer_command(1, Command::Acquire)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![0]);
    rig.ack(0, 4);
    let status = rig
        .wait(|status| {
            status.outcome
                == Some(Outcome::Rejected {
                    command: Command::Acquire,
                    result: ProcedureResult::Failed,
                })
        })
        .await;
    assert_eq!(status.snapshot.state, State::Unowned);
    assert_eq!(rig.service.reacquire_generation(), None);
}

#[tokio::test]
async fn retrying_initial_control_sets_starting_power_only_without_an_active_ride() {
    for recording in [false, true] {
        let mut rig = Rig::with_control(
            None,
            crate::test_support::erg_capabilities(),
            Some(ConnectControl::Automatic(Some(100))),
        )
        .await;
        rig.service
            .trainer_command(1, Command::Acquire)
            .await
            .unwrap();
        assert_eq!(rig.next().await, [0]);
        rig.ack(0, 5);
        let rejected = rig
            .wait(|status| {
                status.outcome
                    == Some(Outcome::Rejected {
                        command: Command::Acquire,
                        result: ProcedureResult::ControlNotPermitted,
                    })
            })
            .await;
        assert!(!rejected.ready);
        assert!(rejected.can_acquire);
        assert_eq!(rig.service.reacquire_generation(), None);
        if recording {
            crate::test_support::start(&rig.service, "ride")
                .await
                .unwrap();
        }
        rig.acquire().await;
        if recording {
            assert!(
                tokio::time::timeout(
                    Duration::from_millis(STARTING_POWER_SETTLE_MS + 150),
                    rig.calls.recv(),
                )
                .await
                .is_err()
            );
            assert_eq!(
                rig.service.control_snapshot().unwrap().acknowledged_target,
                None
            );
        } else {
            assert_eq!(rig.next().await, [5, 100, 0]);
            rig.ack(5, 1);
            rig.wait_for_power(100).await;
        }
    }
}

#[tokio::test]
async fn explicit_commands_keep_requested_and_acknowledged_power_separate_without_a_recording() {
    let mut rig = Rig::new(None).await;
    assert!(rig.calls.try_recv().is_err());
    let unowned_stop = rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(unowned_stop.snapshot.state, State::Unowned);
    assert!(!rig.service.control_fence().cleanup_pending());
    rig.acquire().await;
    let requested = rig
        .service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(
        requested.snapshot.requested_target,
        Some(Target::Power(183))
    );
    assert_eq!(requested.snapshot.acknowledged_target, None);
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.ack(5, 1);
    rig.wait_for_power(183).await;
    rig.service
        .trainer_command(1, Command::Power(184))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 184, 0]);
    rig.ack(5, 3);
    let rejected = rig
        .wait(|status| {
            matches!(
                status.outcome,
                Some(Outcome::Rejected {
                    command: Command::Power(184),
                    result: ProcedureResult::InvalidParameter
                })
            )
        })
        .await;
    assert_eq!(
        rejected.snapshot.acknowledged_target,
        Some(Target::Power(183))
    );
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Busy
    );
    rig.ack(8, 1);
    rig.wait(|status| {
        status.snapshot.acknowledged_target.is_none() && status.snapshot.pending.is_none()
    })
    .await;
    assert!(!rig.service.control_fence().cleanup_pending());
    assert_eq!(rig.service.status().state, "idle");
    assert!(
        rig.service
            .store
            .as_ref()
            .unwrap()
            .rides(0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn latest_power_replaces_queued_targets_while_native_write_and_indication_are_pending() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(100))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 100, 0]);
    rig.service
        .trainer_command(1, Command::Power(200))
        .await
        .unwrap();
    let latest = rig
        .service
        .trainer_command(1, Command::Power(250))
        .await
        .unwrap();
    assert_eq!(latest.snapshot.queued, Some(Command::Power(250)));
    assert!(rig.calls.try_recv().is_err());
    crate::test_support::send_heart_rate(&rig.service, "hr", rig.service.origin.elapsed_ms(), 126);
    let live = rig
        .service
        .action(crate::recording_service::Action::Preference {
            metric: training_core::sources::Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(
        live.metrics
            .iter()
            .find(|metric| metric.metric == "heart_rate")
            .unwrap()
            .value,
        Some(126.0)
    );
    rig.ack(5, 1);
    rig.release.notify_one();
    assert_eq!(rig.next().await, vec![5, 250, 0]);
    rig.ack(5, 1);
    rig.wait_for_power(250).await;
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn sleep_revokes_pending_write_and_queued_target_without_replay_after_wake() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(135))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 135, 0]);
    let queued = rig
        .service
        .trainer_command(1, Command::Power(140))
        .await
        .unwrap();
    assert_eq!(queued.snapshot.queued, Some(Command::Power(140)));

    let fence = rig.service.control_fence();
    fence.system_sleep(true);
    let interrupted = rig
        .wait(|status| status.snapshot.state == State::Uncertain(Fault::AmbiguousWrite))
        .await;
    assert_eq!(interrupted.snapshot.pending, None);
    assert_eq!(interrupted.snapshot.queued, None);
    assert_eq!(interrupted.snapshot.acknowledged_target, None);
    assert!(interrupted.snapshot.stop_required);
    assert!(!interrupted.ready);
    assert!(!rig.writer.is_live());
    rig.release.notify_one();
    rig.ack(5, 1);
    fence.system_sleep(false);
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(140))
            .await
            .unwrap_err(),
        ControlError::Unavailable
    );
    assert!(rig.calls.try_recv().is_err());

    let (ready, _, new_calls) = super::tests::ready_with_fence(2, fence);
    rig.service.note_control(ready);
    let recovered = rig
        .wait(|status| status.snapshot.generation == 2 && status.ready)
        .await;
    assert_eq!(recovered.snapshot.state, State::Unowned);
    assert_eq!(recovered.snapshot.requested_target, None);
    assert_eq!(recovered.snapshot.acknowledged_target, None);
    assert_eq!(recovered.snapshot.pending, None);
    assert_eq!(recovered.snapshot.queued, None);
    assert_eq!(new_calls.load(Ordering::SeqCst), 0);
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn stop_revokes_pending_native_target_and_does_not_report_unconfirmed_stop_as_acknowledged() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(100))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 100, 0]);
    // Native retirement can win the race with the actor accepting cleanup.
    match rig.service.trainer_command(1, Command::Stop).await {
        Ok(accepted) => assert_eq!(accepted.snapshot.queued, Some(Command::Stop)),
        Err(error) => assert_eq!(error, ControlError::Unavailable),
    }
    let failed = rig
        .wait(|status| status.snapshot.state == State::Uncertain(Fault::AmbiguousWrite))
        .await;
    assert_eq!(
        failed.outcome,
        Some(Outcome::Invalidated(Fault::AmbiguousWrite))
    );
    assert_eq!(failed.snapshot.pending, None);
    assert_eq!(failed.snapshot.queued, None);
    assert!(!failed.ready);
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Unavailable
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn stop_admitted_after_queued_target_prevents_that_target_from_being_submitted() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let service = rig.service.clone();
    let mut target = std::pin::pin!(service.trainer_command(1, Command::Power(183)));
    assert!(futures::poll!(target.as_mut()).is_pending());
    let mut stop = std::pin::pin!(service.trainer_command(1, Command::Stop));
    assert!(futures::poll!(stop.as_mut()).is_pending());
    assert_eq!(target.await.unwrap_err(), ControlError::Unavailable);
    stop.await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|status| {
        status.snapshot.pending.is_none() && !rig.service.control_fence().cleanup_pending()
    })
    .await;
    rig.service
        .trainer_command(1, Command::Power(200))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 200, 0]);
    rig.ack(5, 1);
    rig.wait_for_power(200).await;
    assert_eq!(rig.service.control_snapshot().unwrap().state, State::Owned);
}

#[tokio::test]
async fn duplicate_stop_does_not_revoke_an_in_flight_cleanup_write() {
    let mut rig = Rig::new(Some(8)).await;
    rig.acquire().await;
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    let revision = rig.service.control_fence().revision();
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.service.control_fence().revision(), revision);
    assert!(rig.writer.is_live());
    assert!(rig.calls.try_recv().is_err());
    rig.release.notify_one();
    rig.ack(8, 1);
    rig.wait(|status| {
        status.snapshot.pending.is_none() && !rig.service.control_fence().cleanup_pending()
    })
    .await;
    assert_eq!(rig.service.control_snapshot().unwrap().state, State::Owned);
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn old_generation_intent_queued_behind_new_readiness_cannot_control_the_new_link() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let (ready, new_writer, calls) = super::tests::ready_with_fence(2, rig.service.control_fence());
    rig.service.note_control(ready);
    let mut target = std::pin::pin!(rig.service.trainer_command(1, Command::Power(183)));
    assert!(futures::poll!(target.as_mut()).is_pending());
    assert_eq!(target.await.unwrap_err(), ControlError::StaleGeneration);
    assert_eq!(rig.service.control_snapshot().unwrap().generation, 2);
    assert_eq!(
        rig.service.control_snapshot().unwrap().state,
        State::Unowned
    );
    assert!(!rig.writer.is_live());
    assert!(new_writer.is_live());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn explicit_disconnect_closes_admission_before_waiting_for_transport() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service.revoke_control(1);
    assert!(!rig.writer.is_live());
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(183))
            .await
            .unwrap_err(),
        ControlError::Unavailable
    );
    rig.wait(|status| status.snapshot.state == State::Disconnected)
        .await;
    assert!(rig.calls.try_recv().is_err());
}

#[test]
fn a_full_intent_mailbox_returns_without_reentering_its_held_owner_lock() {
    use crate::control_dispatch::DispatchError;
    use crate::recording_service::{Shared, SourceInput};
    let (tx, _incoming) = mpsc::channel(1);
    let service = Arc::new(RecordingService {
        store: Default::default(),
        tx,
        status: Arc::default(),
        input: Arc::new(Shared::default()),
        origin: ElapsedClock::now(),
    });
    service.note(SourceInput::Disconnected {
        device_id: "trainer".into(),
        generation: 1,
        at_ms: 0,
    });
    let fence = service.control_fence();
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    let submitted = service.clone();
    let (done, result) = std::sync::mpsc::channel();
    // A timer on the same async executor cannot detect a synchronous mutex deadlock.
    let worker = std::thread::spawn(move || {
        let result =
            tauri::async_runtime::block_on(submitted.trainer_command(0, Command::Power(183)));
        done.send(result).unwrap();
    });
    assert_eq!(
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap_err(),
        ControlError::Unavailable
    );
    worker.join().unwrap();
    assert!(service.input.overflow.load(Ordering::SeqCst));
    assert_eq!(
        tauri::async_runtime::block_on(fence.submit(permit, Command::Power(183), async { 1 })),
        Err(DispatchError::NotSubmitted)
    );
}

#[tokio::test]
async fn resistance_and_grade_share_stop_admission_and_require_fresh_control_after_timeout() {
    let mut rig = Rig::with_capabilities(None, crate::control_io::simulator::CAPABILITIES).await;
    rig.acquire().await;
    let grade = Command::Simulation(training_core::ftms::targets::SimulationParameters {
        wind_millimeters_per_second: 0,
        grade_hundredths_percent: -125,
        rolling_coefficient_ten_thousandths: 40,
        wind_coefficient_hundredths: 51,
    });
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Resistance(11))
            .await
            .unwrap_err(),
        ControlError::InvalidTarget
    );
    assert!(rig.calls.try_recv().is_err());
    rig.service
        .trainer_command(1, Command::Resistance(25))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![4, 25]);
    rig.service.trainer_command(1, grade).await.unwrap();
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    rig.ack(4, 1);
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(Command::Stop)))
        .await;
    rig.service.trainer_command(1, grade).await.unwrap();
    assert_eq!(rig.next().await, vec![0x11, 0, 0, 0x83, 0xff, 40, 51]);
    // Withhold the indication after a successful native write.
    tokio::time::timeout(Duration::from_secs(13), async {
        while rig.service.control_snapshot().unwrap().state != State::Uncertain(Fault::Timeout) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    rig.ack(0x11, 1);
    assert!(rig.service.trainer_command(1, grade).await.is_err());
    let (ready, _, calls) = super::tests::ready_with_fence(2, rig.service.control_fence());
    rig.service.note_control(ready);
    let recovered = rig.wait(|s| s.snapshot.generation == 2 && s.ready).await;
    assert_eq!(recovered.snapshot.state, State::Unowned);
    assert_eq!(recovered.snapshot.acknowledged_target, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn virtual_speed_uses_acknowledged_grade_and_weight_with_explicit_trainer_fallback() {
    use crate::recording_service::{Action, SourceInput};
    use training_core::{
        ftms::{IndoorBikeRecord, MetricSample, PowerSample},
        sources::{Channel, Measurement, SourceId},
    };
    let mut rig = Rig::with_capabilities(None, crate::control_io::simulator::CAPABILITIES).await;
    rig.acquire().await;
    let source = SourceId {
        device_id: "synthetic-trainer".into(),
        channel: Channel::Ftms,
    };
    let at = rig.service.origin.elapsed_ms();
    rig.service.note(SourceInput::Connected {
        source: source.clone(),
        generation: 1,
        at_ms: at,
    });
    rig.service.note(SourceInput::Data {
        source,
        generation: 1,
        at_ms: at,
        measurement: Measurement::Ftms(IndoorBikeRecord {
            power: Some(PowerSample {
                watts: 200,
                received_at_ms: at,
            }),
            speed: Some(MetricSample {
                value: 20.0,
                received_at_ms: at,
                quality: training_core::activity::Quality::Measured,
            }),
            ..Default::default()
        }),
    });
    let speed = |status: &crate::recording_service::RecordingStatus| {
        status
            .metrics
            .iter()
            .find(|m| m.metric == "speed")
            .unwrap()
            .value
            .unwrap()
    };
    let status = rig
        .service
        .action(Action::SpeedPreference(true))
        .await
        .unwrap();
    assert!(status.virtual_speed_needs_weight);
    assert_eq!(speed(&status), 20.0);
    let status = rig
        .service
        .action(Action::BodyWeight(Some(75)))
        .await
        .unwrap();
    assert!(!status.virtual_speed_needs_weight);
    assert!((speed(&status) - 9.373).abs() < 0.001);
    let grade =
        Command::Simulation(training_core::ftms::targets::SimulationParameters::for_grade(500));
    rig.service.trainer_command(1, grade).await.unwrap();
    assert_eq!(rig.next().await[0], 0x11);
    assert!((speed(&rig.service.status()) - 9.373).abs() < 0.001);
    rig.ack(0x11, 1);
    crate::test_support::eventually(|| {
        ((speed(&rig.service.status()) - 4.116).abs() < 0.001).then_some(())
    })
    .await;
    let status = rig
        .service
        .action(Action::SpeedPreference(false))
        .await
        .unwrap();
    assert_eq!(speed(&status), 20.0);
    rig.service
        .action(Action::SpeedPreference(true))
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(150))
        .await
        .unwrap();
    assert_eq!(rig.next().await[0], 5);
    rig.ack(5, 1);
    crate::test_support::eventually(|| {
        ((speed(&rig.service.status()) - 9.373).abs() < 0.001).then_some(())
    })
    .await;
    let status = rig.service.action(Action::BodyWeight(None)).await.unwrap();
    assert!(status.virtual_speed_needs_weight);
    assert_eq!(speed(&status), 20.0);
}

#[tokio::test]
async fn donor_inventory_drives_exact_resistance_and_grade_writes_until_reconnect() {
    use crate::runtime::manual_control::TrainerIntent;
    let mut info = crate::simulator::info();
    info.feature_bytes = Some(vec![1, 0x40, 0, 0, 0x0c, 0xa0, 0, 0]);
    info.supported_resistance_range_bytes = Some(vec![0, 0, 100, 0, 1, 0]);
    info.supported_inclination_range_bytes = Some(vec![0, 0, 60, 0, 1, 0]);
    let caps = info.control_capabilities().unwrap();
    let mut rig = Rig::with_capabilities(None, caps).await;
    rig.acquire().await;
    for (intent, bytes) in [
        (TrainerIntent::Resistance { tenths_level: 0 }, vec![4, 0]),
        (
            TrainerIntent::Resistance { tenths_level: 100 },
            vec![4, 100],
        ),
        (
            TrainerIntent::Simulation {
                grade_hundredths_percent: 0,
            },
            vec![0x11, 0, 0, 0, 0, 40, 51],
        ),
        (
            TrainerIntent::Simulation {
                grade_hundredths_percent: 600,
            },
            vec![0x11, 0, 0, 0x58, 2, 40, 51],
        ),
    ] {
        let command = intent.command();
        rig.service.trainer_command(1, command).await.unwrap();
        assert_eq!(rig.next().await, bytes);
        rig.ack(bytes[0], 1);
        rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(command)))
            .await;
    }
    assert_eq!(
        rig.service
            .trainer_command(1, TrainerIntent::Resistance { tenths_level: 101 }.command())
            .await
            .unwrap_err(),
        ControlError::InvalidTarget
    );
    for grade_hundredths_percent in [-1, 601] {
        let command = TrainerIntent::Simulation {
            grade_hundredths_percent,
        }
        .command();
        assert_eq!(
            rig.service.trainer_command(1, command).await.unwrap_err(),
            ControlError::InvalidTarget
        );
    }
    assert!(rig.calls.try_recv().is_err());
    rig.service.revoke_control(1);
    info.feature_bytes = Some(vec![1, 0x40, 0, 0, 8, 0, 0, 0]);
    let (mut ready, _, calls) = super::tests::ready_with_fence(2, rig.service.control_fence());
    if let ControlEvent::Ready { capabilities, .. } = &mut ready {
        *capabilities = info.control_capabilities().unwrap();
    }
    rig.service.note_control(ready);
    let current = rig.wait(|s| s.ready && s.snapshot.generation == 2).await;
    assert_eq!(current.snapshot.acknowledged_target, None);
    assert_eq!(
        current.snapshot.capabilities.unwrap().resistance_limits,
        None
    );
    assert!(
        rig.service
            .trainer_command(1, Command::Resistance(0))
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn manual_start_and_mode_switch_require_the_current_confirmed_setting() {
    let mut rig = Rig::with_capabilities(None, crate::control_io::simulator::CAPABILITIES).await;
    rig.acquire().await;
    // A conclusively rejected first ERG request never established an ERG load.
    rig.service
        .trainer_command(1, Command::Power(150))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 4);
    rig.wait(|s| {
        matches!(
            s.outcome,
            Some(Outcome::Rejected {
                command: Command::Power(150),
                ..
            })
        )
    })
    .await;
    rig.service
        .trainer_command(1, Command::Resistance(20))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![4, 20]);
    rig.ack(4, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(Target::Resistance(20)))
        .await;
    rig.service
        .trainer_command(1, Command::Power(300))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 44, 1]);
    rig.ack(5, 1);
    let old = rig.wait_for_power(300).await.edit_revision.unwrap();
    assert_eq!(
        rig.service
            .trainer_command_at(1, Command::Start, Some(old), Some(Target::Power(100)))
            .await
            .unwrap_err(),
        ControlError::InvalidTarget
    );
    for command in [
        Command::Resistance(20),
        Command::Inclination(10),
        Command::Simulation(training_core::ftms::targets::SimulationParameters::for_grade(100)),
    ] {
        assert_eq!(
            rig.service.trainer_command(1, command).await.unwrap_err(),
            ControlError::StopRequired
        );
    }
    assert!(rig.calls.try_recv().is_err());
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    assert!(rig.service.control_state().unwrap().edit_revision.is_none());
    assert!(
        rig.service
            .trainer_command_at(1, Command::Resistance(20), Some(old), None)
            .await
            .is_err()
    );
    rig.ack(8, 4);
    rig.wait(|s| {
        matches!(
            s.outcome,
            Some(Outcome::Rejected {
                command: Command::Stop,
                ..
            })
        )
    })
    .await;
    assert!(
        rig.service
            .trainer_command(1, Command::Resistance(20))
            .await
            .is_err()
    );
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    let current = rig
        .wait(|s| s.snapshot.acknowledged_target.is_none() && s.edit_revision.is_some())
        .await
        .edit_revision
        .unwrap();
    assert_ne!(old, current);
    assert!(
        rig.service
            .trainer_command_at(1, Command::Resistance(20), Some(old), None)
            .await
            .is_err()
    );
    assert!(rig.calls.try_recv().is_err());
    rig.service
        .trainer_command_at(1, Command::Resistance(20), Some(current), None)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![4, 20]);
}

#[tokio::test]
async fn reacquiring_control_requires_a_confirmed_stop_before_leaving_erg() {
    let mut rig = Rig::with_capabilities(None, crate::control_io::simulator::CAPABILITIES).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(300))
        .await
        .unwrap();
    assert_eq!(rig.next().await, [5, 44, 1]);
    rig.ack(5, 1);
    rig.wait_for_power(300).await;
    rig.service
        .trainer_command(1, Command::Power(310))
        .await
        .unwrap();
    assert_eq!(rig.next().await, [5, 54, 1]);
    rig.ack(5, 5);
    rig.wait(|status| status.snapshot.state == State::Unowned)
        .await;
    rig.acquire().await;
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Resistance(125))
            .await
            .unwrap_err(),
        ControlError::StopRequired
    );
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, [8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| !s.snapshot.stop_required).await;
    rig.service
        .trainer_command(1, Command::Resistance(125))
        .await
        .unwrap();
    assert_eq!(rig.next().await, [4, 125]);
}
