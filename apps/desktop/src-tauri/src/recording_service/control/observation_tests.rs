use super::dispatch_tests::Rig;
use super::*;
use training_core::ftms::targets::Target;

#[tokio::test]
async fn native_write_completion_never_substitutes_for_ftms_acceptance() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    let written = rig
        .wait(|s| {
            matches!(
                s.write_observation,
                Some((
                    Effect {
                        command: Command::Power(183),
                        ..
                    },
                    WriteObservation::Observed {
                        result: training_core::ftms::procedure::WriteResult::Written,
                        ..
                    }
                ))
            )
        })
        .await;
    let (effect, observation) = written.write_observation.unwrap();
    assert_eq!(effect.generation, 1);
    assert_eq!(written.snapshot.requested_target, Some(Target::Power(183)));
    assert_eq!(written.snapshot.acknowledged_target, None);
    assert!(written.snapshot.pending.is_some());
    assert_eq!(written.outcome, None);
    rig.ack(5, 1);
    let accepted = rig.wait_for_power(183).await;
    assert_eq!(
        accepted.outcome,
        Some(Outcome::Acknowledged(Command::Power(183)))
    );
    assert_eq!(accepted.write_observation, Some((effect, observation)));
    let (ready, _writer, _calls) = super::tests::ready_with_fence(2, rig.service.control_fence());
    rig.service.note_control(ready);
    let replaced = rig.wait(|s| s.snapshot.generation == 2).await;
    assert_eq!(
        replaced.write_observation, None,
        "a new connection cannot inherit old I/O evidence"
    );
}
#[tokio::test]
async fn cancellation_of_a_blocked_write_does_not_claim_a_successful_native_completion() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.service.revoke_control(1);
    let retired = rig.wait(|s| s.snapshot.state == State::Disconnected).await;
    let (effect, observation) = retired.write_observation.unwrap();
    assert_eq!(effect.command, Command::Power(183));
    assert_eq!(
        observation.result(),
        training_core::ftms::procedure::WriteResult::Ambiguous
    );
    assert_eq!(retired.snapshot.acknowledged_target, None);
}
