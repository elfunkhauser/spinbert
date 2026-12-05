use super::*;

#[tokio::test]
async fn resuming_the_ride_after_sleep_waits_for_a_durable_trainer_binding() {
    use crate::recording_service::PauseReason as RidePauseReason;
    use training_core::workout::PauseReason;

    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    rig.service.set_suspended(true);
    crate::test_support::eventually(|| {
        let workout = rig.service.workout_snapshot()?;
        (workout.state == ExecutionState::Paused(PauseReason::Sleep)).then_some(())
    })
    .await;
    rig.service.set_suspended(false);
    wait(&rig.service, |status| {
        status.pause_reason == Some(RidePauseReason::SystemSleep)
    })
    .await;
    assert!(rig.service.action(Action::Resume).await.is_err());

    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let source = SourceId {
        device_id: "synthetic-trainer".into(),
        channel: Channel::Ftms,
    };
    let at_ms = rig.service.origin.elapsed_ms();
    crate::test_support::connect(&rig.service, source.clone(), 2, at_ms);
    rig.service.note(SourceInput::Data {
        source,
        generation: 2,
        at_ms,
        measurement: Measurement::Ftms(training_core::ftms::IndoorBikeRecord {
            power: Some(training_core::ftms::PowerSample {
                watts: 100,
                received_at_ms: at_ms,
            }),
            ..Default::default()
        }),
    });
    wait(&rig.service, |status| {
        status
            .metrics
            .iter()
            .any(|metric| metric.metric == "power" && metric.value == Some(100.0))
    })
    .await;
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    assert_eq!(
        rig.service.action(Action::Resume).await.unwrap().state,
        "recording"
    );
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(PauseReason::Sleep)
    );
    assert!(link.calls.try_recv().is_err());
    drop(held);
    assert_eq!(link.next().await, vec![5, 150, 0]);
    link.ack(5);
    rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Running
    );
}

#[tokio::test]
async fn reconnect_resume_waits_for_durable_binding_and_retains_exact_plan_and_paused_progress() {
    let rig = running().await;
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    let before = rig.service.workout_snapshot().unwrap();
    assert!(matches!(before.state, ExecutionState::Paused(_)));
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    let mut resume = Box::pin(
        rig.service
            .workout_action(WorkoutAction::Resume(before.cursor.clone())),
    );
    assert!(futures::poll!(resume.as_mut()).is_pending());
    rig.service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert!(futures::poll!(resume.as_mut()).is_pending());
    assert!(
        link.calls.try_recv().is_err(),
        "no power while the binding is uncommitted"
    );
    assert_eq!(
        rig.service.workout_snapshot().unwrap().active_ms,
        before.active_ms
    );
    drop(held);
    let resumed = tokio::time::timeout(Duration::from_secs(4), resume)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.state, ExecutionState::Running);
    assert_eq!(resumed.active_ms, before.active_ms);
    assert_eq!(link.next().await, vec![5, 150, 0]);
    let database =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    let payload:String=database.query_row("SELECT payload FROM activity_events WHERE json_extract(payload,'$.kind')='workout_binding' ORDER BY sequence DESC LIMIT 1",[],|row|row.get(0)).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
        serde_json::json!({"version":1,"kind":"workout_binding","action":"prepared","executionId":"execution","deviceId":"synthetic-trainer","generation":"2"})
    );
    let original = rig
        .service
        .store
        .as_ref()
        .unwrap()
        .with_database(|db| db.workout_context("execution"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        original.erg_preview().unwrap().generation(),
        1,
        "the immutable original context is unchanged"
    );
    link.ack(5);
    rig.wait(|s| {
        s.snapshot.generation == 2
            && s.snapshot.acknowledged_target == Some(ControlTarget::Power(150))
    })
    .await;
    assert!(
        rig.service
            .workout_action(WorkoutAction::Resume(before.cursor))
            .await
            .is_err()
    );
    assert!(link.calls.try_recv().is_err());
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_060_000,
        })
        .await
        .unwrap();
    let backup = rig._directory.path().join("reconnect.sqlite");
    rig.service
        .store
        .as_ref()
        .unwrap()
        .backup(backup.clone())
        .await
        .unwrap();
    let restored = ActivityStore::open(rig._directory.path().join("restored.sqlite"))
        .await
        .unwrap();
    let candidate = restored.prepare_restore(backup.clone()).await.unwrap();
    restored.restore(candidate).await.unwrap();
    assert_eq!(
        restored.export_fit("ride".into()).await.unwrap().bytes,
        rig.service
            .store
            .as_ref()
            .unwrap()
            .export_fit("ride".into())
            .await
            .unwrap()
            .bytes
    );
    let backup_db = rusqlite::Connection::open(&backup).unwrap();
    backup_db
        .execute_batch("PRAGMA journal_mode=DELETE;")
        .unwrap();
    backup_db.execute("UPDATE activity_events SET payload=json_set(payload,'$.generation','1') WHERE json_extract(payload,'$.kind')='workout_binding'",[]).unwrap();
    drop(backup_db);
    assert!(
        restored.prepare_restore(backup).await.is_err(),
        "a backup cannot rebind to the original or an older generation"
    );
}

#[tokio::test]
async fn changed_device_or_command_grid_needs_another_preflight_and_never_replays() {
    for different_device in [false, true] {
        let rig = running().await;
        let mut caps = rig
            .service
            .control_snapshot()
            .unwrap()
            .capabilities
            .unwrap();
        if !different_device {
            caps.power_range.as_mut().unwrap().increment_watts = 5;
        }
        let mut link = Link::ready(
            &rig,
            2,
            if different_device {
                "other-trainer"
            } else {
                "synthetic-trainer"
            },
            caps,
        )
        .await;
        link.acquire(&rig).await;
        let cursor = rig.service.workout_snapshot().unwrap().cursor;
        assert!(
            rig.service
                .workout_action(WorkoutAction::Resume(cursor))
                .await
                .is_err()
        );
        assert!(link.calls.try_recv().is_err());
        assert!(matches!(
            rig.service.workout_snapshot().unwrap().state,
            ExecutionState::Paused(_)
        ));
        rig.service
            .action(Action::Finish {
                end_utc_ms: 1_700_000_060_000,
            })
            .await
            .unwrap();
        let database =
            rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
        assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.kind')='workout_binding'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
}

#[tokio::test]
async fn late_loss_of_an_old_workout_connection_cannot_stop_a_new_manual_connection() {
    let rig = running().await;
    let old_context = erg(&rig);
    let caps = rig
        .service
        .control_snapshot()
        .unwrap()
        .capabilities
        .unwrap();
    let mut link = Link::ready(&rig, 2, "synthetic-trainer", caps).await;
    link.acquire(&rig).await;
    rig.service
        .trainer_command(2, TrainerCommand::Power(200))
        .await
        .unwrap();
    assert_eq!(link.next().await, vec![5, 200, 0]);
    link.ack(5);
    rig.wait(|s| {
        s.snapshot.generation == 2
            && s.snapshot.acknowledged_target == Some(ControlTarget::Power(200))
    })
    .await;
    let (id, plan, mode, binding) = old_context.into_execution();
    let (execution, _) = Execution::start(
        plan,
        id,
        mode,
        Progress {
            now_ms: 0,
            sources: None,
            control_ready: true,
        },
    )
    .unwrap();
    let mut owner = Owner {
        phase: Phase::Active(Box::new(Run {
            execution,
            activity_id: "ride".into(),
            recording_start_active_ms: 0,
            binding,
            revision: rig.service.control_fence().revision().unwrap(),
            pending_power: None,
            test_block_power: None,
        })),
    };
    let mut capture = Capture::default();
    capture.start("ride".into(), 0).unwrap();
    capture.track_workout_distance(true);
    owner
        .update(&mut capture, &rig.service.input, 0, WorkoutIntent::Observe)
        .unwrap();
    assert_eq!(
        owner.snapshot().unwrap().state,
        ExecutionState::Paused(training_core::workout::PauseReason::ControlLoss)
    );
    let status = rig.service.control_state().unwrap();
    assert_eq!(
        status.snapshot.requested_target,
        Some(ControlTarget::Power(200))
    );
    assert_eq!(
        status.snapshot.acknowledged_target,
        Some(ControlTarget::Power(200))
    );
    assert!(status.snapshot.pending.is_none());
    assert!(status.snapshot.queued.is_none());
    assert!(!rig.service.control_fence().cleanup_pending());
    assert!(link.calls.try_recv().is_err());
}
