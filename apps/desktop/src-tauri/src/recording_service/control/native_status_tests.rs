use super::tests::ready_with_fence;
use super::*;
use crate::recording_service::{Action, RecordingService};
use std::sync::atomic::Ordering;
use training_core::{
    ftms::procedure::{Command, Effect, Fault, WriteResult},
    sources::Metric,
};

fn acquire_fixture(service: &RecordingService, generation: u64) -> Effect {
    let mut control = service.input.control.lock().unwrap();
    let now = service.origin.elapsed_ms();
    control.session.request(Command::Acquire, now).unwrap();
    let effect = control.session.next_effect(now).unwrap().unwrap();
    control
        .session
        .write_result(effect, WriteResult::Written, now);
    control.ingest(
        ControlEvent::Indication {
            generation,
            received_at_ms: now,
            bytes: vec![0x80, 0, 1],
        },
        now,
        |_| true,
    );
    assert_eq!(control.snapshot().state, State::Owned);
    effect
}

#[tokio::test]
async fn user_stop_fences_native_poll_before_its_frame_reaches_the_owner() {
    let (_directory, service) = crate::test_support::service().await;
    let fence = service.control_fence();
    let (event, writer, calls) = ready_with_fence(5, fence.clone());
    service.note_control(event);
    service
        .action(Action::Preference {
            metric: Metric::Power,
            source: None,
        })
        .await
        .unwrap();
    let acquire = acquire_fixture(&service, 5);
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(writer.write(acquire, 0, permit).await, WriteResult::Written);
    let target = {
        let mut control = service.input.control.lock().unwrap();
        let now = service.origin.elapsed_ms();
        control.session.request(Command::Power(200), now).unwrap();
        control.session.next_effect(now).unwrap().unwrap()
    };
    service.observe_control_status(&writer, &[2, 1], false);
    // The callback only fences I/O. The actor has not processed this status yet.
    assert_eq!(service.control_snapshot().unwrap().state, State::Owned);
    assert_eq!(
        writer.write(target, 0, permit).await,
        WriteResult::NotSubmitted
    );
    assert!(!writer.is_live());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    service.note_control(ControlEvent::Status {
        generation: 5,
        received_at_ms: service.origin.elapsed_ms(),
        bytes: vec![2, 1],
    });
    service
        .action(Action::Preference {
            metric: Metric::Power,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(
        service.control_snapshot().unwrap().state,
        State::Uncertain(Fault::Interrupted)
    );
}

#[tokio::test]
async fn own_stop_and_pause_status_leave_cleanup_write_live_until_indication_acknowledges_it() {
    for (command, bytes) in [(Command::Stop, vec![2, 1]), (Command::Pause, vec![2, 2])] {
        let (_directory, service) = crate::test_support::service().await;
        let fence = service.control_fence();
        let (event, writer, calls) = ready_with_fence(7, fence.clone());
        service.note_control(event);
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        acquire_fixture(&service, 7);
        let effect = {
            let mut control = service.input.control.lock().unwrap();
            let now = service.origin.elapsed_ms();
            control.session.request(command, now).unwrap();
            control.session.next_effect(now).unwrap().unwrap()
        };
        let revision = fence.revoke().unwrap();
        let permit = fence.stop_permit(revision).unwrap();
        service.observe_control_status(&writer, &bytes, false);
        assert!(writer.is_live());
        assert_eq!(fence.revision(), Some(revision));
        assert_eq!(writer.write(effect, 0, permit).await, WriteResult::Written);
        service.note_control(ControlEvent::Status {
            generation: 7,
            received_at_ms: service.origin.elapsed_ms(),
            bytes,
        });
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        assert_eq!(service.control_snapshot().unwrap().pending, Some(effect));
        {
            let mut control = service.input.control.lock().unwrap();
            control
                .session
                .write_result(effect, WriteResult::Written, service.origin.elapsed_ms());
        }
        service.note_control(ControlEvent::Indication {
            generation: 7,
            received_at_ms: service.origin.elapsed_ms(),
            bytes: vec![0x80, 8, 1],
        });
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        let snapshot = service.control_snapshot().unwrap();
        assert_eq!(snapshot.state, State::Owned);
        assert_eq!(snapshot.pending, None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn an_old_native_status_cannot_revoke_a_new_connections_intent() {
    let (_directory, service) = crate::test_support::service().await;
    let fence = service.control_fence();
    let (event, current, calls) = ready_with_fence(11, fence.clone());
    service.note_control(event);
    service
        .action(Action::Preference {
            metric: Metric::Power,
            source: None,
        })
        .await
        .unwrap();
    let (_, old, _) = ready_with_fence(7, fence.clone());
    let revision = fence.revision().unwrap();
    let permit = fence.arm(revision).unwrap();
    service.observe_control_status(&old, &[0xff], false);
    assert!(!old.is_live());
    assert!(current.is_live());
    assert_eq!(fence.revision(), Some(revision));
    assert_eq!(
        current
            .write(
                Effect {
                    generation: 11,
                    operation: 1,
                    command: Command::Acquire
                },
                0,
                permit
            )
            .await,
        WriteResult::Written
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
}

#[tokio::test]
async fn status_retirement_before_ready_cannot_publish_a_live_control_connection() {
    let (_directory, service) = crate::test_support::service().await;
    let (event, writer, calls) = ready_with_fence(3, service.control_fence());
    service.observe_control_status(&writer, &[2, 1], false);
    assert!(!writer.is_live());
    service.note_control(event);
    service
        .action(Action::Preference {
            metric: Metric::Power,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(
        service.control_snapshot().unwrap().state,
        State::Disconnected
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cleanup_callback_order_never_turns_status_into_an_acknowledgement() {
    use super::dispatch_tests::Rig;
    // Status, native write completion, and FTMS indication can arrive independently.
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for (command, code) in [(Command::Stop, 1), (Command::Pause, 2)] {
            let mut rig = Rig::new(Some(8)).await;
            rig.acquire().await;
            rig.service.trainer_command(1, command).await.unwrap();
            assert_eq!(rig.next().await, vec![8, code]);
            let mut written = false;
            let mut acknowledged = false;
            for event in order {
                match event {
                    0 => {
                        let bytes = vec![2, code];
                        if rig
                            .service
                            .observe_control_status(&rig.writer, &bytes, false)
                        {
                            rig.service.note_control(ControlEvent::Status {
                                generation: 1,
                                received_at_ms: rig.service.origin.elapsed_ms(),
                                bytes,
                            });
                        }
                        assert!(rig.writer.is_live());
                        rig.service
                            .action(Action::Preference {
                                metric: Metric::Power,
                                source: None,
                            })
                            .await
                            .unwrap();
                    }
                    1 => {
                        rig.release.notify_one();
                        rig.wait(|_| rig.service.input.control.lock().unwrap().flight.is_none())
                            .await;
                        written = true;
                    }
                    2 => {
                        rig.ack(8, 1);
                        rig.service
                            .action(Action::Preference {
                                metric: Metric::Power,
                                source: None,
                            })
                            .await
                            .unwrap();
                        acknowledged = true;
                    }
                    _ => unreachable!(),
                }
                let snapshot = rig.service.control_snapshot().unwrap();
                assert_eq!(snapshot.pending.is_none(), written && acknowledged);
                if !(written && acknowledged) {
                    assert_eq!(snapshot.state, State::Owned);
                    assert!(rig.service.control_fence().cleanup_pending());
                }
            }
            let late = order[2] == 0;
            assert_eq!(
                rig.service.control_snapshot().unwrap().state,
                if late { State::Unowned } else { State::Owned }
            );
            assert!(!rig.service.control_fence().cleanup_pending());
            if late {
                assert!(
                    rig.service
                        .trainer_command(1, Command::Power(200))
                        .await
                        .is_err()
                );
            }
            assert!(rig.calls.try_recv().is_err());
        }
    }
}

#[tokio::test]
async fn acquisition_reset_profile_preserves_only_confirmed_idle_ownership() {
    for allow in [false, true] {
        let (_directory, service) = crate::test_support::service().await;
        let fence = service.control_fence();
        let (event, writer, _) = ready_with_fence(5, fence.clone());
        service.note_control(event);
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        acquire_fixture(&service, 5);
        for _ in 0..3 {
            assert!(!service.observe_control_status(&writer, &[1], allow));
            service
                .action(Action::Preference {
                    metric: Metric::Power,
                    source: None,
                })
                .await
                .unwrap();
            assert!(writer.is_live());
            assert_eq!(
                service.control_snapshot().unwrap().state,
                if allow { State::Owned } else { State::Unowned }
            );
        }
        if allow {
            let now = service.origin.elapsed_ms();
            service
                .input
                .control
                .lock()
                .unwrap()
                .session
                .request(Command::Power(135), now)
                .unwrap();
            assert!(!service.observe_control_status(&writer, &[1], true));
            service
                .action(Action::Preference {
                    metric: Metric::Power,
                    source: None,
                })
                .await
                .unwrap();
            assert!(writer.is_live());
            let snapshot = service.control_snapshot().unwrap();
            assert_eq!(snapshot.state, State::Unowned);
            assert_eq!(snapshot.queued, None);
            assert_eq!(snapshot.requested_target, None);
        }
    }
}

#[tokio::test]
async fn acquisition_reset_profile_still_requires_write_and_indication_in_either_order() {
    for indication_first in [false, true] {
        let (_directory, service) = crate::test_support::service().await;
        let (event, writer, _) = ready_with_fence(5, service.control_fence());
        service.note_control(event);
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        let now = service.origin.elapsed_ms();
        let effect = {
            let mut control = service.input.control.lock().unwrap();
            control.session.request(Command::Acquire, now).unwrap();
            control.session.next_effect(now).unwrap().unwrap()
        };
        assert!(!service.observe_control_status(&writer, &[1], true));
        assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
        if indication_first {
            service.input.control.lock().unwrap().ingest(
                ControlEvent::Indication {
                    generation: 5,
                    received_at_ms: now,
                    bytes: vec![0x80, 0, 1],
                },
                now,
                |_| true,
            );
        } else {
            service.input.control.lock().unwrap().session.write_result(
                effect,
                WriteResult::Written,
                now,
            );
        }
        for _ in 0..3 {
            assert!(!service.observe_control_status(&writer, &[1], true));
            assert!(writer.is_live());
            let mut control = service.input.control.lock().unwrap();
            assert_eq!(control.snapshot().state, State::Unowned);
            assert_eq!(
                control.session.request(Command::Power(135), now),
                Err(training_core::ftms::procedure::ControlError::OwnershipRequired)
            );
        }
        if indication_first {
            service.input.control.lock().unwrap().session.write_result(
                effect,
                WriteResult::Written,
                now,
            );
        } else {
            service.input.control.lock().unwrap().ingest(
                ControlEvent::Indication {
                    generation: 5,
                    received_at_ms: now,
                    bytes: vec![0x80, 0, 1],
                },
                now,
                |_| true,
            );
        }
        assert_eq!(service.control_snapshot().unwrap().state, State::Owned);
    }
}

#[tokio::test]
async fn d100_short_resistance_status_does_not_interrupt_control_or_prevent_stop() {
    use super::dispatch_tests::Rig;
    use training_core::ftms::targets::{ResistanceLimits, Target};

    let mut caps = crate::control_io::simulator::CAPABILITIES;
    caps.resistance_limits = ResistanceLimits::from_supported_range(&[0, 0, 100, 0, 1, 0]);
    let mut rig = Rig::with_capabilities(None, caps).await;
    rig.acquire().await;

    for tenths in [0, 1, 10] {
        rig.service
            .trainer_command(1, Command::Resistance(tenths))
            .await
            .unwrap();
        assert_eq!(rig.next().await, vec![0x04, tenths]);
        rig.ack(0x04, 0x01);
        rig.wait(|status| status.snapshot.acknowledged_target == Some(Target::Resistance(tenths)))
            .await;
        for _ in 0..3 {
            assert!(
                !rig.service
                    .observe_control_status(&rig.writer, &[0x07, tenths], true)
            );
        }
        assert!(rig.writer.is_live());
    }

    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![0x08, 0x01]);
    rig.ack(0x08, 0x01);
    let stopped = rig.wait(|status| !status.snapshot.stop_required).await;
    assert_eq!(stopped.snapshot.state, State::Owned);
    assert_eq!(stopped.snapshot.acknowledged_target, None);
    assert!(
        rig.service
            .observe_control_status(&rig.writer, &[0x07, 0], false)
    );
    assert!(!rig.writer.is_live());
}

#[tokio::test]
async fn settled_status_allows_reacquisition_without_reconnecting_or_stopping_the_ride() {
    use super::dispatch_tests::Rig;
    for bytes in [vec![1], vec![2, 1], vec![2, 2], vec![3], vec![0xff]] {
        let mut rig = Rig::new(None).await;
        rig.acquire().await;
        rig.service
            .action(Action::Start {
                activity_id: "same-ride".into(),
                start_utc_ms: 1_700_000_000_000,
            })
            .await
            .unwrap();
        rig.service
            .trainer_command(1, Command::Power(135))
            .await
            .unwrap();
        assert_eq!(rig.next().await, vec![5, 135, 0]);
        rig.ack(5, 1);
        rig.wait_for_power(135).await;
        let old_permit = rig
            .service
            .control_fence()
            .arm(rig.service.control_fence().revision().unwrap())
            .unwrap();
        assert!(
            !rig.service
                .observe_control_status(&rig.writer, &bytes, false)
        );
        let released = rig.wait(|s| s.snapshot.state == State::Unowned).await;
        assert!(released.ready);
        assert!(rig.writer.is_live());
        assert_eq!(released.snapshot.generation, 1);
        assert_eq!(released.snapshot.acknowledged_target, None);
        assert_eq!(
            rig.service
                .control_fence()
                .submit(old_permit, Command::Power(200), async {
                    panic!("a stale target must never reach native I/O")
                })
                .await,
            Err::<(), _>(crate::control_dispatch::DispatchError::NotSubmitted)
        );
        assert_eq!(
            rig.service
                .trainer_command(1, Command::Power(140))
                .await
                .unwrap_err(),
            ControlError::OwnershipRequired
        );
        rig.acquire().await;
        assert!(rig.calls.try_recv().is_err());
        rig.service
            .trainer_command(1, Command::Power(140))
            .await
            .unwrap();
        assert_eq!(rig.next().await, vec![5, 140, 0]);
        rig.ack(5, 1);
        rig.wait_for_power(140).await;
        assert_eq!(rig.service.status.lock().unwrap().state, "recording");
        assert_eq!(
            rig.service.status.lock().unwrap().activity_id.as_deref(),
            Some("same-ride")
        );
    }
}

#[tokio::test]
async fn control_not_permitted_releases_cleanup_admission_but_never_claims_stop() {
    use super::dispatch_tests::Rig;
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 5);
    let rejected = rig.wait(|s| s.snapshot.state == State::Unowned).await;
    assert!(rejected.ready);
    assert!(rejected.snapshot.stop_required);
    assert!(matches!(
        rejected.outcome,
        Some(Outcome::Rejected {
            command: Command::Stop,
            ..
        })
    ));
    assert!(!rig.service.control_fence().cleanup_pending());
    rig.acquire().await;
    assert!(rig.service.control_snapshot().unwrap().stop_required);
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| !s.snapshot.stop_required).await;
}

#[tokio::test]
async fn stopped_and_paused_notifications_keep_pending_acquisition_writer_live() {
    for bytes in [vec![2, 1], vec![2, 2]] {
        let (_directory, service) = crate::test_support::service().await;
        let fence = service.control_fence();
        let (event, writer, _) = ready_with_fence(7, fence.clone());
        service.note_control(event);
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        let effect = {
            let mut control = service.input.control.lock().unwrap();
            let now = service.origin.elapsed_ms();
            control.session.request(Command::Acquire, now).unwrap();
            let effect = control.session.next_effect(now).unwrap().unwrap();
            control
                .session
                .write_result(effect, WriteResult::Written, now);
            effect
        };
        let revision = fence.revision();
        assert!(service.observe_control_status(&writer, &bytes, false));
        assert!(writer.is_live());
        assert_eq!(fence.revision(), revision);
        service.note_control(ControlEvent::Status {
            generation: 7,
            received_at_ms: service.origin.elapsed_ms(),
            bytes,
        });
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        assert_eq!(service.control_snapshot().unwrap().pending, Some(effect));
        assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
        service.note_control(ControlEvent::Indication {
            generation: 7,
            received_at_ms: service.origin.elapsed_ms(),
            bytes: vec![0x80, 0, 1],
        });
        service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        let snapshot = service.control_snapshot().unwrap();
        assert_eq!(snapshot.state, State::Owned);
        assert_eq!(snapshot.requested_target, None);
        assert_eq!(snapshot.acknowledged_target, None);
        assert!(writer.is_live());
    }
}
