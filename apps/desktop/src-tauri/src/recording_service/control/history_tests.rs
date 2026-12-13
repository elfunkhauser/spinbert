use super::dispatch_tests::Rig;
use super::*;
use crate::{
    recording_service::Action,
    storage::control_history::{ControlProcedure, NativeWrite, ProcedureOrigin, ProcedureResult},
    trainer_command::TrainerCommand,
};
use std::time::Duration;

pub(super) async fn saved(
    rig: &Rig,
    activity: &str,
    predicate: impl Fn(&[ControlProcedure]) -> bool,
) -> Vec<ControlProcedure> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let activity = activity.to_owned();
            let records = rig
                .service
                .store
                .as_ref()
                .unwrap()
                .with_database(move |db| db.control_procedures(&activity, 0))
                .await
                .unwrap();
            if predicate(&records) {
                return records;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("procedure history did not commit")
}
#[tokio::test]
async fn native_completion_and_ftms_confirmation_are_persisted_separately_on_the_actual_owner() {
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
    let records = saved(&rig, "ride", |r| {
        r.len() == 1 && matches!(r[0].native_write, Some(NativeWrite::Written { .. }))
    })
    .await;
    assert_eq!(records[0].command, TrainerCommand::Power { watts: 183 });
    assert_eq!(records[0].origin, ProcedureOrigin::Manual);
    assert_eq!(records[0].device_id, "synthetic-trainer");
    assert_eq!(records[0].conclusion, None);
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        None
    );
    rig.ack(5, 1);
    let records = saved(&rig, "ride", |r| r[0].conclusion.is_some()).await;
    assert_eq!(
        records[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    assert_eq!(records[0].generation, "1");
    assert_eq!(
        records[0].operation, "2",
        "idle Acquire is not fabricated as ride history"
    );
}
#[tokio::test]
async fn late_stop_keeps_its_original_ride_after_finish_and_a_second_start_and_blocks_early_deletion()
 {
    let mut rig = Rig::new(Some(8)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    rig.service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, [8, 1]);
    let finished = rig
        .service
        .action(Action::Finish { end_utc_ms: 2_000 })
        .await
        .unwrap();
    assert!(
        rig.service
            .action(Action::Delete {
                activity_id: "ride".into()
            })
            .await
            .unwrap_err()
            .contains("history")
    );
    rig.service
        .action(Action::Start {
            activity_id: "next".into(),
            start_utc_ms: 3_000,
        })
        .await
        .unwrap();
    rig.release.notify_one();
    rig.ack(8, 1);
    let records = saved(&rig, "ride", |r| r.len() == 1 && r[0].conclusion.is_some()).await;
    assert_eq!(records[0].command, TrainerCommand::Stop);
    assert_eq!(records[0].origin, ProcedureOrigin::Manual);
    assert_eq!(
        records[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    let store = rig.service.store.as_ref().unwrap();
    assert!(
        store
            .with_database(|db| db.control_procedures("next", 0))
            .await
            .unwrap()
            .is_empty()
    );
    let original = store.activity("ride".into()).await.unwrap();
    assert_eq!(original.ride.elapsed_ms.to_string(), finished.elapsed_ms);
    assert_eq!(original.ride.active_ms.to_string(), finished.active_ms);
    rig.service.await_control_history().await.unwrap();
    rig.service
        .action(Action::Delete {
            activity_id: "ride".into(),
        })
        .await
        .unwrap();
    assert!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap()
            .is_empty()
    );
}
#[tokio::test]
async fn coalesced_targets_do_not_invent_native_attempts_or_lose_the_actual_procedure() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    for watts in [183, 184, 185] {
        rig.service
            .trainer_command(1, Command::Power(watts))
            .await
            .unwrap();
        if watts == 183 {
            assert_eq!(rig.next().await, vec![5, 183, 0]);
        }
    }
    rig.release.notify_one();
    rig.ack(5, 1);
    assert_eq!(rig.next().await, vec![5, 185, 0]);
    rig.ack(5, 3);
    let records = saved(&rig, "ride", |r| r.len() == 2 && r[1].conclusion.is_some()).await;
    assert_eq!(
        records.iter().map(|r| r.command).collect::<Vec<_>>(),
        vec![
            TrainerCommand::Power { watts: 183 },
            TrainerCommand::Power { watts: 185 }
        ]
    );
    assert_eq!(
        records[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    assert_eq!(
        records[1].conclusion.unwrap().result,
        ProcedureResult::Rejected { code: 3 }
    );
    assert!(rig.calls.try_recv().is_err());
}
#[tokio::test]
async fn disconnect_during_write_persists_uncertainty_without_claiming_trainer_acceptance() {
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
    rig.service.revoke_control(1);
    let records = saved(&rig, "ride", |r| {
        r.len() == 1 && r[0].native_write.is_some() && r[0].conclusion.is_some()
    })
    .await;
    assert!(matches!(
        records[0].native_write,
        Some(NativeWrite::Unknown | NativeWrite::Ambiguous { .. })
    ));
    assert_eq!(
        records[0].conclusion.unwrap().result,
        ProcedureResult::Invalidated {
            reason: training_core::ftms::procedure::Fault::ControlLost
        }
    );
}
#[tokio::test]
async fn close_waits_for_metadata_even_after_stop_is_confirmed_and_ride_is_saved() {
    let mut rig = Rig::new(Some(8)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    let generation = rig.service.begin_exit().unwrap();
    rig.service
        .action(Action::Finish { end_utc_ms: 2_000 })
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    let service = rig.service.clone();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    rig.release.notify_one();
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(Command::Stop)))
        .await;
    service.await_control_stop(generation).await.unwrap();
    let pending = service.await_control_history();
    tokio::pin!(pending);
    assert!(futures::poll!(pending.as_mut()).is_pending());
    drop(held);
    pending.await.unwrap();
    assert_eq!(
        saved(&rig, "ride", |r| r.len() == 1 && r[0].conclusion.is_some()).await[0]
            .conclusion
            .unwrap()
            .result,
        ProcedureResult::Acknowledged
    );
}

#[tokio::test]
async fn restore_waits_for_late_history_and_its_recovery_copy_keeps_the_confirmed_stop() {
    let mut rig = Rig::new(Some(8)).await;
    let service = rig.service.clone();
    let store = service.store.as_ref().unwrap();
    let backup = rig._directory.path().join("empty.sqlite");
    store.backup(backup.clone()).await.unwrap();
    rig.acquire().await;
    crate::test_support::start(&service, "ride").await.unwrap();
    service.trainer_command(1, Command::Stop).await.unwrap();
    service
        .action(Action::Finish { end_utc_ms: 2_000 })
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    let held = store.hold_writer().await;
    let candidate = store.prepare_restore(backup).await.unwrap();
    let restore = service.restore(candidate);
    tokio::pin!(restore);
    assert!(futures::poll!(restore.as_mut()).is_pending());
    rig.release.notify_one();
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(Command::Stop)))
        .await;
    assert!(futures::poll!(restore.as_mut()).is_pending());
    drop(held);
    let recovery = tokio::time::timeout(Duration::from_secs(3), restore)
        .await
        .unwrap()
        .unwrap();
    assert!(
        store
            .with_database(|db| db.control_procedures("ride", 0))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.rides(0).await.unwrap().is_empty());
    let original = crate::storage::ActivityStore::open(recovery).await.unwrap();
    let records = original
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].conclusion.unwrap().result,
        ProcedureResult::Acknowledged
    );
    original.close().await.unwrap();
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn full_history_buffer_blocks_targets_but_reserves_cleanup_and_flushes_after_writer_release()
{
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    let service = rig.service.clone();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut accepted = 0;
    for watts in 150..230 {
        match service.trainer_command(1, Command::Power(watts)).await {
            Ok(_) => {
                accepted += 1;
                let [lo, hi] = watts.to_le_bytes();
                assert_eq!(rig.next().await, vec![5, lo, hi]);
                rig.ack(5, 1);
                rig.wait_for_power(watts).await;
            }
            Err(ControlError::Busy) => break,
            Err(other) => panic!("unexpected control error: {other:?}"),
        }
    }
    assert_eq!(accepted, 64);
    service.trainer_command(1, Command::Stop).await.unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(Command::Stop)))
        .await;
    service.trainer_command(1, Command::Stop).await.unwrap();
    assert!(
        rig.calls.try_recv().is_err(),
        "repeated cleanup must not overflow the reserved slot"
    );
    drop(held);
    // The actor polls completions for 65 serial writes. Allow the full backlog
    // to drain independently of the shorter shutdown timeout.
    tokio::time::timeout(Duration::from_secs(30), async {
        let mut poll = tokio::time::interval(Duration::from_millis(100));
        loop {
            if service.input.control.lock().unwrap().history.idle() {
                break;
            }
            poll.tick().await;
        }
    })
    .await
    .expect("full control history buffer did not drain after writer release");
    let store = service.store.as_ref().unwrap();
    let first = store
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    let second = store
        .with_database(|db| db.control_procedures("ride", 50))
        .await
        .unwrap();
    assert_eq!(first.len() + second.len(), 65);
    assert_eq!(second.last().unwrap().command, TrainerCommand::Stop);
    assert!(first.iter().chain(&second).all(|r| {
        r.conclusion
            .is_some_and(|c| c.result == ProcedureResult::Acknowledged)
    }));
}
