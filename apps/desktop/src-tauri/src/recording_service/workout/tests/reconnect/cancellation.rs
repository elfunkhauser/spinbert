use super::*;

#[tokio::test]
async fn stop_cancels_pending_reconnect_resume_while_storage_remains_blocked() {
    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let cursor = rig.service.workout_snapshot().unwrap().cursor;
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    let mut resume = Box::pin(rig.service.workout_action(WorkoutAction::Resume(cursor)));
    assert!(futures::poll!(resume.as_mut()).is_pending());
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    rig.service
        .trainer_command(2, TrainerCommand::Stop)
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), resume)
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(link.next().await, vec![8, 1]);
    link.ack(8);
    rig.wait(|s| {
        s.snapshot.generation == 2 && s.outcome == Some(Outcome::Acknowledged(TrainerCommand::Stop))
    })
    .await;
    drop(held);
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_060_000,
        })
        .await
        .unwrap();
    assert!(link.calls.try_recv().is_err());
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.fact.action')='resumed'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}

#[tokio::test]
async fn disconnect_after_resume_preparation_invalidates_it_before_storage_acknowledgement() {
    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    let mut resume = Box::pin(rig.service.workout_action(WorkoutAction::Resume(
        rig.service.workout_snapshot().unwrap().cursor,
    )));
    assert!(futures::poll!(resume.as_mut()).is_pending());
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    rig.service.revoke_control(2);
    assert!(!link.writer.is_live());
    assert!(
        tokio::time::timeout(Duration::from_secs(2), resume)
            .await
            .unwrap()
            .is_err()
    );
    drop(held);
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_060_000,
        })
        .await
        .unwrap();
    assert!(link.calls.try_recv().is_err());
}

#[tokio::test]
async fn a_dropped_resume_caller_cannot_activate_and_a_fresh_attempt_can_reuse_the_same_connection()
{
    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let cursor = rig.service.workout_snapshot().unwrap().cursor;
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    let mut resume = Box::pin(
        rig.service
            .workout_action(WorkoutAction::Resume(cursor.clone())),
    );
    assert!(futures::poll!(resume.as_mut()).is_pending());
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    drop(resume);
    // Let the actor observe disposal before the writer can acknowledge the proposal.
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    drop(held);
    wait(&rig.service, |s| {
        s.pending_events == 0 && s.persisted_through_ms != "0"
    })
    .await;
    assert!(matches!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(_)
    ));
    assert!(link.calls.try_recv().is_err());
    assert_eq!(rig.service.workout_snapshot().unwrap().cursor, cursor);
    let resumed = rig
        .service
        .workout_action(WorkoutAction::Resume(cursor))
        .await
        .unwrap();
    assert_eq!(resumed.state, ExecutionState::Running);
    assert_eq!(link.next().await, vec![5, 150, 0]);
    link.ack(5);
    rig.wait(|s| {
        s.snapshot.generation == 2
            && s.snapshot.acknowledged_target == Some(ControlTarget::Power(150))
    })
    .await;
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_060_000,
        })
        .await
        .unwrap();
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.kind')='workout_binding'",[],|row|row.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.fact.action')='resumed'",[],|row|row.get::<_,i64>(0)).unwrap(),1);
    let backup = rig._directory.path().join("binding-order.sqlite");
    rig.service
        .store
        .as_ref()
        .unwrap()
        .backup(backup.clone())
        .await
        .unwrap();
    let backup_db = rusqlite::Connection::open(&backup).unwrap();
    backup_db.execute_batch("PRAGMA journal_mode=DELETE; UPDATE activity_events SET payload=json_set(payload,'$.generation','3') WHERE sequence=(SELECT min(sequence) FROM activity_events WHERE json_extract(payload,'$.kind')='workout_binding');").unwrap();
    drop(backup_db);
    assert!(
        rig.service
            .store
            .as_ref()
            .unwrap()
            .prepare_restore(backup)
            .await
            .is_err(),
        "prepared connection generations cannot regress within an execution"
    );
}

#[tokio::test]
async fn failed_binding_transaction_never_resumes_or_sends_power() {
    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    database.execute_batch("CREATE TRIGGER fail_binding BEFORE INSERT ON activity_events WHEN json_extract(NEW.payload,'$.kind')='workout_binding' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let cursor = rig.service.workout_snapshot().unwrap().cursor;
    let result = tokio::time::timeout(
        Duration::from_secs(4),
        rig.service.workout_action(WorkoutAction::Resume(cursor)),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(matches!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(_)
    ));
    assert!(link.calls.try_recv().is_err());
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.kind')='workout_binding'",[],|row|row.get::<_,i64>(0)).unwrap(),0);
    database.execute_batch("DROP TRIGGER fail_binding").unwrap();
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_060_000,
        })
        .await
        .unwrap();
}
