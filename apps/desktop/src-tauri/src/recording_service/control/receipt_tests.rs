use super::{dispatch_tests::Rig, history_tests::saved, *};
use crate::{
    recording_service::Action,
    storage::control_history::{ProcedureResult, ReceiptKind},
    trainer_command::TrainerCommand,
};
use training_core::ftms::targets::Target;
use training_core::sources::Metric;

#[tokio::test]
async fn early_status_and_indication_keep_their_receipt_times_without_claiming_native_completion() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    let received = rig.service.origin.elapsed_ms();
    rig.service.note_control(ControlEvent::Status {
        generation: 1,
        received_at_ms: received,
        bytes: vec![8, 183, 0],
    });
    rig.service.note_control(ControlEvent::Indication {
        generation: 1,
        received_at_ms: received,
        bytes: vec![0x80, 5, 1],
    });
    let rows = saved(&rig, "ride", |r| r.len() == 1 && r[0].receipts.len() == 2).await;
    assert_eq!(rows[0].version, 2);
    assert_eq!(
        rows[0].receipts.iter().map(|r| r.kind).collect::<Vec<_>>(),
        vec![ReceiptKind::Status, ReceiptKind::Indication]
    );
    assert_eq!(
        rows[0]
            .receipts
            .iter()
            .map(|r| r.bytes_prefix.clone())
            .collect::<Vec<_>>(),
        vec![vec![8, 183, 0], vec![0x80, 5, 1]]
    );
    assert!(
        rows[0]
            .receipts
            .iter()
            .all(|r| r.received_ms == received && r.observed_ms >= received && r.byte_length == 3)
    );
    assert_eq!(rows[0].native_write, None);
    assert_eq!(rows[0].conclusion, None);
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        None
    );
    rig.release.notify_one();
    let rows = saved(&rig, "ride", |r| r[0].conclusion.is_some()).await;
    assert_eq!(
        rows[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    assert_eq!(rows[0].receipts.len(), 2);
}
#[tokio::test]
async fn stale_generation_and_impossible_future_times_do_not_become_receipt_evidence() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.service.note_control(ControlEvent::Indication {
        generation: 0,
        received_at_ms: u64::MAX,
        bytes: vec![0x80, 5, 1],
    });
    rig.service.note_control(ControlEvent::Indication {
        generation: 1,
        received_at_ms: u64::MAX,
        bytes: vec![0x80, 5, 1],
    });
    let rows = saved(&rig, "ride", |r| r.len() == 1 && r[0].conclusion.is_some()).await;
    assert!(rows[0].receipts.is_empty());
    assert_eq!(
        rows[0].conclusion.unwrap().result,
        ProcedureResult::Invalidated {
            reason: Fault::Interrupted
        }
    );
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        None
    );
}
#[tokio::test]
async fn duplicate_early_responses_are_bounded_and_omissions_are_explicit() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    for _ in 0..10 {
        rig.ack(5, 1);
    }
    let rows = saved(&rig, "ride", |r| {
        r.len() == 1 && r[0].omitted_receipts_at_least == Some(2)
    })
    .await;
    assert_eq!(rows[0].receipts.len(), 8);
    assert!(
        rows[0]
            .receipts
            .iter()
            .all(|r| r.bytes_prefix == [0x80, 5, 1])
    );
    assert_eq!(rows[0].conclusion, None);
    rig.release.notify_one();
    let rows = saved(&rig, "ride", |r| r[0].conclusion.is_some()).await;
    assert_eq!(
        rows[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    assert_eq!(rows[0].omitted_receipts_at_least, Some(2));
}
#[tokio::test]
async fn malformed_response_retains_a_bounded_prefix_and_original_length() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    let mut bytes = vec![0x80, 5, 1];
    bytes.resize(100, 0xaa);
    rig.service.note_control(ControlEvent::Indication {
        generation: 1,
        received_at_ms: rig.service.origin.elapsed_ms(),
        bytes,
    });
    let rows = saved(&rig, "ride", |r| r.len() == 1 && r[0].conclusion.is_some()).await;
    assert_eq!(rows[0].receipts.len(), 1);
    assert_eq!(rows[0].receipts[0].byte_length, 100);
    let mut expected = vec![0x80, 5, 1];
    expected.resize(16, 0xaa);
    assert_eq!(rows[0].receipts[0].bytes_prefix, expected);
    assert_eq!(
        rows[0].conclusion.unwrap().result,
        ProcedureResult::Invalidated {
            reason: Fault::InvalidResponse
        }
    );
}
#[tokio::test]
async fn pre_issue_response_is_retained_for_audit_but_cannot_confirm_the_next_power() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.ack(5, 1);
    let first = saved(&rig, "ride", |r| r.len() == 1 && r[0].conclusion.is_some()).await;
    let previous_receipt = first[0].receipts[0].received_ms;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    rig.service
        .trainer_command(1, Command::Power(184))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 184, 0]);
    rig.service.note_control(ControlEvent::Indication {
        generation: 1,
        received_at_ms: previous_receipt,
        bytes: vec![0x80, 5, 1],
    });
    rig.service
        .action(Action::Preference {
            metric: Metric::Power,
            source: None,
        })
        .await
        .unwrap();
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(Target::Power(183))
    );
    let pending = saved(&rig, "ride", |r| r.len() == 2 && r[1].receipts.len() == 1).await;
    assert_eq!(pending[1].command, TrainerCommand::Power { watts: 184 });
    assert!(pending[1].receipts[0].received_ms < pending[1].issued_at_ms);
    assert_eq!(pending[1].conclusion, None);
    rig.ack(5, 1);
    let confirmed = saved(&rig, "ride", |r| r[1].conclusion.is_some()).await;
    assert_eq!(
        confirmed[1].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    assert_eq!(confirmed[1].receipts.len(), 2);
}
