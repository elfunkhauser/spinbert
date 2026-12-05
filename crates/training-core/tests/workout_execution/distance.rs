use super::*;
#[test]
fn distance_consumes_each_span_once_excludes_pause_and_does_not_credit_excess_to_the_next_step() {
    let (mut selector, id, initial) = source(speed(10.0, 0));
    let nodes = vec![
        power("first", EndCondition::DistanceMm(15000), 100),
        power("next", EndCondition::DistanceMm(10000), 200),
    ];
    let (mut engine, _) = Execution::start(
        plan(nodes),
        "distance".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let first = selector.tick(1000).unwrap();
    let observed = engine.update(progress(1000, Some(&first)), WorkoutIntent::Observe);
    assert_eq!(observed.snapshot.distance_mm, 10000);
    assert!(observed.snapshot.calculated_distance);
    assert_eq!(
        engine
            .update(progress(1000, Some(&first)), WorkoutIntent::Observe)
            .snapshot
            .distance_mm,
        10000
    );
    let paused = engine.update(
        progress(1000, Some(&first)),
        WorkoutIntent::Pause(PauseReason::User),
    );
    let outside = selector.tick(2000).unwrap();
    assert_eq!(
        engine
            .update(progress(2000, Some(&outside)), WorkoutIntent::Observe)
            .snapshot
            .distance_mm,
        10000
    );
    engine.update(
        progress(2000, Some(&outside)),
        WorkoutIntent::Resume(&paused.snapshot.cursor),
    );
    let fresh = selector.receive(&id, 1, 3000, &speed(10.0, 3000)).unwrap();
    let completed = engine.update(progress(3000, Some(&fresh)), WorkoutIntent::Observe);
    assert_eq!(completed.snapshot.ordinal, Some(1));
    assert_eq!(completed.snapshot.distance_mm, 0);
    assert_eq!(completed.demand, Some(Demand::PowerMilliwatts(200000)));
    assert!(completed.facts.iter().any(|fact| matches!(
        fact,
        ExecutionFact::Advanced {
            reason: BoundaryReason::Distance,
            covered_mm: 20000,
            calculated: true,
            ..
        }
    )));
    let next = selector.tick(4000).unwrap();
    assert_eq!(
        engine
            .update(progress(4000, Some(&next)), WorkoutIntent::Observe)
            .snapshot
            .state,
        ExecutionState::Completed { at_ms: 4000 }
    );
}
#[test]
fn distance_completed_as_speed_expires_keeps_the_timed_step_running() {
    let (mut selector, _, initial) = source(speed(10.0, 0));
    let (mut engine, _) = Execution::start(
        plan(vec![
            power("distance", EndCondition::DistanceMm(30000), 100),
            power("time", EndCondition::TimeMs(300000), 200),
        ]),
        "distance-to-time".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    for now_ms in [1000, 2000] {
        let selection = selector.tick(now_ms).unwrap();
        engine.update(progress(now_ms, Some(&selection)), WorkoutIntent::Observe);
    }
    let stale = selector.tick(3000).unwrap();
    let next = engine.update(progress(3000, Some(&stale)), WorkoutIntent::Observe);
    assert_eq!(next.snapshot.ordinal, Some(1));
    assert_eq!(next.snapshot.state, ExecutionState::Running);
    assert!(matches!(
        next.facts.as_slice(),
        [ExecutionFact::Advanced {
            reason: BoundaryReason::Distance,
            at_ms: 3000,
            covered_mm: 30000,
            ..
        }]
    ));
    assert_eq!(next.demand, Some(Demand::PowerMilliwatts(200000)));
}
#[test]
fn distance_loss_releases_erg_preserves_earned_distance_and_requires_explicit_fresh_resume() {
    let (mut selector, id, initial) = source(speed(10.0, 0));
    let (mut engine, _) = Execution::start(
        plan(vec![power(
            "distance",
            EndCondition::DistanceMm(100000),
            150,
        )]),
        "distance".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let first = selector.tick(1000).unwrap();
    engine.update(progress(1000, Some(&first)), WorkoutIntent::Observe);
    let stale = selector.tick(5000).unwrap();
    let blocked = engine.update(progress(5000, Some(&stale)), WorkoutIntent::Observe);
    assert_eq!(
        blocked.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(blocked.snapshot.distance_mm, 30000);
    assert_eq!(blocked.demand, Some(Demand::ReleaseWorkoutControl));
    assert_eq!(
        engine
            .update(
                progress(5000, Some(&stale)),
                WorkoutIntent::Resume(&blocked.snapshot.cursor)
            )
            .rejected,
        Some(ExecutionError::DistanceUnavailable)
    );
    let fresh = selector.receive(&id, 1, 5001, &speed(10.0, 5001)).unwrap();
    assert_eq!(
        engine
            .update(progress(5001, Some(&fresh)), WorkoutIntent::Observe)
            .snapshot
            .state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    let resumed = engine.update(
        progress(5001, Some(&fresh)),
        WorkoutIntent::Resume(&blocked.snapshot.cursor),
    );
    assert_eq!(resumed.demand, Some(Demand::PowerMilliwatts(150000)));
    let later = selector.tick(6001).unwrap();
    assert_eq!(
        engine
            .update(progress(6001, Some(&later)), WorkoutIntent::Observe)
            .snapshot
            .distance_mm,
        40000
    );
}
#[test]
fn timed_entry_splits_only_calculated_coverage_and_never_guesses_a_sparse_counter_portion() {
    for calculated in [true, false] {
        let (mut selector, id, initial) = source(if calculated {
            speed(10.0, 0)
        } else {
            reported(100.0, 0)
        });
        let (mut engine, _) = Execution::start(
            plan(vec![
                power("time", EndCondition::TimeMs(1000), 100),
                power("distance", EndCondition::DistanceMm(10000), 150),
            ]),
            "entry".into(),
            ExecutionMode::Erg,
            progress(0, Some(&initial)),
        )
        .unwrap();
        let selection = if calculated {
            selector.tick(2000).unwrap()
        } else {
            selector
                .receive(&id, 1, 2000, &reported(120.0, 2000))
                .unwrap()
        };
        let result = engine.update(progress(2000, Some(&selection)), WorkoutIntent::Observe);
        if calculated {
            assert_eq!(
                result.snapshot.state,
                ExecutionState::Completed { at_ms: 2000 }
            );
            assert!(result.facts.iter().any(|fact| matches!(
                fact,
                ExecutionFact::Advanced {
                    reason: BoundaryReason::Distance,
                    covered_mm: 10000,
                    ..
                }
            )));
        } else {
            assert_eq!(result.snapshot.state, ExecutionState::Running);
            assert_eq!(result.snapshot.ordinal, Some(1));
            assert_eq!(result.snapshot.distance_mm, 0);
            let next = selector
                .receive(&id, 1, 3000, &reported(130.0, 3000))
                .unwrap();
            assert_eq!(
                engine
                    .update(progress(3000, Some(&next)), WorkoutIntent::Observe)
                    .snapshot
                    .state,
                ExecutionState::Completed { at_ms: 3000 }
            );
        }
    }
}
#[test]
fn a_fresh_receipt_after_a_known_gap_does_not_automatically_bridge_or_resume_distance_time() {
    let (mut selector, id, initial) = source(speed(10.0, 0));
    let (mut engine, _) = Execution::start(
        plan(vec![power(
            "distance",
            EndCondition::DistanceMm(100000),
            150,
        )]),
        "gap".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let first = selector.tick(1000).unwrap();
    engine.update(progress(1000, Some(&first)), WorkoutIntent::Observe);
    let late = selector.receive(&id, 1, 5000, &speed(10.0, 5000)).unwrap();
    assert!(late.distance_input_window(5000).is_some());
    let blocked = engine.update(progress(5000, Some(&late)), WorkoutIntent::Observe);
    assert_eq!(
        blocked.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(blocked.snapshot.active_ms, 3000);
    assert_eq!(blocked.snapshot.step_elapsed_ms, 3000);
    assert_eq!(blocked.snapshot.distance_mm, 30000);
    assert!(blocked.facts.contains(&ExecutionFact::Paused {
        reason: PauseReason::DistanceUnavailable,
        at_ms: 3000
    }));
    assert_eq!(blocked.demand, Some(Demand::ReleaseWorkoutControl));
    let resumed = engine.update(
        progress(5000, Some(&late)),
        WorkoutIntent::Resume(&blocked.snapshot.cursor),
    );
    assert_eq!(resumed.snapshot.state, ExecutionState::Running);
    assert_eq!(resumed.snapshot.distance_mm, 30000);
    let next = selector.tick(6000).unwrap();
    let after = engine.update(progress(6000, Some(&next)), WorkoutIntent::Observe);
    assert_eq!(after.snapshot.active_ms, 4000);
    assert_eq!(after.snapshot.distance_mm, 40000);
}
#[test]
fn missing_input_before_a_delayed_distance_entry_cannot_be_replaced_by_a_later_fresh_sample() {
    let (mut selector, id, initial) = source(speed(10.0, 0));
    let nodes = vec![
        power("time", EndCondition::TimeMs(4000), 100),
        power("distance", EndCondition::DistanceMm(100000), 150),
    ];
    let (mut engine, _) = Execution::start(
        plan(nodes),
        "entry-gap".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let new = selector.receive(&id, 1, 5000, &speed(10.0, 5000)).unwrap();
    let result = engine.update(progress(5000, Some(&new)), WorkoutIntent::Observe);
    assert_eq!(result.snapshot.ordinal, Some(1));
    assert_eq!(
        result.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(result.snapshot.active_ms, 4000);
    assert_eq!(result.snapshot.step_elapsed_ms, 0);
    assert_eq!(result.snapshot.distance_mm, 0);
}
#[test]
fn a_source_gap_during_a_timed_step_does_not_block_a_later_distance_entry_with_usable_input() {
    let (mut selector, id, initial) = source(speed(10.0, 0));
    let nodes = vec![
        power("time", EndCondition::TimeMs(6000), 100),
        power("distance", EndCondition::DistanceMm(100000), 150),
    ];
    let (mut engine, _) = Execution::start(
        plan(nodes),
        "later-entry".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let at_five = selector.receive(&id, 1, 5000, &speed(10.0, 5000)).unwrap();
    assert_eq!(
        engine
            .update(progress(5000, Some(&at_five)), WorkoutIntent::Observe)
            .snapshot
            .ordinal,
        Some(0)
    );
    let at_seven = selector.tick(7000).unwrap();
    let result = engine.update(progress(7000, Some(&at_seven)), WorkoutIntent::Observe);
    assert_eq!(result.snapshot.state, ExecutionState::Running);
    assert_eq!(result.snapshot.ordinal, Some(1));
    assert_eq!(result.snapshot.active_ms, 7000);
    assert_eq!(result.snapshot.distance_mm, 10000);
}

#[test]
fn next_into_a_distance_step_without_input_releases_control_immediately() {
    let (mut engine, initial) = start(vec![
        power("manual", EndCondition::Manual, 150),
        power("distance", EndCondition::DistanceMm(1000), 200),
    ]);
    let next = engine.update(
        progress(1000, None),
        WorkoutIntent::Next(&initial.snapshot.cursor),
    );
    assert_eq!(next.rejected, None);
    assert_eq!(next.snapshot.ordinal, Some(1));
    assert_eq!(
        next.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(next.demand, Some(Demand::ReleaseWorkoutControl));
}

#[test]
fn skipping_a_blocked_distance_step_remains_paused_until_deliberate_resume() {
    let (mut engine, blocked) = start(vec![
        power("distance", EndCondition::DistanceMm(1000), 100),
        power("manual", EndCondition::Manual, 150),
    ]);
    assert_eq!(
        blocked.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(blocked.demand, Some(Demand::ReleaseWorkoutControl));
    let skipped = engine.update(
        progress(1000, None),
        WorkoutIntent::Next(&blocked.snapshot.cursor),
    );
    assert_eq!(skipped.snapshot.ordinal, Some(1));
    assert_eq!(
        skipped.snapshot.state,
        ExecutionState::Paused(PauseReason::DistanceUnavailable)
    );
    assert_eq!(skipped.demand, None);
    let resumed = engine.update(
        progress(1000, None),
        WorkoutIntent::Resume(&skipped.snapshot.cursor),
    );
    assert_eq!(resumed.snapshot.state, ExecutionState::Running);
    assert_eq!(resumed.demand, Some(Demand::PowerMilliwatts(150000)));
    assert_eq!(resumed.snapshot.active_ms, 0);
}
#[test]
fn a_future_coverage_frame_suspends_without_advancing_or_actuating() {
    let (mut selector, _, initial) = source(speed(10.0, 0));
    let (mut engine, _) = Execution::start(
        plan(vec![power(
            "distance",
            EndCondition::DistanceMm(100000),
            100,
        )]),
        "future".into(),
        ExecutionMode::Erg,
        progress(0, Some(&initial)),
    )
    .unwrap();
    let future = selector.tick(2000).unwrap();
    let invalid = engine.update(progress(1000, Some(&future)), WorkoutIntent::Observe);
    assert_eq!(invalid.rejected, Some(ExecutionError::InvalidCoverage));
    assert_eq!(
        invalid.snapshot.state,
        ExecutionState::Paused(PauseReason::InputFailure)
    );
    assert_eq!(invalid.snapshot.active_ms, 0);
    assert_eq!(invalid.snapshot.distance_mm, 0);
    assert_eq!(invalid.demand, Some(Demand::ReleaseWorkoutControl));
}

#[test]
fn capture_hands_every_canonical_distance_span_to_execution_once_after_delayed_observation() {
    use training_core::capture::Capture;
    let mut capture = Capture::default();
    let id = SourceId {
        device_id: "synthetic".into(),
        channel: Channel::Ftms,
    };
    capture.connect_source(id.clone(), 1, 0).unwrap();
    capture.start("ride".into(), 0).unwrap();
    capture.receive(&id, 1, 0, &speed(10.0, 0)).unwrap();
    assert!(capture.workout_progress().is_none());
    capture.track_workout_distance(true);
    let initial = capture.workout_progress().unwrap();
    let (mut execution, _) = Execution::start(
        plan(vec![power(
            "distance",
            EndCondition::DistanceMm(100000),
            150,
        )]),
        "execution".into(),
        ExecutionMode::Guidance,
        progress(0, Some(&initial)),
    )
    .unwrap();
    capture.advance(2500).unwrap();
    let selected = capture.workout_progress().unwrap();
    assert_eq!(
        selected
            .distance_coverage
            .iter()
            .map(|span| span.millimeters())
            .sum::<u64>(),
        25000
    );
    assert_eq!(selected.distance_coverage.len(), 3);
    let change = execution.update(progress(2500, Some(&selected)), WorkoutIntent::Observe);
    assert_eq!(change.snapshot.distance_mm, 25000);
    assert!(change.snapshot.calculated_distance);
    let drained = capture.workout_progress().unwrap();
    assert!(drained.distance_coverage.is_empty());
    assert_eq!(
        execution
            .update(progress(2500, Some(&drained)), WorkoutIntent::Observe)
            .snapshot
            .distance_mm,
        25000
    );
    capture.track_workout_distance(false);
    assert!(capture.workout_progress().is_none());
}
