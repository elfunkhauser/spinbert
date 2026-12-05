mod common;

use common::constant as step;
use training_core::{
    activity::Quality,
    ftms::{IndoorBikeRecord, MetricSample},
    recording::{Recording, RecordingState},
    sources::{Channel, Measurement, SelectionUpdate, SourceId, SourceSelector},
    workout::*,
};

fn power(id: &str, end: EndCondition, watts: u32) -> NodeDraft {
    step(id, end, common::power(watts))
}
fn plan(nodes: Vec<NodeDraft>) -> ResolvedWorkout {
    Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "original-plan".into(),
            name: "Original execution sample".into(),
            sport: Sport::Cycling,
        },
        nodes,
    })
    .unwrap()
    .resolve(
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: "athlete-r1".into(),
            effective_utc_ms: 0,
            ftp_watts: Some(240),
            body_weight_kg: None,
            maximum_heart_rate_bpm: Some(190),
            power_zones: vec![],
            heart_rate_zones: vec![],
        })
        .unwrap(),
        0,
        vec![],
    )
    .unwrap()
}
fn progress(now_ms: u64, sources: Option<&SelectionUpdate>) -> Progress<'_> {
    Progress {
        now_ms,
        sources,
        control_ready: true,
    }
}
fn start(nodes: Vec<NodeDraft>) -> (Execution, ExecutionChange) {
    Execution::start(
        plan(nodes),
        "execution-1".into(),
        ExecutionMode::Erg,
        progress(0, None),
    )
    .unwrap()
}
fn speed(value: f64, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        speed: Some(MetricSample {
            value,
            received_at_ms: at,
            quality: Quality::Estimated,
        }),
        ..Default::default()
    })
}
fn reported(value: f64, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        distance: Some(MetricSample {
            value,
            received_at_ms: at,
            quality: Quality::Measured,
        }),
        ..Default::default()
    })
}
fn source(measurement: Measurement) -> (SourceSelector, SourceId, SelectionUpdate) {
    let mut selector = SourceSelector::default();
    let id = SourceId {
        device_id: "synthetic".into(),
        channel: Channel::Ftms,
    };
    selector.connect(id.clone(), 1, 0).unwrap();
    selector.set_active(true, 0).unwrap();
    let initial = selector.receive(&id, 1, 0, &measurement).unwrap();
    (selector, id, initial)
}
#[test]
fn exact_boundaries_reject_stale_next_and_completion_leaves_recording_independent() {
    let (mut engine, initial) = start(vec![
        power("a", EndCondition::TimeMs(1000), 100),
        power("b", EndCondition::TimeMs(2000), 200),
        power("zero", EndCondition::TimeMs(1000), 0),
    ]);
    assert_eq!(initial.demand, Some(Demand::PowerMilliwatts(100000)));
    let before = engine.update(progress(999, None), WorkoutIntent::Observe);
    assert_eq!(before.snapshot.ordinal, Some(0));
    assert_eq!(before.snapshot.cursor, initial.snapshot.cursor);
    assert_eq!(before.demand, None);
    let boundary = engine.update(
        progress(1000, None),
        WorkoutIntent::Next(&initial.snapshot.cursor),
    );
    assert_eq!(boundary.snapshot.ordinal, Some(1));
    assert_eq!(boundary.snapshot.step_elapsed_ms, 0);
    assert_eq!(boundary.rejected, Some(ExecutionError::StaleCursor));
    assert_eq!(boundary.demand, Some(Demand::PowerMilliwatts(200000)));
    assert_eq!(
        engine
            .update(progress(3000, None), WorkoutIntent::Observe)
            .demand,
        Some(Demand::PowerMilliwatts(0))
    );
    let completed = engine.update(progress(5000, None), WorkoutIntent::Observe);
    assert_eq!(
        completed.snapshot.state,
        ExecutionState::Completed { at_ms: 4000 }
    );
    assert_eq!(completed.snapshot.active_ms, 4000);
    assert_eq!(completed.snapshot.ordinal, None);
    assert_eq!(completed.demand, Some(Demand::ReleaseWorkoutControl));
    assert!(matches!(
        completed.facts.last(),
        Some(ExecutionFact::Completed {
            at_ms: 4000,
            observed_at_ms: 5000
        })
    ));
    let later = engine.update(progress(10000, None), WorkoutIntent::Observe);
    assert!(later.facts.is_empty());
    assert_eq!(later.demand, None);
    assert_eq!(later.snapshot.active_ms, 4000);
    let mut recording = Recording::default();
    recording.start("activity".into(), 0).unwrap();
    recording.tick(10000).unwrap();
    assert_eq!(recording.snapshot().state, RecordingState::Recording);
    assert_eq!(recording.snapshot().active_ms, 10000);
}
#[test]
fn explicit_cleanup_at_the_final_boundary_still_releases_workout_control() {
    for intent in [WorkoutIntent::Pause(PauseReason::User), WorkoutIntent::Stop] {
        let (mut engine, _) = start(vec![power("a", EndCondition::TimeMs(1000), 150)]);
        let change = engine.update(progress(1000, None), intent);
        assert_eq!(
            change.snapshot.state,
            ExecutionState::Completed { at_ms: 1000 }
        );
        assert_eq!(change.demand, Some(Demand::ReleaseWorkoutControl));
    }
}
#[test]
fn pause_freezes_time_resume_is_explicit_and_old_resume_cannot_open_a_new_pause() {
    let (mut engine, _) = start(vec![
        power("a", EndCondition::TimeMs(1000), 100),
        power("b", EndCondition::Manual, 200),
    ]);
    let paused = engine.update(progress(500, None), WorkoutIntent::Pause(PauseReason::User));
    assert_eq!(paused.snapshot.active_ms, 500);
    assert_eq!(paused.demand, Some(Demand::ReleaseWorkoutControl));
    let waiting = engine.update(progress(10000, None), WorkoutIntent::Observe);
    assert_eq!(waiting.snapshot.step_elapsed_ms, 500);
    assert_eq!(waiting.snapshot.cursor, paused.snapshot.cursor);
    assert_eq!(waiting.demand, None);
    let resumed = engine.update(
        progress(10000, None),
        WorkoutIntent::Resume(&paused.snapshot.cursor),
    );
    assert_eq!(resumed.snapshot.state, ExecutionState::Running);
    assert_eq!(resumed.demand, Some(Demand::PowerMilliwatts(100000)));
    assert_eq!(
        engine
            .update(progress(10500, None), WorkoutIntent::Observe)
            .snapshot
            .ordinal,
        Some(1)
    );
    let new_pause = engine.update(
        progress(11000, None),
        WorkoutIntent::Pause(PauseReason::Recording),
    );
    assert_eq!(new_pause.snapshot.active_ms, 1500);
    let stale = engine.update(
        progress(12000, None),
        WorkoutIntent::Resume(&paused.snapshot.cursor),
    );
    assert_eq!(stale.rejected, Some(ExecutionError::StaleCursor));
    assert_eq!(
        stale.snapshot.state,
        ExecutionState::Paused(PauseReason::Recording)
    );
}
#[test]
fn manual_advance_is_occurrence_scoped_and_foreign_execution_tokens_are_rejected() {
    let nodes = vec![
        power("a", EndCondition::Manual, 100),
        power("b", EndCondition::Manual, 200),
    ];
    let (mut engine, initial) = start(nodes.clone());
    let (_, foreign) = Execution::start(
        plan(nodes),
        "execution-other".into(),
        ExecutionMode::Erg,
        progress(0, None),
    )
    .unwrap();
    assert_eq!(
        engine
            .update(
                progress(0, None),
                WorkoutIntent::Next(&foreign.snapshot.cursor)
            )
            .rejected,
        Some(ExecutionError::StaleCursor)
    );
    let next = engine.update(
        progress(10000, None),
        WorkoutIntent::Next(&initial.snapshot.cursor),
    );
    assert_eq!(next.snapshot.ordinal, Some(1));
    assert_eq!(next.snapshot.step_elapsed_ms, 0);
    assert_eq!(next.demand, Some(Demand::PowerMilliwatts(200000)));
    let duplicate = engine.update(
        progress(10000, None),
        WorkoutIntent::Next(&initial.snapshot.cursor),
    );
    assert_eq!(duplicate.rejected, Some(ExecutionError::StaleCursor));
    assert_eq!(duplicate.snapshot.ordinal, Some(1));
    assert_eq!(duplicate.demand, None);
}
#[test]
fn manual_watts_keep_time_running_expire_at_the_next_occurrence_and_never_rearm_after_loss() {
    let (mut engine, initial) = start(vec![
        power("a", EndCondition::TimeMs(1000), 100),
        power("b", EndCondition::Manual, 200),
    ]);
    let override_change = engine.update(
        progress(500, None),
        WorkoutIntent::OverridePower {
            cursor: &initial.snapshot.cursor,
            milliwatts: 185000,
        },
    );
    assert_eq!(override_change.snapshot.active_ms, 500);
    assert_eq!(
        override_change.demand,
        Some(Demand::PowerMilliwatts(185000))
    );
    assert_eq!(
        engine
            .update(progress(999, None), WorkoutIntent::Observe)
            .demand,
        None
    );
    let next = engine.update(progress(1000, None), WorkoutIntent::Observe);
    assert_eq!(next.demand, Some(Demand::PowerMilliwatts(200000)));
    assert_eq!(next.snapshot.override_milliwatts, None);
    assert!(
        next.facts
            .contains(&ExecutionFact::OverrideEnded { ordinal: 0 })
    );
    let lost = engine.update(
        Progress {
            now_ms: 1100,
            sources: None,
            control_ready: false,
        },
        WorkoutIntent::Observe,
    );
    assert_eq!(
        lost.snapshot.state,
        ExecutionState::Paused(PauseReason::ControlLoss)
    );
    assert_eq!(lost.demand, Some(Demand::ReleaseWorkoutControl));
    assert_eq!(
        engine
            .update(progress(2000, None), WorkoutIntent::Observe)
            .snapshot
            .state,
        ExecutionState::Paused(PauseReason::ControlLoss)
    );
    let denied = engine.update(
        Progress {
            now_ms: 2000,
            sources: None,
            control_ready: false,
        },
        WorkoutIntent::Resume(&lost.snapshot.cursor),
    );
    assert_eq!(denied.rejected, Some(ExecutionError::ControlUnavailable));
    let resumed = engine.update(
        progress(2000, None),
        WorkoutIntent::Resume(&lost.snapshot.cursor),
    );
    assert_eq!(resumed.demand, Some(Demand::PowerMilliwatts(200000)));
    assert_eq!(resumed.snapshot.active_ms, 1000);
}
#[test]
fn guidance_and_hr_cadence_never_create_a_hidden_power_controller() {
    let nodes = vec![
        power("a", EndCondition::TimeMs(1000), 100),
        step(
            "hr",
            EndCondition::TimeMs(1000),
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 130,
                upper: 145,
            })),
        ),
        power("b", EndCondition::TimeMs(1000), 150),
    ];
    let (mut guided, initial) = Execution::start(
        plan(nodes.clone()),
        "guidance".into(),
        ExecutionMode::Guidance,
        Progress {
            now_ms: 0,
            sources: None,
            control_ready: false,
        },
    )
    .unwrap();
    assert_eq!(initial.demand, None);
    let current = guided.update(
        Progress {
            now_ms: 1500,
            sources: None,
            control_ready: false,
        },
        WorkoutIntent::Observe,
    );
    assert_eq!(current.snapshot.state, ExecutionState::Running);
    assert_eq!(current.snapshot.ordinal, Some(1));
    assert_eq!(current.demand, None);
    let (mut erg, _) = start(nodes);
    assert_eq!(
        erg.update(progress(1000, None), WorkoutIntent::Observe)
            .demand,
        Some(Demand::ReleaseWorkoutControl)
    );
    assert_eq!(
        erg.update(progress(2000, None), WorkoutIntent::Observe)
            .demand,
        Some(Demand::PowerMilliwatts(150000))
    );
}
#[test]
fn several_cues_fire_once_and_next_counts_the_pending_cue_as_missed() {
    let mut first = power("first", EndCondition::TimeMs(1000), 100);
    let NodeDraft::Step(authored) = &mut first else {
        unreachable!()
    };
    authored.cues = vec![
        Cue {
            timing: CueTiming::AtMs(250),
            text: "Ease in".into(),
        },
        Cue {
            timing: CueTiming::AtMs(500),
            text: "Build".into(),
        },
        Cue {
            timing: CueTiming::AtMs(750),
            text: "Hold".into(),
        },
    ];
    let (mut engine, initial) = start(vec![first, power("next", EndCondition::Manual, 150)]);
    let at_half = engine.update(progress(500, None), WorkoutIntent::Observe);
    assert_eq!(
        at_half.facts,
        vec![
            ExecutionFact::CueDue {
                ordinal: 0,
                cue_index: 0,
            },
            ExecutionFact::CueDue {
                ordinal: 0,
                cue_index: 1,
            },
        ]
    );
    assert!(
        engine
            .update(progress(500, None), WorkoutIntent::Observe)
            .facts
            .is_empty()
    );
    let next = engine.update(
        progress(600, None),
        WorkoutIntent::Next(&initial.snapshot.cursor),
    );
    assert_eq!(next.rejected, None);
    assert_eq!(next.snapshot.ordinal, Some(1));
    assert_eq!(
        next.facts,
        vec![ExecutionFact::Advanced {
            first_ordinal: 0,
            last_ordinal: 0,
            reason: BoundaryReason::Manual,
            active_start_ms: 0,
            at_ms: 600,
            observed_at_ms: 600,
            missed_cues: 1,
            covered_mm: 0,
            calculated: false,
        }]
    );
}

#[test]
fn delayed_ramps_emit_only_the_current_demand_and_cues_from_crossed_steps_are_not_replayed() {
    let mut first = power("first", EndCondition::TimeMs(1000), 100);
    let NodeDraft::Step(authored) = &mut first else {
        unreachable!()
    };
    authored.cues = vec![
        Cue {
            timing: CueTiming::Entry,
            text: "Start".into(),
        },
        Cue {
            timing: CueTiming::AtMs(500),
            text: "Half".into(),
        },
    ];
    let ramp = NodeDraft::Step(Step {
        id: "ramp".into(),
        prescription: Prescription::TimedPowerRamp {
            duration_ms: 60000,
            endpoints: PowerEndpoints::FtpBasisPoints {
                from: 5000,
                to: 10000,
            },
        },
        label: String::new(),
        notes: String::new(),
        cadence_rpm: None,
        cues: vec![Cue {
            timing: CueTiming::Entry,
            text: "Build".into(),
        }],
    });
    let (mut engine, initial) = start(vec![
        NodeDraft::Repeat {
            id: "warmup".into(),
            count: 3,
            children: vec![first],
        },
        ramp,
        power("last", EndCondition::Manual, 150),
    ]);
    assert!(initial.facts.contains(&ExecutionFact::CueDue {
        ordinal: 0,
        cue_index: 0
    }));
    let delayed = engine.update(progress(33000, None), WorkoutIntent::Observe);
    assert_eq!(delayed.snapshot.ordinal, Some(3));
    assert_eq!(delayed.snapshot.step_elapsed_ms, 30000);
    assert_eq!(delayed.demand, Some(Demand::PowerMilliwatts(180000)));
    assert_eq!(
        delayed.facts,
        vec![
            ExecutionFact::Advanced {
                first_ordinal: 0,
                last_ordinal: 2,
                reason: BoundaryReason::Time,
                active_start_ms: 0,
                at_ms: 3000,
                observed_at_ms: 33000,
                missed_cues: 5,
                covered_mm: 0,
                calculated: false,
            },
            ExecutionFact::CueDue {
                ordinal: 3,
                cue_index: 0,
            },
        ]
    );
    assert!(
        engine
            .update(progress(33000, None), WorkoutIntent::Observe)
            .facts
            .is_empty()
    );
    let last = engine.update(progress(63000, None), WorkoutIntent::Observe);
    assert_eq!(last.demand, Some(Demand::PowerMilliwatts(150000)));
    assert_eq!(last.snapshot.ordinal, Some(4));
}
#[test]
fn delayed_full_repeat_completion_has_one_compact_advance_and_no_target_backlog() {
    let nodes = vec![NodeDraft::Repeat {
        id: "outer".into(),
        count: 64,
        children: vec![NodeDraft::Repeat {
            id: "inner".into(),
            count: 64,
            children: vec![
                power("a", EndCondition::TimeMs(1000), 100),
                power("b", EndCondition::TimeMs(1000), 200),
            ],
        }],
    }];
    let (mut engine, _) = start(nodes);
    let finished = engine.update(progress(9000000, None), WorkoutIntent::Observe);
    assert_eq!(
        finished.snapshot.state,
        ExecutionState::Completed { at_ms: 8192000 }
    );
    assert_eq!(finished.snapshot.active_ms, 8192000);
    assert_eq!(finished.demand, Some(Demand::ReleaseWorkoutControl));
    assert_eq!(finished.facts.len(), 2);
    assert!(matches!(
        finished.facts[0],
        ExecutionFact::Advanced {
            first_ordinal: 0,
            last_ordinal: 8191,
            ..
        }
    ));
}
#[test]
fn an_override_expires_even_when_the_successor_reuses_the_same_authored_step() {
    let (mut engine, initial) = start(vec![NodeDraft::Repeat {
        id: "repeat".into(),
        count: 2,
        children: vec![power("same", EndCondition::TimeMs(1000), 100)],
    }]);
    engine.update(
        progress(500, None),
        WorkoutIntent::OverridePower {
            cursor: &initial.snapshot.cursor,
            milliwatts: 185000,
        },
    );
    let next = engine.update(progress(1000, None), WorkoutIntent::Observe);
    assert_eq!(next.snapshot.ordinal, Some(1));
    assert_eq!(next.snapshot.override_milliwatts, None);
    assert_eq!(next.demand, Some(Demand::PowerMilliwatts(100000)));
    assert_eq!(engine.plan().workout().steps().len(), 1);
    assert_eq!(
        engine.plan().occurrences()[0],
        engine.plan().occurrences()[1]
    );
}

#[path = "workout_execution/distance.rs"]
mod distance_tests;
#[path = "workout_execution/faults.rs"]
mod fault_tests;

#[test]
fn workout_facts_share_capture_sequence_without_fabricating_nominal_sample_times() {
    use training_core::capture::{Capture, CaptureEvent};
    let mut capture = Capture::default();
    capture.start("ride".into(), 10000).unwrap();
    let (mut execution, initial) = Execution::start(
        plan(vec![power("step", EndCondition::TimeMs(1000), 150)]),
        "execution".into(),
        ExecutionMode::Guidance,
        progress(10000, None),
    )
    .unwrap();
    assert_eq!(initial.facts, vec![ExecutionFact::Started { at_ms: 10000 }]);
    capture.workout_change(&initial).unwrap();
    capture.advance(11500).unwrap();
    let completed = execution.update(progress(11500, capture.selection()), WorkoutIntent::Observe);
    capture.workout_change(&completed).unwrap();
    capture.finish(11500).unwrap();
    assert_eq!(
        capture.events().iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert!(matches!(&capture.events()[2].1,
        CaptureEvent::Workout { at_ms: 11500, execution_id, fact: ExecutionFact::Advanced { at_ms: 11000, observed_at_ms: 11500, .. } } if execution_id == "execution"));
    assert!(matches!(
        &capture.events()[3].1,
        CaptureEvent::Workout {
            at_ms: 11500,
            fact: ExecutionFact::Completed {
                at_ms: 11000,
                observed_at_ms: 11500
            },
            ..
        }
    ));
    capture.acknowledge("ride", 0, 2, 0, 0, false).unwrap();
    assert_eq!(
        capture.events().iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );
    assert!(
        capture.workout_change(&completed).is_err(),
        "finished capture cannot gain late workout facts"
    );
}

#[test]
fn workout_event_buffer_refuses_whole_change_and_preserves_interruption_slot() {
    use training_core::capture::{Capture, CaptureError, MAX_EVENTS};
    let mut capture = Capture::default();
    let (mut execution, initial) = start(vec![power("step", EndCondition::TimeMs(1000), 150)]);
    assert_eq!(
        capture.workout_change(&initial),
        Err(CaptureError::Lifecycle)
    );
    capture.start("ride".into(), 0).unwrap();
    for _ in 0..MAX_EVENTS - 3 {
        capture.workout_change(&initial).unwrap();
    }
    capture.advance(1000).unwrap();
    let completed = execution.update(progress(1000, None), WorkoutIntent::Observe);
    assert_eq!(completed.facts.len(), 2);
    let before = capture.events().clone();
    assert_eq!(
        capture.workout_change(&completed),
        Err(CaptureError::BufferFull)
    );
    assert_eq!(
        capture.events(),
        &before,
        "no partial transition facts are accepted"
    );
    capture.workout_change(&initial).unwrap();
    assert_eq!(capture.events().len(), MAX_EVENTS - 1);
    capture.interrupt(1000).unwrap();
    assert_eq!(capture.events().len(), MAX_EVENTS);
    assert_eq!(capture.events().back().unwrap().0, MAX_EVENTS as u64);
}

#[test]
fn explicit_pause_does_not_record_its_own_dispatch_revocation_as_control_loss() {
    for reason in [
        PauseReason::User,
        PauseReason::Recording,
        PauseReason::ManualMode,
    ] {
        let (mut engine, _) = start(vec![power("steady", EndCondition::TimeMs(30_000), 135)]);
        let change = engine.update(
            Progress {
                now_ms: 500,
                sources: None,
                control_ready: false,
            },
            WorkoutIntent::Pause(reason),
        );
        assert_eq!(
            change.facts,
            vec![ExecutionFact::Paused { reason, at_ms: 500 }]
        );
        assert_eq!(change.snapshot.state, ExecutionState::Paused(reason));
        assert_eq!(change.snapshot.active_ms, 500);
        assert_eq!(change.demand, Some(Demand::ReleaseWorkoutControl));
    }
}
