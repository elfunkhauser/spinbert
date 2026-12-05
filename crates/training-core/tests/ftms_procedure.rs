mod common;

use common::capabilities;
use training_core::ftms::{
    control::{MachineStatus, PowerRange, ProcedureResult},
    procedure::{
        Command, ControlError, ControlSession, Effect, Fault, Outcome, State, WriteResult,
    },
    targets::Target::Power,
};

fn connected() -> ControlSession {
    let mut session = ControlSession::default();
    session.connected(1, capabilities(), 0).unwrap();
    session
}

fn owned() -> ControlSession {
    common::owned(connected(), 1, 2)
}

fn acknowledge(session: &mut ControlSession, effect: Effect, now_ms: u64) {
    assert_eq!(
        session.write_result(effect, WriteResult::Written, now_ms),
        Outcome::Pending
    );
    assert_eq!(
        session.receive_response(
            effect.generation,
            &[0x80, effect.command.bytes()[0], 1],
            now_ms
        ),
        Outcome::Acknowledged(effect.command)
    );
}

#[test]
fn acquire_requires_both_write_and_indication_in_either_order() {
    let mut session = connected();
    assert_eq!(
        session.request(Command::Power(183), 0),
        Err(ControlError::OwnershipRequired)
    );
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], 1),
        Outcome::Pending
    );
    assert_eq!(session.snapshot().state, State::Unowned);
    assert_eq!(session.next_effect(1), Ok(None));
    assert_eq!(
        session.write_result(effect, WriteResult::Written, 2),
        Outcome::Acknowledged(Command::Acquire)
    );
    assert_eq!(session.snapshot().state, State::Owned);
    assert_eq!(
        session.write_result(effect, WriteResult::Written, 3),
        Outcome::Ignored
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], 3),
        Outcome::Ignored
    );
    assert_eq!(owned().snapshot().state, State::Owned);
}

#[test]
fn requested_and_acknowledged_power_are_distinct_and_only_latest_unsent_target_is_kept() {
    let mut session = owned();
    session.request(Command::Power(183), 3).unwrap();
    session.request(Command::Power(200), 4).unwrap();
    let first = session.next_effect(5).unwrap().unwrap();
    assert_eq!(first.command.bytes(), [5, 200, 0]);
    assert_eq!(session.snapshot().requested_target, Some(Power(200)));
    assert_eq!(session.snapshot().acknowledged_target, None);
    session.request(Command::Power(220), 6).unwrap();
    session.request(Command::Power(240), 7).unwrap();
    assert_eq!(session.next_effect(8), Ok(None));
    acknowledge(&mut session, first, 9);
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(200)));
    assert_eq!(session.snapshot().requested_target, Some(Power(240)));
    let second = session.next_effect(10).unwrap().unwrap();
    assert_eq!(second.command.bytes(), [5, 240, 0]);
    assert_ne!(first.operation, second.operation);
    acknowledge(&mut session, second, 11);
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(240)));
    assert_eq!(session.next_effect(12), Ok(None));
}

#[test]
fn initial_control_requires_a_reset_acknowledgement_between_acquisitions() {
    let mut session = connected();
    session.require_initial_control();
    session.request(Command::Acquire, 1).unwrap();
    let acquire = session.next_effect(1).unwrap().unwrap();
    assert_eq!(acquire.command.bytes(), [0]);
    acknowledge(&mut session, acquire, 2);

    let reset = session.next_effect(3).unwrap().unwrap();
    assert_eq!(reset.command.bytes(), [1]);
    assert_eq!(
        session.write_result(reset, WriteResult::Written, 4),
        Outcome::Pending
    );
    assert_eq!(
        session.receive_status(1, MachineStatus::Reset),
        Outcome::Ignored
    );
    assert_eq!(session.next_effect(4), Ok(None));
    assert_eq!(
        session.request(Command::Power(183), 4),
        Err(ControlError::Unavailable)
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 1, 1], 5),
        Outcome::Acknowledged(Command::Reset)
    );
    assert_eq!(session.snapshot().state, State::Unowned);
    assert!(!session.snapshot().stop_required);

    let reacquire = session.next_effect(5).unwrap().unwrap();
    assert_eq!(reacquire.command.bytes(), [0]);
    assert!(session.initial_control_required());
    acknowledge(&mut session, reacquire, 6);
    assert!(!session.initial_control_required());
    assert_eq!(session.snapshot().state, State::Owned);
    session.request(Command::Power(183), 6).unwrap();
}

#[test]
fn an_initial_reset_without_a_response_times_out_without_reacquiring() {
    use training_core::ftms::procedure::PROCEDURE_TIMEOUT_MS;
    let mut session = connected();
    session.require_initial_control();
    session.request(Command::Acquire, 1).unwrap();
    let acquire = session.next_effect(1).unwrap().unwrap();
    acknowledge(&mut session, acquire, 2);
    let reset = session.next_effect(3).unwrap().unwrap();
    assert_eq!(
        session.write_result(reset, WriteResult::Written, 4),
        Outcome::Pending
    );
    assert_eq!(
        session.tick(3 + PROCEDURE_TIMEOUT_MS),
        Err(ControlError::Fault(Fault::Timeout))
    );
    assert!(session.initial_control_required());
    assert_eq!(session.snapshot().queued, None);
}

#[test]
fn release_clears_targets_and_ownership_on_reset_acknowledgement() {
    let mut session = owned();
    session.request(Command::Power(183), 3).unwrap();
    let power = session.next_effect(3).unwrap().unwrap();
    acknowledge(&mut session, power, 4);
    session.request(Command::Power(200), 5).unwrap();
    session.request_release(5).unwrap();
    let reset = session.next_effect(5).unwrap().unwrap();
    assert_eq!(reset.command.bytes(), [1]);
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(183)));
    assert_eq!(
        session.request(Command::Power(200), 5),
        Err(ControlError::Busy)
    );
    acknowledge(&mut session, reset, 6);
    assert_eq!(session.snapshot().state, State::Unowned);
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert!(!session.snapshot().stop_required);
    assert!(!session.snapshot().erg_stop_required);
    assert!(!session.can_acquire());
    assert_eq!(session.next_effect(6), Ok(None));
}

#[test]
fn feature_and_range_gates_do_not_use_measurement_support() {
    let mut session = owned();
    assert_eq!(
        session.request(Command::Power(49), 3),
        Err(ControlError::InvalidTarget)
    );
    assert_eq!(
        session.request(Command::Power(601), 3),
        Err(ControlError::InvalidTarget)
    );
    assert_eq!(
        session.request(Command::Power(0), 3),
        Err(ControlError::InvalidTarget)
    );
    let mut caps = capabilities();
    caps.features.target_bits = 0;
    session.connected(2, caps, 4).unwrap();
    session.request(Command::Acquire, 4).unwrap();
    let effect = session.next_effect(4).unwrap().unwrap();
    acknowledge(&mut session, effect, 5);
    assert_eq!(
        session.request(Command::Power(183), 6),
        Err(ControlError::Unsupported)
    );
    caps.features.target_bits = 8;
    caps.power_range = None;
    session.connected(3, caps, 7).unwrap();
    session.request(Command::Acquire, 7).unwrap();
    let effect = session.next_effect(7).unwrap().unwrap();
    acknowledge(&mut session, effect, 8);
    assert_eq!(
        session.request(Command::Power(183), 9),
        Err(ControlError::Unsupported)
    );
    assert_eq!(session.next_effect(9), Ok(None));
}

#[test]
fn stop_replaces_queued_power_and_waits_for_an_outstanding_procedure() {
    let mut session = owned();
    session.request(Command::Power(183), 3).unwrap();
    let first = session.next_effect(3).unwrap().unwrap();
    session.request(Command::Power(240), 4).unwrap();
    session.request(Command::Stop, 5).unwrap();
    assert_eq!(session.snapshot().requested_target, None);
    assert_eq!(
        session.request(Command::Power(300), 6),
        Err(ControlError::Busy)
    );
    assert_eq!(session.next_effect(6), Ok(None));
    acknowledge(&mut session, first, 7);
    let stop = session.next_effect(8).unwrap().unwrap();
    assert_eq!(stop.command.bytes(), [8, 1]);
    assert_eq!(
        session.receive_status(1, MachineStatus::Stopped),
        Outcome::Ignored
    );
    assert_eq!(session.snapshot().pending, Some(stop));
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(183)));
    acknowledge(&mut session, stop, 9);
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert_eq!(session.next_effect(10), Ok(None));
}

#[test]
fn stop_cancels_acquisition_and_is_idempotent_before_and_after_dispatch() {
    let mut session = connected();
    session.request(Command::Acquire, 0).unwrap();
    session.request(Command::Stop, 0).unwrap();
    assert_eq!(session.next_effect(0), Ok(None));
    session.request(Command::Acquire, 1).unwrap();
    let acquire = session.next_effect(1).unwrap().unwrap();
    session.request(Command::Stop, 2).unwrap();
    assert_eq!(
        session.write_result(acquire, WriteResult::Written, 3),
        Outcome::Ignored
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], 4),
        Outcome::Ignored
    );
    assert_ne!(session.snapshot().state, State::Owned);
    assert_eq!(session.next_effect(4), Ok(None));
    let mut session = owned();
    session.request(Command::Stop, 3).unwrap();
    session.request(Command::Pause, 3).unwrap();
    let effect = session.next_effect(3).unwrap().unwrap();
    assert_eq!(effect.command, Command::Stop);
    session.request(Command::Stop, 4).unwrap();
    acknowledge(&mut session, effect, 5);
    assert_eq!(session.next_effect(5), Ok(None));
}

#[test]
fn timeout_never_retries_or_accepts_a_late_same_opcode_reply() {
    let mut session = owned();
    session.request(Command::Power(183), 10).unwrap();
    let first = session.next_effect(10).unwrap().unwrap();
    session.write_result(first, WriteResult::Written, 9000);
    assert_eq!(session.tick(10009), Ok(()));
    assert_eq!(
        session.tick(10010),
        Err(ControlError::Fault(Fault::Timeout))
    );
    assert_eq!(session.snapshot().state, State::Uncertain(Fault::Timeout));
    assert_eq!(
        session.request(Command::Power(200), 10011),
        Err(ControlError::Unavailable)
    );
    assert_eq!(
        session.connected(1, capabilities(), 10011),
        Err(ControlError::StaleGeneration)
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 5, 1], 10012),
        Outcome::Ignored
    );
    session.connected(2, capabilities(), 10013).unwrap();
    assert_eq!(
        session.request(Command::Power(200), 10014),
        Err(ControlError::OwnershipRequired)
    );
    session.request(Command::Acquire, 10014).unwrap();
    let acquire = session.next_effect(10014).unwrap().unwrap();
    acknowledge(&mut session, acquire, 10015);
    session.request(Command::Power(200), 10016).unwrap();
    let second = session.next_effect(10016).unwrap().unwrap();
    assert_eq!(
        session.receive_response(1, &[0x80, 5, 1], u64::MAX),
        Outcome::Ignored
    );
    assert_eq!(
        session.write_result(first, WriteResult::Written, u64::MAX),
        Outcome::Ignored
    );
    assert_eq!(session.snapshot().acknowledged_target, None);
    acknowledge(&mut session, second, 10018);
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(200)));
}

#[test]
fn rejected_procedures_never_become_acknowledged_targets_or_automatic_retries() {
    for result in [2, 3, 4, 5] {
        let mut session = owned();
        session.request(Command::Power(183), 3).unwrap();
        let effect = session.next_effect(3).unwrap().unwrap();
        session.write_result(effect, WriteResult::Written, 4);
        assert!(matches!(
            session.receive_response(1, &[0x80, 5, result], 5),
            Outcome::Rejected {
                command: Command::Power(183),
                ..
            }
        ));
        assert_eq!(session.snapshot().acknowledged_target, None);
        assert_eq!(session.next_effect(6), Ok(None));
        assert_eq!(
            session.snapshot().state,
            if result == 5 {
                State::Unowned
            } else {
                State::Owned
            }
        );
    }
    let mut session = connected();
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    session.write_result(effect, WriteResult::Written, 1);
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 5], 2),
        Outcome::Rejected {
            command: Command::Acquire,
            result: ProcedureResult::ControlNotPermitted
        }
    );
}

#[test]
fn native_write_results_distinguish_definite_rejection_from_ambiguous_delivery() {
    for result in [
        WriteResult::NotSubmitted,
        WriteResult::AttRejected,
        WriteResult::Ambiguous,
    ] {
        let mut session = owned();
        session.request(Command::Power(183), 3).unwrap();
        let effect = session.next_effect(3).unwrap().unwrap();
        let expected = match result {
            WriteResult::NotSubmitted => Outcome::NotSubmitted(Command::Power(183)),
            WriteResult::AttRejected => Outcome::AttRejected(Command::Power(183)),
            _ => Outcome::Invalidated(Fault::AmbiguousWrite),
        };
        assert_eq!(session.write_result(effect, result, 4), expected);
        assert_eq!(session.next_effect(5), Ok(None));
        assert_eq!(session.snapshot().acknowledged_target, None);
    }
    let mut session = connected();
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    session.receive_response(1, &[0x80, 0, 1], 1);
    assert_eq!(
        session.write_result(effect, WriteResult::AttRejected, 2),
        Outcome::Invalidated(Fault::AmbiguousWrite)
    );
}

#[test]
fn wrong_malformed_and_conflicting_early_replies_invalidate_control() {
    for bytes in [
        &[0x80, 8, 1][..],
        &[0x80, 5],
        &[0x80, 5, 0],
        &[0x80, 5, 1, 0],
    ] {
        let mut session = owned();
        session.request(Command::Power(183), 3).unwrap();
        session.next_effect(3).unwrap();
        assert_eq!(
            session.receive_response(1, bytes, 4),
            Outcome::Invalidated(Fault::InvalidResponse)
        );
        assert_eq!(session.next_effect(5), Ok(None));
    }
    let mut session = connected();
    session.request(Command::Acquire, 0).unwrap();
    session.next_effect(0).unwrap();
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], 1),
        Outcome::Pending
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], 2),
        Outcome::Pending
    );
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 4], 3),
        Outcome::Invalidated(Fault::InvalidResponse)
    );
}

#[test]
fn status_disconnect_sleep_and_bad_clocks_revoke_future_effects() {
    for status in [
        MachineStatus::ControlLost,
        MachineStatus::Reset,
        MachineStatus::SafetyStop,
        MachineStatus::Stopped,
        MachineStatus::Paused,
    ] {
        let mut session = owned();
        session.request(Command::Power(183), 3).unwrap();
        assert!(matches!(
            session.receive_status(1, status),
            Outcome::Invalidated(_)
        ));
        assert_eq!(session.next_effect(4), Ok(None));
    }
    let mut session = owned();
    session.request(Command::Power(183), 3).unwrap();
    let effect = session.next_effect(3).unwrap().unwrap();
    assert_eq!(
        session.receive_status(1, MachineStatus::PowerChanged { watts: 183 }),
        Outcome::Ignored
    );
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert_eq!(
        session.interrupt(),
        Outcome::Invalidated(Fault::Interrupted)
    );
    assert_eq!(
        session.write_result(effect, WriteResult::Written, 4),
        Outcome::Ignored
    );
    session.connected(2, capabilities(), 4).unwrap();
    assert!(!session.disconnected(1));
    assert_eq!(
        session.receive_status(1, MachineStatus::ControlLost),
        Outcome::Ignored
    );
    assert!(session.disconnected(2));
    assert_eq!(session.snapshot().state, State::Disconnected);
    assert_eq!(
        session.connected(2, capabilities(), 4),
        Err(ControlError::StaleGeneration)
    );
    session.connected(3, capabilities(), 5).unwrap();
    assert_eq!(
        session.tick(4),
        Err(ControlError::Fault(Fault::ClockInvalid))
    );
    session.connected(4, capabilities(), u64::MAX).unwrap();
    session.request(Command::Acquire, u64::MAX).unwrap();
    assert_eq!(
        session.next_effect(u64::MAX),
        Err(ControlError::Fault(Fault::ClockInvalid))
    );
}

#[test]
fn start_pause_and_rejection_preserve_the_last_confirmed_target_truthfully() {
    let mut session = owned();
    session.request(Command::Power(150), 3).unwrap();
    let power = session.next_effect(3).unwrap().unwrap();
    acknowledge(&mut session, power, 4);
    session.request(Command::Start, 5).unwrap();
    let start = session.next_effect(5).unwrap().unwrap();
    assert_eq!(start.command.bytes(), [7]);
    acknowledge(&mut session, start, 6);
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(150)));
    session.request(Command::Power(183), 7).unwrap();
    let rejected = session.next_effect(7).unwrap().unwrap();
    session.write_result(rejected, WriteResult::Written, 8);
    assert_eq!(
        session.receive_response(1, &[0x80, 5, 3], 9),
        Outcome::Rejected {
            command: Command::Power(183),
            result: ProcedureResult::InvalidParameter,
        }
    );
    assert_eq!(session.snapshot().requested_target, Some(Power(183)));
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(150)));
    session.request(Command::Pause, 10).unwrap();
    let pause = session.next_effect(10).unwrap().unwrap();
    assert_eq!(pause.command.bytes(), [8, 2]);
    assert_eq!(
        session.receive_status(1, MachineStatus::Paused),
        Outcome::Ignored
    );
    assert_eq!(session.snapshot().acknowledged_target, Some(Power(150)));
    acknowledge(&mut session, pause, 11);
    assert!(session.snapshot().stop_required);
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert_eq!(session.snapshot().requested_target, None);
    assert_eq!(Command::Power(-20).bytes(), [5, 236, 255]);
}

#[test]
fn unconfirmed_actuation_survives_fault_and_disconnect_until_stop_is_acknowledged() {
    let mut session = connected();
    assert!(!session.snapshot().stop_required);
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    assert!(session.snapshot().stop_required);
    session.write_result(effect, WriteResult::Ambiguous, 1);
    assert!(session.snapshot().stop_required);
    session.disconnected(1);
    assert!(session.snapshot().stop_required);
    session.connected(2, capabilities(), 2).unwrap();
    assert!(!session.snapshot().stop_required);
    session.request(Command::Acquire, 2).unwrap();
    let effect = session.next_effect(2).unwrap().unwrap();
    acknowledge(&mut session, effect, 3);
    session.request(Command::Stop, 4).unwrap();
    let stop = session.next_effect(4).unwrap().unwrap();
    session.write_result(stop, WriteResult::Written, 5);
    assert!(session.snapshot().stop_required);
    session.receive_response(2, &[0x80, 8, 1], 6);
    assert!(!session.snapshot().stop_required);
    session.receive_status(2, MachineStatus::ControlLost);
    assert!(!session.snapshot().stop_required);
}

#[test]
fn proven_nonsubmission_and_rejection_preserve_the_previous_stop_requirement() {
    for result in [WriteResult::NotSubmitted, WriteResult::AttRejected] {
        let mut session = connected();
        session.request(Command::Acquire, 0).unwrap();
        let effect = session.next_effect(0).unwrap().unwrap();
        session.write_result(effect, result, 1);
        assert!(!session.snapshot().stop_required);
        assert_eq!(session.snapshot().state, State::Unowned);
    }
    let mut session = connected();
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    session.write_result(effect, WriteResult::Written, 1);
    session.receive_response(1, &[0x80, 0, 5], 2);
    assert!(!session.snapshot().stop_required);
    let mut session = owned();
    session.request(Command::Power(183), 3).unwrap();
    let effect = session.next_effect(3).unwrap().unwrap();
    session.write_result(effect, WriteResult::NotSubmitted, 4);
    assert!(session.snapshot().stop_required);
}

#[test]
fn pending_issue_time_uses_the_existing_effect_deadline_not_queue_or_callback_time() {
    let mut session = owned();
    assert_eq!(session.pending_since_ms(), None);
    session.request(Command::Power(183), 10).unwrap();
    assert_eq!(session.pending_since_ms(), None);
    let effect = session.next_effect(20).unwrap().unwrap();
    assert_eq!(session.pending_since_ms(), Some(20));
    session.write_result(effect, WriteResult::Written, 21);
    assert_eq!(session.pending_since_ms(), Some(20));
    assert_eq!(
        session.receive_response(1, &[0x80, 5, 1], 22),
        Outcome::Acknowledged(Command::Power(183))
    );
    assert_eq!(session.pending_since_ms(), None);
}

#[test]
fn settled_control_loss_can_be_reacquired_on_the_same_connection() {
    for (minimum_watts, maximum_watts, increment_watts) in
        [(50, 600, 1), (0, 2000, 5), (100, 500, 5)]
    {
        let range = PowerRange {
            minimum_watts,
            maximum_watts,
            increment_watts,
        };
        for status in [
            MachineStatus::ControlLost,
            MachineStatus::Reset,
            MachineStatus::SafetyStop,
            MachineStatus::Stopped,
            MachineStatus::Paused,
        ] {
            let mut caps = capabilities();
            caps.power_range = Some(range);
            let mut session = ControlSession::default();
            session.connected(1, caps, 0).unwrap();
            let mut session = common::owned(session, 2, 2);
            session.request(Command::Power(135), 3).unwrap();
            let target = session.next_effect(3).unwrap().unwrap();
            acknowledge(&mut session, target, 4);
            session.request(Command::Power(140), 5).unwrap();
            assert!(matches!(
                session.receive_status(1, status),
                Outcome::Invalidated(_)
            ));
            let snapshot = session.snapshot();
            assert_eq!(snapshot.state, State::Unowned);
            assert_eq!(snapshot.generation, 1);
            assert_eq!(snapshot.capabilities, Some(caps));
            assert_eq!(snapshot.acknowledged_target, None);
            assert_eq!(snapshot.requested_target, None);
            assert!(snapshot.stop_required);
            assert_eq!(session.next_effect(6), Ok(None));
            assert_eq!(
                session.request(Command::Power(140), 6),
                Err(ControlError::OwnershipRequired)
            );
            session.request(Command::Acquire, 7).unwrap();
            let acquire = session.next_effect(7).unwrap().unwrap();
            assert_eq!(acquire.command, Command::Acquire);
            acknowledge(&mut session, acquire, 8);
            assert_eq!(
                session.request(Command::Power(range.maximum_watts + 1), 9),
                Err(ControlError::InvalidTarget)
            );
            session
                .request(Command::Power(range.maximum_watts), 9)
                .unwrap();
            let target = session.next_effect(9).unwrap().unwrap();
            acknowledge(&mut session, target, 10);
            assert_eq!(
                session.snapshot().acknowledged_target,
                Some(Power(range.maximum_watts))
            );
        }
    }
}

#[test]
fn explicit_control_rejection_allows_a_fresh_acquire_without_replaying_targets() {
    let mut session = owned();
    session.request(Command::Power(135), 3).unwrap();
    let target = session.next_effect(3).unwrap().unwrap();
    session.write_result(target, WriteResult::Written, 4);
    session.request(Command::Power(140), 4).unwrap();
    assert!(matches!(
        session.receive_response(1, &[0x80, 5, 5], 5),
        Outcome::Rejected { .. }
    ));
    assert_eq!(session.snapshot().state, State::Unowned);
    assert_eq!(session.snapshot().capabilities, Some(capabilities()));
    assert_eq!(session.next_effect(6), Ok(None));
    session.request(Command::Acquire, 6).unwrap();
    let acquire = session.next_effect(6).unwrap().unwrap();
    acknowledge(&mut session, acquire, 7);
    assert_eq!(session.next_effect(8), Ok(None));
}

#[test]
fn stopped_and_paused_status_do_not_cancel_pending_ownership_or_acknowledge_it() {
    for status in [MachineStatus::Stopped, MachineStatus::Paused] {
        for written_first in [false, true] {
            let mut session = connected();
            session.request(Command::Acquire, 0).unwrap();
            let effect = session.next_effect(0).unwrap().unwrap();
            if written_first {
                assert_eq!(
                    session.write_result(effect, WriteResult::Written, 1),
                    Outcome::Pending
                );
            }
            for _ in 0..2 {
                assert_eq!(session.receive_status(1, status), Outcome::Ignored);
                assert_eq!(session.snapshot().state, State::Unowned);
                assert_eq!(session.snapshot().pending, Some(effect));
                assert_eq!(session.snapshot().requested_target, None);
            }
            assert_eq!(
                session.request(Command::Power(135), 2),
                Err(ControlError::OwnershipRequired)
            );
            let response = session.receive_response(1, &[0x80, 0, 1], 3);
            if written_first {
                assert_eq!(response, Outcome::Acknowledged(Command::Acquire));
            } else {
                assert_eq!(response, Outcome::Pending);
                assert_eq!(session.snapshot().state, State::Unowned);
                assert_eq!(
                    session.write_result(effect, WriteResult::Written, 4),
                    Outcome::Acknowledged(Command::Acquire)
                );
            }
            assert_eq!(session.snapshot().state, State::Owned);
            assert_eq!(session.snapshot().requested_target, None);
            assert_eq!(session.snapshot().acknowledged_target, None);
        }
    }
}
