use super::*;
#[test]
fn sleep_and_storage_failures_do_not_consume_the_unknown_gap_and_stop_survives_bad_time() {
    for reason in [PauseReason::Sleep, PauseReason::StorageFailure] {
        let (mut engine, _) = start(vec![power("manual", EndCondition::Manual, 100)]);
        engine.update(progress(1000, None), WorkoutIntent::Observe);
        let paused = engine.update(progress(1000000, None), WorkoutIntent::Pause(reason));
        assert_eq!(paused.snapshot.active_ms, 1000);
        assert_eq!(paused.snapshot.state, ExecutionState::Paused(reason));
        assert_eq!(paused.demand, Some(Demand::ReleaseWorkoutControl));
        engine.update(
            progress(1000000, None),
            WorkoutIntent::Resume(&paused.snapshot.cursor),
        );
        let stopped = engine.update(progress(999999, None), WorkoutIntent::Stop);
        assert_eq!(stopped.rejected, Some(ExecutionError::ClockWentBackwards));
        assert_eq!(stopped.snapshot.state, ExecutionState::Stopped);
        assert_eq!(stopped.demand, Some(Demand::ReleaseWorkoutControl));
        assert!(
            stopped
                .facts
                .contains(&ExecutionFact::Stopped { at_ms: 1000000 })
        );
    }
}

#[test]
fn manual_mode_pauses_progress_and_invalid_overrides_do_not_change_the_prescription() {
    let (mut engine, initial) = start(vec![power("time", EndCondition::TimeMs(10000), 100)]);
    let invalid = engine.update(
        progress(1000, None),
        WorkoutIntent::OverridePower {
            cursor: &initial.snapshot.cursor,
            milliwatts: 5000001,
        },
    );
    assert_eq!(invalid.rejected, Some(ExecutionError::InvalidPower));
    assert_eq!(invalid.snapshot.override_milliwatts, None);
    assert_eq!(invalid.snapshot.cursor, initial.snapshot.cursor);
    assert_eq!(invalid.demand, None);
    let paused = engine.update(
        progress(1500, None),
        WorkoutIntent::Pause(PauseReason::ManualMode),
    );
    assert_eq!(paused.snapshot.active_ms, 1500);
    assert_eq!(paused.demand, Some(Demand::ReleaseWorkoutControl));
    assert_eq!(
        engine
            .update(progress(10000, None), WorkoutIntent::Observe)
            .snapshot
            .active_ms,
        1500
    );
    let resumed = engine.update(
        progress(10000, None),
        WorkoutIntent::Resume(&paused.snapshot.cursor),
    );
    assert_eq!(resumed.snapshot.state, ExecutionState::Running);
    assert_eq!(resumed.demand, Some(Demand::PowerMilliwatts(100000)));
    assert!(matches!(
        Execution::start(
            plan(vec![power("a", EndCondition::Manual, 100)]),
            String::new(),
            ExecutionMode::Guidance,
            progress(0, None)
        ),
        Err(ExecutionError::InvalidId)
    ));
    assert!(matches!(
        Execution::start(
            plan(vec![power("a", EndCondition::Manual, 100)]),
            "blocked".into(),
            ExecutionMode::Erg,
            Progress {
                now_ms: 0,
                sources: None,
                control_ready: false
            }
        ),
        Err(ExecutionError::ControlUnavailable)
    ));
}

#[test]
fn control_loss_while_already_paused_invalidates_the_old_resume_once() {
    let (mut engine, _) = start(vec![power("manual", EndCondition::Manual, 100)]);
    let user_pause = engine.update(
        progress(1000, None),
        WorkoutIntent::Pause(PauseReason::User),
    );
    let lost = engine.update(
        Progress {
            now_ms: 2000,
            sources: None,
            control_ready: false,
        },
        WorkoutIntent::Observe,
    );
    assert_eq!(
        lost.snapshot.state,
        ExecutionState::Paused(PauseReason::ControlLoss)
    );
    assert_ne!(lost.snapshot.cursor, user_pause.snapshot.cursor);
    let still_lost = engine.update(
        Progress {
            now_ms: 3000,
            sources: None,
            control_ready: false,
        },
        WorkoutIntent::Observe,
    );
    assert_eq!(still_lost.snapshot.cursor, lost.snapshot.cursor);
    let old_resume = engine.update(
        progress(4000, None),
        WorkoutIntent::Resume(&user_pause.snapshot.cursor),
    );
    assert_eq!(old_resume.rejected, Some(ExecutionError::StaleCursor));
    assert_eq!(
        old_resume.snapshot.state,
        ExecutionState::Paused(PauseReason::ControlLoss)
    );
    let deliberate = engine.update(
        progress(4000, None),
        WorkoutIntent::Resume(&lost.snapshot.cursor),
    );
    assert_eq!(deliberate.snapshot.state, ExecutionState::Running);
    assert_eq!(deliberate.snapshot.active_ms, 1000);
}

#[test]
fn resume_preflight_is_read_only_and_execution_reuses_its_cursor_and_readiness_rules() {
    let (mut execution, initial) = start(vec![power("manual", EndCondition::Manual, 150)]);
    let paused = execution.update(progress(250, None), WorkoutIntent::Pause(PauseReason::User));
    let before = execution.snapshot();
    assert_eq!(
        execution.can_resume(&initial.snapshot.cursor, &progress(500, None)),
        Err(ExecutionError::StaleCursor)
    );
    assert_eq!(
        execution.can_resume(
            &paused.snapshot.cursor,
            &Progress {
                now_ms: 500,
                sources: None,
                control_ready: false
            }
        ),
        Err(ExecutionError::ControlUnavailable)
    );
    assert_eq!(
        execution.can_resume(&paused.snapshot.cursor, &progress(500, None)),
        Ok(())
    );
    assert_eq!(execution.snapshot(), before);
    let resumed = execution.update(
        progress(500, None),
        WorkoutIntent::Resume(&paused.snapshot.cursor),
    );
    assert_eq!(resumed.snapshot.state, ExecutionState::Running);
    assert_eq!(resumed.snapshot.active_ms, 250);
    assert_eq!(
        execution.can_resume(&resumed.snapshot.cursor, &progress(500, None)),
        Err(ExecutionError::InvalidTransition)
    );
}
