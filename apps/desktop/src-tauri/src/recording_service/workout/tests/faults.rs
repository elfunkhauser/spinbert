use super::*;

#[tokio::test(flavor = "current_thread")]
async fn a_stall_interrupts_the_ride_and_allows_a_new_start() {
    let (_directory, service) = service().await;
    service
        .start_workout(
            prepared("stalled-ride", "stalled-workout", ContextMode::Guidance),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();

    // Jump the capture clock past its buffer limit as if the actor had missed its ticks.
    service
        .input
        .test_stall_ms
        .store(10_100, std::sync::atomic::Ordering::Relaxed);
    let interrupted = wait(&service, |status| {
        status.state == "interrupted" && status.pending_events == 0 && status.pending_fragments == 0
    })
    .await;
    let workout = service.workout_snapshot();
    let next_ride = crate::test_support::start(&service, "next-ride")
        .await
        .unwrap();
    assert_eq!(next_ride.state, "recording");
    assert_eq!(next_ride.activity_id.as_deref(), Some("next-ride"));
    assert!(workout.is_none());
    assert!(
        interrupted
            .error
            .unwrap()
            .contains("ten-second/fragment/event buffer limit")
    );
}

#[tokio::test]
async fn a_busy_capture_commit_retries_without_pausing_erg() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    rig.service.await_control_history().await.unwrap();

    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    database.execute_batch("BEGIN IMMEDIATE").unwrap();
    wait(&rig.service, |status| {
        status
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Recording unsaved: Busy"))
    })
    .await;
    database.execute_batch("ROLLBACK").unwrap();

    wait(&rig.service, |status| {
        status.error.is_none() && status.persisted_through_ms != "0"
    })
    .await;
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Running
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn storage_failure_pauses_workout_and_preserves_confirmed_power() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    database.execute_batch("CREATE TRIGGER fail_capture BEFORE INSERT ON activity_samples BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let paused = crate::test_support::eventually(|| {
        rig.service
            .workout_snapshot()
            .filter(|s| matches!(s.state, ExecutionState::Paused(_)))
    })
    .await;
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(150))
    );
    assert_eq!(
        paused.state,
        ExecutionState::Paused(training_core::workout::PauseReason::StorageFailure)
    );
    assert!(
        rig.service
            .workout_action(WorkoutAction::Resume(paused.cursor))
            .await
            .is_err()
    );
    assert!(rig.calls.try_recv().is_err());
    database.execute_batch("DROP TRIGGER fail_capture").unwrap();
    let saved = rig
        .service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_005_000,
        })
        .await
        .unwrap();
    assert_eq!(saved.state, "completed");
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Stopped
    );
}

#[tokio::test]
async fn ftms_target_rejection_pauses_and_never_replays_until_explicit_workout_resume() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 2);
    let paused = crate::test_support::eventually(|| {
        rig.service
            .workout_snapshot()
            .filter(|s| matches!(s.state, ExecutionState::Paused(_)))
    })
    .await;
    assert_eq!(
        paused.state,
        ExecutionState::Paused(training_core::workout::PauseReason::ControlLoss)
    );
    assert_eq!(
        rig.service.action(Action::Pause).await.unwrap().state,
        "paused"
    );
    assert_eq!(
        rig.service.action(Action::Resume).await.unwrap().state,
        "recording"
    );
    assert_eq!(rig.service.workout_snapshot().unwrap().state, paused.state);
    assert!(matches!(
        rig.service.workout_status().unwrap().state,
        crate::workout_status::WorkoutRunState::Paused {
            requires_resume: true,
            ..
        }
    ));
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    let cursor = rig.service.workout_snapshot().unwrap().cursor;
    rig.service
        .workout_action(WorkoutAction::Resume(cursor))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
}

#[tokio::test]
async fn procedure_storage_failure_pauses_erg_but_keeps_cleanup_stop_available_and_does_not_auto_resume()
 {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    database.execute_batch("CREATE TRIGGER fail_history BEFORE INSERT ON control_procedures BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 1);
    let paused = crate::test_support::eventually(|| {
        rig.service
            .workout_snapshot()
            .filter(|s| matches!(s.state, ExecutionState::Paused(_)))
    })
    .await;
    assert_eq!(
        paused.state,
        ExecutionState::Paused(training_core::workout::PauseReason::StorageFailure)
    );
    assert!(rig.calls.try_recv().is_err());
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(150))
    );
    rig.service
        .trainer_command(1, TrainerCommand::Stop)
        .await
        .unwrap();
    assert_eq!(rig.next().await, [8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(TrainerCommand::Stop)))
        .await;
    assert!(rig.service.status().error.unwrap().contains("history"));
    assert_eq!(
        rig.service
            .trainer_command(1, TrainerCommand::Power(200))
            .await
            .unwrap_err(),
        ControlError::Busy
    );
    database
        .execute_batch("DROP TRIGGER fail_history;")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let rows = rig
                .service
                .store
                .as_ref()
                .unwrap()
                .with_database(|db| db.control_procedures("ride", 0))
                .await
                .unwrap();
            if rows.len() == 2 && rows.iter().all(|r| r.conclusion.is_some()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(training_core::workout::PauseReason::StorageFailure)
    );
    assert!(rig.calls.try_recv().is_err());
    let cursor = rig.service.workout_snapshot().unwrap().cursor;
    rig.service
        .workout_action(WorkoutAction::Resume(cursor))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
}
