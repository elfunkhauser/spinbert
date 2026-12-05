use super::*;

#[tokio::test]
async fn committed_guidance_starts_one_recording_and_finish_persists_workout_stop_before_timer_stop()
 {
    let (directory, service) = service().await;
    let started = service
        .start_workout(
            prepared("ride", "execution", ContextMode::Guidance),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.state, ExecutionState::Running);
    assert_eq!(started.active_ms, 0);
    assert_eq!(service.status().state, "recording");
    assert_eq!(
        service
            .store
            .as_ref()
            .unwrap()
            .with_database(|db| db.workout_context_ids("ride", 0))
            .await
            .unwrap(),
        vec!["execution"]
    );
    let next = service
        .workout_action(WorkoutAction::Next(started.cursor))
        .await
        .unwrap();
    assert_eq!(next.ordinal, Some(1));
    let finished = service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_001_000,
        })
        .await
        .unwrap();
    assert_eq!(finished.state, "completed");
    assert_eq!(
        service.workout_snapshot().unwrap().state,
        ExecutionState::Stopped
    );
    let connection = rusqlite::Connection::open(directory.path().join("owner.sqlite")).unwrap();
    let actions: Vec<String>=connection.prepare("SELECT CASE WHEN json_extract(payload,'$.kind')='workout' THEN json_extract(payload,'$.fact.action') ELSE json_extract(payload,'$.action') END FROM activity_events ORDER BY sequence").unwrap().query_map([],|r|r.get(0)).unwrap().collect::<Result<_,_>>().unwrap();
    assert_eq!(
        actions,
        vec![
            "Started",
            "started",
            "advanced",
            "stopped",
            "FinishRequested"
        ]
    );
    let next_ride = crate::test_support::start(&service, "free-ride")
        .await
        .unwrap();
    assert_eq!(next_ride.activity_id.as_deref(), Some("free-ride"));
    assert!(service.workout_status().is_none());
}

#[tokio::test]
async fn resuming_the_ride_resumes_the_workout_at_the_paused_interval() {
    use crate::workout_status::WorkoutRunState;

    let (_directory, service) = service().await;
    service
        .start_workout(
            prepared("ride", "execution", ContextMode::Guidance),
            ActivityAssociation::Create { start_utc_ms: 1000 },
        )
        .await
        .unwrap();

    assert_eq!(service.action(Action::Pause).await.unwrap().state, "paused");
    let paused = service.workout_status().unwrap();
    let paused_ms: u64 = paused.step_elapsed_ms.parse().unwrap();
    assert!(
        matches!(paused.state, WorkoutRunState::Paused { reason, requires_resume: false }
        if reason == "Resume the ride to continue the workout.")
    );

    assert_eq!(
        service.action(Action::Resume).await.unwrap().state,
        "recording"
    );
    let resumed = service.workout_status().unwrap();
    assert!(matches!(resumed.state, WorkoutRunState::Running));
    // The interval continues where it paused; only real time since Resume may have elapsed.
    let resumed_ms: u64 = resumed.step_elapsed_ms.parse().unwrap();
    let advanced = resumed_ms.checked_sub(paused_ms).unwrap();
    assert!(advanced < 1_000, "advanced {advanced} ms");
}

#[tokio::test]
async fn resuming_the_ride_leaves_a_trainer_stop_paused_for_explicit_recovery() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .start_workout(
            erg(&rig),
            ActivityAssociation::Create { start_utc_ms: 1000 },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    rig.service
        .trainer_command(1, TrainerCommand::Stop)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|status| status.outcome == Some(Outcome::Acknowledged(TrainerCommand::Stop)))
        .await;

    assert_eq!(
        rig.service.action(Action::Pause).await.unwrap().state,
        "paused"
    );
    assert_eq!(
        rig.service.action(Action::Resume).await.unwrap().state,
        "recording"
    );
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(training_core::workout::PauseReason::User)
    );
    assert!(matches!(
        rig.service.workout_status().unwrap().state,
        crate::workout_status::WorkoutRunState::Paused {
            requires_resume: true,
            ..
        }
    ));
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn erg_has_no_target_before_context_commit_and_manual_watts_end_at_next_identical_interval() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let service = rig.service.clone();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = Box::pin(service.start_workout(
        erg(&rig),
        ActivityAssociation::Create {
            start_utc_ms: 1_700_000_000_000,
        },
    ));
    assert!(futures::poll!(start.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert!(
        rig.calls.try_recv().is_err(),
        "no target while the context transaction waits"
    );
    drop(held);
    let initial = start.await.unwrap();
    assert_eq!(rig.next().await, vec![5, 150, 0]);
    assert!(
        service
            .store
            .as_ref()
            .unwrap()
            .with_database(|db| db.workout_context("execution"))
            .await
            .unwrap()
            .is_some()
    );
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    service
        .trainer_command(1, TrainerCommand::Power(200))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 200, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(200)))
        .await;
    let overridden = service.workout_snapshot().unwrap();
    assert_eq!(overridden.state, ExecutionState::Running);
    assert_eq!(overridden.override_milliwatts, Some(200000));
    let next = service
        .workout_action(WorkoutAction::Next(overridden.cursor))
        .await
        .unwrap();
    assert_eq!(next.ordinal, Some(1));
    assert_eq!(next.override_milliwatts, None);
    assert!(next.active_ms >= initial.active_ms);
    assert_eq!(
        rig.next().await,
        vec![5, 150, 0],
        "an identical authored target still replaces the temporary override"
    );
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;
    service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_001_000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn guidance_pause_resume_neither_controls_an_independent_trainer_nor_latches_cleanup() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, TrainerCommand::Power(200))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 200, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(200)))
        .await;
    rig.service
        .start_workout(
            prepared("ride", "execution", ContextMode::Guidance),
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    let paused = rig
        .service
        .workout_action(WorkoutAction::Pause)
        .await
        .unwrap();
    assert_eq!(
        paused.state,
        ExecutionState::Paused(training_core::workout::PauseReason::User)
    );
    assert!(!rig.service.control_fence().cleanup_pending());
    let resumed = rig
        .service
        .workout_action(WorkoutAction::Resume(paused.cursor))
        .await
        .unwrap();
    assert_eq!(resumed.state, ExecutionState::Running);
    assert_eq!(
        rig.service
            .control_state()
            .unwrap()
            .snapshot
            .acknowledged_target,
        Some(ControlTarget::Power(200))
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn hr_guidance_holds_the_confirmed_load_until_the_next_power_interval() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let nodes = [
        Target::Power(PowerTarget::Watts(Band {
            lower: 150,
            upper: 150,
        })),
        Target::HeartRate(HeartRateTarget::Bpm(Band {
            lower: 120,
            upper: 130,
        })),
        Target::Power(PowerTarget::Watts(Band {
            lower: 180,
            upper: 180,
        })),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, target)| {
        NodeDraft::Step(Step {
            id: format!("step-{i}"),
            prescription: Prescription::Constant {
                end: EndCondition::Manual,
                target,
            },
            label: String::new(),
            notes: String::new(),
            cadence_rpm: None,
            cues: vec![],
        })
    })
    .collect();
    let mode = ContextMode::Erg {
        trainer: TrainerBinding {
            device_id: "synthetic-trainer".into(),
            generation: 1,
            capabilities: rig
                .service
                .control_snapshot()
                .unwrap()
                .capabilities
                .unwrap(),
        },
        accepted_preview: None,
    };
    let initial = rig
        .service
        .start_workout(
            prepared_nodes("ride", "execution", mode, nodes),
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
    let hr = rig
        .service
        .workout_action(WorkoutAction::Next(initial.cursor))
        .await
        .unwrap();
    assert_eq!(hr.ordinal, Some(1));
    assert!(rig.calls.try_recv().is_err());
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(150))
    );
    let next = rig
        .service
        .workout_action(WorkoutAction::Next(hr.cursor.clone()))
        .await
        .unwrap();
    assert_eq!(next.ordinal, Some(2));
    assert!(
        rig.service
            .workout_action(WorkoutAction::Next(hr.cursor))
            .await
            .is_err()
    );
    assert_eq!(rig.service.workout_snapshot().unwrap().ordinal, Some(2));
    assert_eq!(rig.next().await, vec![5, 180, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(180)))
        .await;
}

#[tokio::test]
async fn completed_workout_keeps_free_recording_and_does_not_stop_subsequent_manual_control() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let initial = rig
        .service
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
    let next = rig
        .service
        .workout_action(WorkoutAction::Next(initial.cursor))
        .await
        .unwrap();
    assert!(
        rig.calls.try_recv().is_err(),
        "unchanged quantized targets do not enqueue another write"
    );
    let complete = rig
        .service
        .workout_action(WorkoutAction::Next(next.cursor))
        .await
        .unwrap();
    assert!(matches!(complete.state, ExecutionState::Completed { .. }));
    assert!(!rig.service.control_fence().cleanup_pending());
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(150))
    );
    assert_eq!(rig.service.status().state, "recording");
    rig.service
        .trainer_command(1, TrainerCommand::Power(200))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 200, 0]);
    rig.ack(5, 1);
    rig.wait(|s| s.snapshot.acknowledged_target == Some(ControlTarget::Power(200)))
        .await;
    rig.service
        .workout_action(WorkoutAction::Stop)
        .await
        .unwrap();
    assert!(!rig.service.control_fence().cleanup_pending());
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(200))
    );
    assert!(rig.calls.try_recv().is_err());
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_005_000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(200))
    );
    assert_eq!(rig.service.workout_status().unwrap().activity_id, "ride");
    let next_ride = crate::test_support::start(&rig.service, "free-ride")
        .await
        .unwrap();
    assert_eq!(next_ride.state, "recording");
    assert!(rig.service.workout_status().is_none());
}

#[tokio::test]
async fn ending_a_workout_hands_control_back_without_sending_an_unsent_interval_target() {
    for complete in [false, true] {
        let mut rig = Rig::new(None).await;
        rig.acquire().await;
        let mode = ContextMode::Erg {
            trainer: TrainerBinding {
                device_id: "synthetic-trainer".into(),
                generation: 1,
                capabilities: rig
                    .service
                    .control_snapshot()
                    .unwrap()
                    .capabilities
                    .unwrap(),
            },
            accepted_preview: None,
        };
        let nodes = [140, 160, 180]
            .into_iter()
            .enumerate()
            .map(|(index, watts)| NodeDraft::Step(watts_step(&format!("step-{index}"), watts)))
            .collect();
        let initial = rig
            .service
            .start_workout(
                prepared_nodes("ride", "execution", mode, nodes),
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000,
                },
            )
            .await
            .unwrap();
        assert_eq!(rig.next().await, [5, 140, 0]);
        rig.ack(5, 1);
        rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(140)))
            .await;

        let next = rig
            .service
            .workout_action(WorkoutAction::Next(initial.cursor))
            .await
            .unwrap();
        assert_eq!(rig.next().await, [5, 160, 0]);
        let last = rig
            .service
            .workout_action(WorkoutAction::Next(next.cursor))
            .await
            .unwrap();
        assert_eq!(
            rig.service.control_snapshot().unwrap().queued,
            Some(TrainerCommand::Power(180))
        );
        let end = if complete {
            WorkoutAction::Next(last.cursor)
        } else {
            WorkoutAction::Stop
        };
        let ended = rig.service.workout_action(end).await.unwrap();
        assert!(if complete {
            matches!(ended.state, ExecutionState::Completed { .. })
        } else {
            ended.state == ExecutionState::Stopped
        });

        let handoff = rig.service.control_snapshot().unwrap();
        assert_eq!(handoff.state, State::Owned);
        assert_eq!(handoff.acknowledged_target, Some(ControlTarget::Power(140)));
        assert_eq!(handoff.queued, None);
        assert_eq!(handoff.requested_target, Some(ControlTarget::Power(160)));

        // A target already on the wire can still become the trainer's actual setting.
        rig.ack(5, 1);
        rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(160)))
            .await;
        assert!(rig.calls.try_recv().is_err());
        rig.service
            .trainer_command(1, TrainerCommand::Power(145))
            .await
            .unwrap();
        assert_eq!(rig.next().await, [5, 145, 0]);
        rig.ack(5, 1);
        rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(145)))
            .await;
        assert_eq!(rig.service.workout_snapshot().unwrap().state, ended.state);
    }
}

#[tokio::test]
async fn discarding_a_workout_freezes_its_target_while_storage_is_pending() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let duration_ms = 2_000;
    let mut first = watts_step("first", 150);
    let Prescription::Constant { end, .. } = &mut first.prescription else {
        unreachable!()
    };
    *end = EndCondition::TimeMs(duration_ms);
    let context = prepared_nodes(
        "ride",
        "execution",
        ContextMode::Erg {
            trainer: TrainerBinding {
                device_id: "synthetic-trainer".into(),
                generation: 1,
                capabilities: crate::test_support::erg_capabilities(),
            },
            accepted_preview: None,
        },
        vec![
            NodeDraft::Step(first),
            NodeDraft::Step(watts_step("second", 175)),
        ],
    );
    rig.service
        .start_workout(
            context,
            ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(rig.next().await, [5, 150, 0]);
    rig.ack(5, 1);
    rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(150)))
        .await;

    let db = rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_discard BEFORE DELETE ON activities BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let held = rig.service.store.as_ref().unwrap().hold_writer().await;
    let discard = || Action::Discard {
        activity_id: "ride".into(),
    };
    let mut pending = std::pin::pin!(rig.service.action(discard()));
    assert!(futures::poll!(pending.as_mut()).is_pending());
    let paused = wait(&rig.service, |status| status.state == "paused").await;
    assert!(paused.active_ms.parse::<u64>().unwrap() < duration_ms);
    tokio::time::sleep(Duration::from_millis(duration_ms + 100)).await;
    let workout = rig.service.workout_snapshot().unwrap();
    assert_eq!(
        workout.state,
        ExecutionState::Paused(training_core::workout::PauseReason::Recording)
    );
    assert_eq!(workout.ordinal, Some(0));
    assert!(rig.calls.try_recv().is_err());
    assert!(futures::poll!(pending.as_mut()).is_pending());
    drop(held);
    assert!(
        pending
            .await
            .unwrap_err()
            .contains("recording was retained")
    );
    assert_eq!(rig.service.status().state, "paused");
    assert_eq!(
        rig.service.action(Action::Resume).await.unwrap().state,
        "recording"
    );

    db.execute_batch("DROP TRIGGER fail_discard").unwrap();
    let discarded = rig.service.action(discard()).await.unwrap();
    assert_eq!(discarded.state, "idle");
    assert_eq!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Stopped
    );
    let control = rig.service.control_snapshot().unwrap();
    assert_eq!(control.state, State::Owned);
    assert_eq!(control.acknowledged_target, Some(ControlTarget::Power(150)));
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn workout_procedures_keep_exact_execution_and_occurrence_after_finish() {
    use crate::storage::control_history::{ProcedureOrigin, ProcedureResult};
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
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(TrainerCommand::Power(150))))
        .await;
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_005_000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    rig.service.await_control_history().await.unwrap();
    let rows = rig
        .service
        .store
        .as_ref()
        .unwrap()
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].origin,
        ProcedureOrigin::Workout {
            execution_id: "execution".into(),
            ordinal: Some(0)
        }
    );
    assert!(rows.iter().all(|r| {
        r.conclusion
            .is_some_and(|c| c.result == ProcedureResult::Acknowledged)
    }));
}

#[tokio::test]
async fn new_guidance_recording_observes_existing_manual_control_without_issuing_its_workout_target()
 {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, TrainerCommand::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.ack(5, 1);
    rig.wait(|status| status.snapshot.acknowledged_target == Some(ControlTarget::Power(183)))
        .await;
    rig.service
        .start_workout(
            prepared("ride", "execution", ContextMode::Guidance),
            ActivityAssociation::Create {
                start_utc_ms: 1700000000000,
            },
        )
        .await
        .unwrap();
    assert!(
        rig.calls.try_recv().is_err(),
        "guidance must not replace the manual target with its authored 150 W"
    );
    assert_eq!(
        rig.service.control_snapshot().unwrap().acknowledged_target,
        Some(ControlTarget::Power(183))
    );
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1700000001000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    rig.service.await_control_history().await.unwrap();
    let connection =
        rusqlite::Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    let payload: String = connection
        .query_row(
            "SELECT payload FROM activity_events WHERE activity_id='ride' AND sequence=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["kind"], "trainer_baseline");
    assert_eq!(
        value["acknowledged"],
        serde_json::json!({"kind":"power","watts":183})
    );
    let commands = rig
        .service
        .store
        .as_ref()
        .unwrap()
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    assert!(commands.is_empty());
}

#[tokio::test]
async fn manual_mode_waits_for_a_confirmed_erg_stop_and_keeps_failures_visible() {
    let mut rig = Rig::with_capabilities(None, crate::control_io::simulator::CAPABILITIES).await;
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
    let level = TrainerCommand::Resistance(10);
    assert_eq!(
        rig.service.trainer_command(1, level).await.unwrap_err(),
        ControlError::StopRequired
    );
    rig.service
        .trainer_command(1, TrainerCommand::Stop)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    assert!(rig.service.trainer_command(1, level).await.is_err());
    rig.ack(8, 4);
    rig.wait(|s| {
        matches!(
            s.outcome,
            Some(Outcome::Rejected {
                command: TrainerCommand::Stop,
                ..
            })
        )
    })
    .await;
    assert!(matches!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(_)
    ));
    assert!(rig.service.trainer_command(1, level).await.is_err());
    assert!(rig.calls.try_recv().is_err());
    rig.service
        .trainer_command(1, TrainerCommand::Stop)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(TrainerCommand::Stop)))
        .await;
    rig.service.trainer_command(1, level).await.unwrap();
    assert_eq!(rig.next().await, vec![4, 10]);
    rig.ack(4, 4);
    let status = rig
        .wait(|s| matches!(s.outcome, Some(Outcome::Rejected { command, .. }) if command == level))
        .await;
    assert_eq!(status.snapshot.acknowledged_target, None);
    assert!(matches!(
        rig.service.workout_snapshot().unwrap().state,
        ExecutionState::Paused(_)
    ));
}
