use super::dispatch_tests::Rig;
use super::*;
use crate::recording_service::Action;
use training_core::ftms::targets::Target;

#[tokio::test]
async fn ride_lifecycle_preserves_confirmed_power_and_writes_nothing() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(100))
        .await
        .unwrap();
    assert_eq!(rig.next().await, [5, 100, 0]);
    rig.ack(5, 1);
    let before = rig.wait_for_power(100).await;
    for (action, expected_state) in [
        (
            Action::Start {
                activity_id: "ride".into(),
                start_utc_ms: 1000,
            },
            "recording",
        ),
        (Action::Pause, "paused"),
        (Action::Resume, "recording"),
        (Action::Finish { end_utc_ms: 2000 }, "completed"),
    ] {
        assert_eq!(
            rig.service.action(action).await.unwrap().state,
            expected_state
        );
        let after = rig.service.control_state().unwrap();
        assert_eq!(after.snapshot.state, State::Owned);
        assert_eq!(after.snapshot.requested_target, Some(Target::Power(100)));
        assert_eq!(after.snapshot.acknowledged_target, Some(Target::Power(100)));
        assert_eq!(after.edit_revision, before.edit_revision);
        assert!(after.snapshot.queued.is_none() && after.snapshot.pending.is_none());
        assert!(rig.calls.try_recv().is_err());
    }
    let rides = rig.service.store.as_ref().unwrap().rides(0).await.unwrap();
    assert_eq!(rides.len(), 1);
    assert_eq!(rides[0].state, "completed");
}

#[tokio::test]
async fn finishing_waits_for_a_held_database_without_requesting_trainer_cleanup() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "ride")
        .await
        .unwrap();
    let service = rig.service.clone();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut finish = std::pin::pin!(service.action(Action::Finish { end_utc_ms: 2000 }));
    assert!(futures::poll!(finish.as_mut()).is_pending());
    crate::test_support::eventually(|| (service.status().state == "finishing").then_some(())).await;
    assert_eq!(
        service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Busy
    );
    assert!(futures::poll!(finish.as_mut()).is_pending());
    assert!(rig.calls.try_recv().is_err());
    drop(held);
    assert_eq!(finish.await.unwrap().state, "completed");
}

#[tokio::test]
async fn read_only_recording_lifecycle_never_acquires_or_writes_to_trainer() {
    let mut rig = Rig::new(None).await;
    crate::test_support::start(&rig.service, "read-only")
        .await
        .unwrap();
    assert_eq!(
        rig.service.action(Action::Pause).await.unwrap().state,
        "paused"
    );
    assert_eq!(
        rig.service.control_snapshot().unwrap().state,
        State::Unowned
    );
    assert!(!rig.service.control_fence().cleanup_pending());
    assert_eq!(
        rig.service.action(Action::Resume).await.unwrap().state,
        "recording"
    );
    assert_eq!(
        rig.service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .unwrap()
            .state,
        "completed"
    );
    assert_eq!(
        rig.service.control_snapshot().unwrap().state,
        State::Unowned
    );
    assert!(rig.calls.try_recv().is_err());
}

async fn changed_backup(
    service: &crate::recording_service::RecordingService,
) -> crate::storage::backup::RestoreCandidate {
    use training_core::revolutions::WheelCircumference;
    let directory = tempfile::tempdir().unwrap();
    let backup = directory.path().join("backup.sqlite");
    let store = service.store.as_ref().unwrap();
    store
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2100).unwrap()),
        )
        .await
        .unwrap();
    store.backup(backup.clone()).await.unwrap();
    store
        .set_circumference(
            "wheel".into(),
            Some(WheelCircumference::from_mm(2200).unwrap()),
        )
        .await
        .unwrap();
    store.prepare_restore(backup).await.unwrap()
}

#[tokio::test]
async fn restore_waits_for_both_stop_acknowledgements_without_blocking_live_data() {
    use crate::recording_service::Metric;
    let mut rig = Rig::new(Some(8)).await;
    let service = rig.service.clone();
    let candidate = changed_backup(&service).await;
    let store = service.store.as_ref().unwrap();
    rig.acquire().await;
    let mut restore = Box::pin(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2200
    );
    crate::test_support::send_heart_rate(
        &service,
        "synthetic-hr",
        service.origin.elapsed_ms(),
        123,
    );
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
        Some(123.0)
    );
    assert!(
        crate::test_support::start(&service, "blocked-start")
            .await
            .unwrap_err()
            .contains("restore is still pending")
    );
    assert_eq!(
        service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Unavailable
    );
    assert!(futures::poll!(restore.as_mut()).is_pending());
    rig.release.notify_one();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), restore)
            .await
            .unwrap()
            .unwrap()
            .exists()
    );
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2100
    );
    assert!(!rig.writer.is_live());
    assert!(rig.calls.try_recv().is_err());
}

async fn assert_restore_rejected(
    service: &crate::recording_service::RecordingService,
    restore: impl Future<Output = Result<std::path::PathBuf, String>>,
) {
    let error = tokio::time::timeout(std::time::Duration::from_secs(2), restore)
        .await
        .unwrap()
        .unwrap_err();
    assert!(error.contains("No data was replaced"));
    assert_eq!(
        service
            .store
            .as_ref()
            .unwrap()
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2200
    );
}

#[tokio::test]
async fn rejected_restore_stop_retains_data_and_keeps_targets_closed() {
    let mut rig = Rig::new(None).await;
    let service = rig.service.clone();
    let candidate = changed_backup(&service).await;
    rig.acquire().await;
    let mut restore = Box::pin(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 4);
    assert_restore_rejected(&service, restore).await;
    assert!(service.control_fence().cleanup_pending());
    assert_eq!(
        service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Busy
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn cancelled_restore_releases_candidate_but_does_not_rearm_pending_cleanup() {
    let mut rig = Rig::new(Some(8)).await;
    let service = rig.service.clone();
    let candidate = changed_backup(&service).await;
    let directory = tempfile::tempdir().unwrap();
    rig.acquire().await;
    let mut restore = Box::pin(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(rig.next().await, vec![8, 1]);
    drop(restore);
    let store = service.store.as_ref().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match store
                .backup(directory.path().join("after-cancel.sqlite"))
                .await
            {
                Ok(()) => break,
                Err(crate::storage::StoreError::Busy) => {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await
                }
                Err(error) => panic!("unexpected backup failure: {error:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2200
    );
    assert!(service.control_fence().cleanup_pending());
    rig.release.notify_one();
    rig.ack(8, 1);
    rig.wait(|s| s.snapshot.pending.is_none() && !s.snapshot.stop_required)
        .await;
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn sleep_revocation_cancels_restore_before_database_replacement() {
    let mut rig = Rig::new(Some(8)).await;
    let service = rig.service.clone();
    let candidate = changed_backup(&service).await;
    rig.acquire().await;
    let mut restore = Box::pin(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(rig.next().await, vec![8, 1]);
    service.control_fence().system_sleep(true);
    assert_restore_rejected(&service, restore).await;
    service.control_fence().system_sleep(false);
    assert!(!rig.writer.is_live());
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn new_readiness_cancels_restore_without_replacing_saved_data() {
    let mut rig = Rig::new(Some(8)).await;
    let service = rig.service.clone();
    let candidate = changed_backup(&service).await;
    rig.acquire().await;
    let mut restore = Box::pin(service.restore(candidate));
    assert!(futures::poll!(restore.as_mut()).is_pending());
    assert_eq!(rig.next().await, vec![8, 1]);
    let (ready, writer, calls) = super::tests::ready_with_fence(2, service.control_fence());
    service.note_control(ready);
    assert_restore_rejected(&service, restore).await;
    assert!(!writer.is_live());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(service.control_snapshot().unwrap().generation, 1);
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn exit_waits_for_ftms_stop_confirmation_after_storage_has_completed() {
    let mut rig = Rig::new(Some(8)).await;
    rig.acquire().await;
    crate::test_support::start(&rig.service, "exit-ride")
        .await
        .unwrap();
    let generation = rig.service.begin_exit().unwrap();
    assert_eq!(
        rig.service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .unwrap()
            .state,
        "completed"
    );
    assert_eq!(rig.next().await, vec![8, 1]);
    let service = rig.service.clone();
    let mut stopped = std::pin::pin!(service.await_control_stop(generation));
    assert!(futures::poll!(stopped.as_mut()).is_pending());
    assert_eq!(
        service
            .trainer_command(1, Command::Power(200))
            .await
            .unwrap_err(),
        ControlError::Busy
    );
    assert!(
        service
            .action(Action::Start {
                activity_id: "too-early".into(),
                start_utc_ms: 3000
            })
            .await
            .unwrap_err()
            .contains("closing")
    );
    rig.release.notify_one();
    rig.wait(|s| s.snapshot.pending.is_some()).await;
    assert!(futures::poll!(stopped.as_mut()).is_pending());
    rig.ack(8, 1);
    stopped.await.unwrap();
    assert!(!service.control_snapshot().unwrap().stop_required);
    assert_eq!(service.status().state, "completed");
    assert!(rig.calls.try_recv().is_err());
    service.cancel_exit();
    assert_eq!(service.status().state, "completed");
    assert!(rig.calls.try_recv().is_err());
    service
        .trainer_command(1, Command::Power(200))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 200, 0]);
}

#[tokio::test]
async fn exit_never_treats_rejected_or_disconnected_cleanup_as_confirmed_stop() {
    for disconnect in [false, true] {
        let mut rig = Rig::new(None).await;
        rig.acquire().await;
        let generation = rig.service.begin_exit().unwrap();
        rig.service
            .action(Action::Finish { end_utc_ms: 2000 })
            .await
            .unwrap();
        assert_eq!(rig.next().await, vec![8, 1]);
        if disconnect {
            rig.service.revoke_control(generation);
            rig.wait(|s| s.snapshot.state == State::Disconnected).await;
        } else {
            rig.ack(8, 4);
            rig.wait(|s| matches!(s.outcome, Some(Outcome::Rejected { .. })))
                .await;
        }
        assert!(rig.service.await_control_stop(generation).await.is_err());
        assert_eq!(rig.service.unconfirmed_stop_generation(), Some(1));
        assert!(rig.service.control_snapshot().unwrap().stop_required);
        assert!(!rig.service.input.control.lock().unwrap().quiescent());
        assert!(rig.calls.try_recv().is_err());
    }
}

#[tokio::test]
async fn exit_admission_cancels_queued_work_and_does_not_acquire_a_read_only_trainer() {
    let mut rig = Rig::new(None).await;
    let service = rig.service.clone();
    let mut acquire = std::pin::pin!(service.trainer_command(1, Command::Acquire));
    assert!(futures::poll!(acquire.as_mut()).is_pending());
    let mut start = std::pin::pin!(crate::test_support::start(&service, "queued"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    let generation = service.begin_exit().unwrap();
    assert!(acquire.await.is_err());
    assert!(start.await.unwrap_err().contains("closing"));
    service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    service.await_control_stop(generation).await.unwrap();
    assert!(rig.calls.try_recv().is_err());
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
    service.cancel_exit();
    assert_eq!(service.status().state, "idle");
    rig.acquire().await;
}

#[tokio::test]
async fn a_new_link_cannot_erase_unconfirmed_cleanup_during_exit() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let generation = rig.service.begin_exit().unwrap();
    let (ready, writer, calls) = super::tests::ready_with_fence(2, rig.service.control_fence());
    rig.service.note_control(ready);
    rig.service
        .action(Action::Finish { end_utc_ms: 2000 })
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    assert!(!writer.is_live());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        rig.service.control_snapshot().unwrap().generation,
        generation
    );
    rig.ack(8, 1);
    rig.service.await_control_stop(generation).await.unwrap();
}
