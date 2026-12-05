use super::*;
use crate::control_io::simulator::{self, Scenario};
use crate::test_support::eventually;
use std::{sync::Arc, time::Duration};
use training_core::ftms::targets::Target;
use training_core::ftms::{control::ProcedureResult, procedure::Fault};

#[tokio::test]
async fn simulated_responses_use_the_actual_actor_worker_and_original_timeout() {
    for scenario in [
        Scenario::Acknowledge,
        Scenario::RejectPower,
        Scenario::DropPowerResponse,
        Scenario::MalformedPowerResponse,
        Scenario::LoseControlOnPower,
        Scenario::DisconnectOnPower,
    ] {
        let (_directory, service) = crate::test_support::service().await;
        let origin = service.origin;
        let (writer, mut events, _) =
            simulator::connection(1, service.control_fence(), origin, scenario);
        service.note_control(ControlEvent::Ready {
            device_id: "synthetic-trainer".into(),
            generation: 1,
            requested_at_ms: 0,
            capabilities: simulator::CAPABILITIES,
            writer: writer.clone(),
        });
        let owner = Arc::downgrade(&service);
        let link = writer.clone();
        let forwarding = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(owner) = owner.upgrade() else {
                    return;
                };
                if let ControlEvent::Status { bytes, .. } = &event
                    && !owner.observe_control_status(&link, bytes, false)
                {
                    continue;
                }
                if matches!(event, ControlEvent::Disconnected { .. }) {
                    link.retire();
                }
                owner.note_control(event);
            }
        });
        tokio::time::timeout(Duration::from_secs(13), async {
            eventually(|| {
                (service.control_snapshot().unwrap().state == State::Unowned).then_some(())
            })
            .await;
            assert!(!service.control_snapshot().unwrap().stop_required);
            assert_eq!(service.status().state, "idle");
            service.trainer_command(1, Command::Acquire).await.unwrap();
            eventually(|| {
                (service.control_snapshot().unwrap().state == State::Owned).then_some(())
            })
            .await;
            service
                .trainer_command(1, Command::Power(183))
                .await
                .unwrap();
            loop {
                let status = service.control_state().unwrap();
                let done = match scenario {
                    Scenario::Acknowledge | Scenario::DropStopResponse | Scenario::RejectReset => {
                        status.snapshot.acknowledged_target == Some(Target::Power(183))
                    }
                    Scenario::RejectPower => {
                        status.outcome
                            == Some(Outcome::Rejected {
                                command: Command::Power(183),
                                result: ProcedureResult::Failed,
                            })
                    }
                    Scenario::DropPowerResponse => {
                        status.snapshot.state == State::Uncertain(Fault::Timeout)
                    }
                    Scenario::MalformedPowerResponse => {
                        status.snapshot.state == State::Uncertain(Fault::InvalidResponse)
                    }
                    Scenario::LoseControlOnPower => {
                        status.snapshot.state == State::Uncertain(Fault::ControlLost)
                    }
                    Scenario::DisconnectOnPower => status.snapshot.state == State::Disconnected,
                };
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            if matches!(scenario, Scenario::Acknowledge | Scenario::RejectPower) {
                service.trainer_command(1, Command::Stop).await.unwrap();
                eventually(|| (!service.control_snapshot().unwrap().stop_required).then_some(()))
                    .await;
            } else {
                assert!(service.control_snapshot().unwrap().stop_required);
                assert_eq!(
                    service.control_snapshot().unwrap().acknowledged_target,
                    None
                );
                assert_eq!(
                    service
                        .trainer_command(1, Command::Power(200))
                        .await
                        .unwrap_err(),
                    ControlError::Unavailable
                );
            }
            assert!(
                service
                    .store
                    .as_ref()
                    .unwrap()
                    .rides(0)
                    .await
                    .unwrap()
                    .is_empty()
            );
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "simulation did not converge: {scenario:?}, {:?}",
                service.control_state()
            )
        });
        writer.retire();
        forwarding.abort();
    }
}
