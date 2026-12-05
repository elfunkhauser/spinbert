use super::*;
use crate::control_dispatch::DispatchFence;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use training_core::ftms::procedure::{Command, Effect, Fault, WriteResult};
use training_core::ftms::targets::Target;

fn ready(
    generation: u64,
) -> (
    ControlEvent,
    ControlWriter,
    Arc<AtomicUsize>,
    Arc<DispatchFence>,
) {
    let fence = Arc::new(DispatchFence::default());
    let (event, writer, calls) = ready_with_fence(generation, fence.clone());
    (event, writer, calls, fence)
}

pub(super) fn ready_with_fence(
    generation: u64,
    fence: Arc<DispatchFence>,
) -> (ControlEvent, ControlWriter, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let recorded = calls.clone();
    let writer = ControlWriter::spawn(
        generation,
        fence.clone(),
        || 0,
        move |_| {
            let recorded = recorded.clone();
            async move {
                recorded.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        },
    );
    (
        ControlEvent::Ready {
            device_id: "synthetic-trainer".into(),
            generation,
            requested_at_ms: 0,
            capabilities: crate::test_support::erg_capabilities(),
            writer: writer.clone(),
        },
        writer,
        calls,
    )
}

#[tokio::test]
async fn readiness_never_acquires_control_and_stale_ready_retires_only_its_own_writer() {
    let mut owner = TrainerControl::default();
    let (event, writer, calls, fence) = ready(7);
    owner.ingest(event, 0, |_| true);
    assert_eq!(owner.snapshot().state, State::Unowned);
    assert_eq!(owner.snapshot().generation, 7);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let (stale, old, _, old_fence) = ready(6);
    owner.ingest(stale, 1, |_| true);
    let permit = old_fence.arm(old_fence.revision().unwrap()).unwrap();
    assert_eq!(
        old.write(
            Effect {
                generation: 6,
                operation: 1,
                command: Command::Acquire
            },
            0,
            permit
        )
        .await,
        WriteResult::NotSubmitted
    );
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write(
                Effect {
                    generation: 7,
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
    assert_eq!(owner.snapshot().state, State::Unowned);
}

#[tokio::test]
async fn indication_and_status_use_the_current_core_generation_and_independent_gatt_ack() {
    let mut owner = TrainerControl::default();
    let (event, writer, _, _fence) = ready(9);
    owner.ingest(event, 0, |_| true);
    owner.session.request(Command::Acquire, 0).unwrap();
    let effect = owner.session.next_effect(0).unwrap().unwrap();
    owner.ingest(
        ControlEvent::Indication {
            generation: 8,
            received_at_ms: u64::MAX,
            bytes: vec![0x80, 0, 1],
        },
        1,
        |_| true,
    );
    assert_eq!(owner.snapshot().state, State::Unowned);
    owner.ingest(
        ControlEvent::Indication {
            generation: 9,
            received_at_ms: 1,
            bytes: vec![0x80, 0, 1],
        },
        1,
        |_| true,
    );
    assert_eq!(owner.snapshot().state, State::Unowned);
    owner.session.write_result(effect, WriteResult::Written, 2);
    assert_eq!(owner.snapshot().state, State::Owned);
    owner.ingest(
        ControlEvent::Status {
            generation: 8,
            received_at_ms: 2,
            bytes: vec![0xff],
        },
        2,
        |_| true,
    );
    assert_eq!(owner.snapshot().state, State::Owned);
    owner.ingest(
        ControlEvent::Status {
            generation: 9,
            received_at_ms: 3,
            bytes: vec![0xff],
        },
        3,
        |_| true,
    );
    assert_eq!(owner.snapshot().state, State::Unowned);
    assert!(owner.status().ready);
    assert!(writer.is_live());
    assert_eq!(
        owner.session.request(Command::Power(140), 3),
        Err(ControlError::OwnershipRequired)
    );
}

#[tokio::test]
async fn lifecycle_rejection_and_disconnect_retire_links_without_rearming_on_resume() {
    let mut owner = TrainerControl::default();
    let (event, writer, _, fence) = ready(3);
    owner.ingest(event, 0, |_| true);
    owner.observe(1, |_| false);
    assert_eq!(owner.snapshot().state, State::Uncertain(Fault::Interrupted));
    owner.observe(2, |_| true);
    assert_eq!(owner.snapshot().state, State::Uncertain(Fault::Interrupted));
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write(
                Effect {
                    generation: 3,
                    operation: 1,
                    command: Command::Acquire
                },
                0,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    let (event, _, _, _) = ready(4);
    owner.ingest(event, 3, |_| true);
    owner.ingest(ControlEvent::Disconnected { generation: 3 }, 4, |_| true);
    assert_eq!(owner.snapshot().state, State::Unowned);
    owner.ingest(ControlEvent::Disconnected { generation: 4 }, 5, |_| true);
    assert_eq!(owner.snapshot().state, State::Disconnected);
    owner.ingest(
        ControlEvent::Status {
            generation: 4,
            received_at_ms: 6,
            bytes: vec![2],
        },
        6,
        |_| true,
    );
    assert_eq!(owner.snapshot().state, State::Disconnected);
}

#[tokio::test]
async fn stale_sleep_packets_and_unsupported_status_do_not_poison_a_current_connection() {
    let mut owner = TrainerControl::default();
    let (mut event, _, _, _) = ready(2);
    if let ControlEvent::Ready {
        requested_at_ms, ..
    } = &mut event
    {
        *requested_at_ms = 6;
    }
    owner.ingest(event, 6, |at| at > 5);
    owner.ingest(
        ControlEvent::Status {
            generation: 2,
            received_at_ms: 4,
            bytes: vec![0xff],
        },
        7,
        |at| at > 5,
    );
    owner.ingest(
        ControlEvent::Status {
            generation: 2,
            received_at_ms: 7,
            bytes: vec![0x09],
        },
        7,
        |at| at > 5,
    );
    assert_eq!(owner.snapshot().state, State::Unowned);
    owner.ingest(
        ControlEvent::Status {
            generation: 2,
            received_at_ms: 8,
            bytes: vec![2],
        },
        8,
        |at| at > 5,
    );
    assert_eq!(owner.snapshot().state, State::Uncertain(Fault::Interrupted));
}

#[tokio::test]
async fn actor_routes_control_without_changing_live_recording_or_sending_commands() {
    use crate::recording_service::Action;
    use training_core::sources::Metric;
    let (_directory, service) = crate::test_support::service().await;
    let origin = service.origin;
    let (event, _, calls, _) = ready(5);
    service.note_control(event);
    crate::test_support::send_heart_rate(&service, "hr", origin.elapsed_ms(), 128);
    let live = service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(128.0)
    );
    assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
    service.note_control(ControlEvent::Status {
        generation: 5,
        received_at_ms: origin.elapsed_ms(),
        bytes: vec![0xff],
    });
    let live = service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(service.control_snapshot().unwrap().state, State::Unowned);
    assert_eq!(live.state, "idle");
    assert_eq!(
        live.metrics
            .iter()
            .find(|m| m.metric == "heart_rate")
            .unwrap()
            .value,
        Some(128.0)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn delayed_response_received_before_the_current_procedure_cannot_acknowledge_it() {
    use training_core::ftms::procedure::WriteResult;
    let mut owner = TrainerControl::default();
    let (ready, _writer, _calls, _fence) = ready(1);
    owner.ingest(ready, 0, |_| true);
    owner.session.request(Command::Acquire, 0).unwrap();
    let acquire = owner.session.next_effect(0).unwrap().unwrap();
    owner.session.write_result(acquire, WriteResult::Written, 1);
    owner.ingest(
        ControlEvent::Indication {
            generation: 1,
            received_at_ms: 1,
            bytes: vec![0x80, 0, 1],
        },
        2,
        |_| true,
    );
    owner.session.request(Command::Power(183), 10).unwrap();
    let previous = owner.session.next_effect(10).unwrap().unwrap();
    owner
        .session
        .write_result(previous, WriteResult::Written, 11);
    owner.ingest(
        ControlEvent::Indication {
            generation: 1,
            received_at_ms: 12,
            bytes: vec![0x80, 5, 1],
        },
        13,
        |_| true,
    );
    assert_eq!(
        owner.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    owner.session.request(Command::Power(184), 20).unwrap();
    let current = owner.session.next_effect(20).unwrap().unwrap();
    owner
        .session
        .write_result(current, WriteResult::Written, 21);
    owner.ingest(
        ControlEvent::Indication {
            generation: 1,
            received_at_ms: 12,
            bytes: vec![0x80, 5, 1],
        },
        22,
        |_| true,
    );
    assert_eq!(
        owner.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    assert_eq!(owner.snapshot().pending, Some(current));
    owner.ingest(
        ControlEvent::Indication {
            generation: 1,
            received_at_ms: 23,
            bytes: vec![0x80, 5, 1],
        },
        24,
        |_| true,
    );
    assert_eq!(
        owner.snapshot().acknowledged_target,
        Some(Target::Power(184))
    );
}
