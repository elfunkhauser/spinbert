use super::*;
use crate::test_support::eventually;
use tauri::Manager;
use training_core::ftms::procedure::State;
use training_core::ftms::targets::Target as ControlTarget;
use training_core::recording::RecordingState;
use training_desktop::workout_document::WorkoutDocument;

fn recipe(target: serde_json::Value) -> Workout {
    WorkoutDocument::decode_json(&serde_json::json!({"header":{"version":1,"id":"recipe","name":"Training","sport":"cycling"},"nodes":[
        {"step":{"id":"power","label":"Work","notes":"Relax shoulders","cadenceRpm":{"lower":80,"upper":90},"cues":[{"timing":"entry","text":"Steady"}],"prescription":{"constant":{"end":"manual","target":target}}}}
    ]}).to_string()).unwrap()
}
fn request(execution: &str, erg: bool) -> String {
    serde_json::json!({"workoutId":"recipe","executionId":execution,"activityId":"new-ride","erg":erg,"selections":[]}).to_string()
}
#[tokio::test]
async fn spinbert_workout_starts_and_saves_a_plan_outside_the_user_library() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let store = workouts::store(&runtime).unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let built_in = &workouts::built_in_workouts().unwrap()[0].document;
    let id = &built_in.header.id;
    let mut personal = built_in.clone();
    personal.header.id = "personal".into();
    workouts::save_workout(app.state(), serde_json::to_string(&personal).unwrap(), None)
        .await
        .unwrap();
    crate::runtime::athlete_settings::save_athlete_settings(
        app.state(),
        serde_json::json!({"version":1,"revision":"settings","effectiveUtcMs":"0",
            "ftpWatts":240,"maximumHeartRateBpm":null,"powerZones":[],"heartRateZones":[]})
        .to_string(),
    )
    .await
    .unwrap();
    let request = serde_json::json!({"workoutId":id,"executionId":"execution",
        "activityId":"ride","erg":false,"selections":[]})
    .to_string();
    for _ in 0..2 {
        let prepared = prepare_workout(app.state(), request.clone()).await.unwrap();
        assert_eq!(prepared.name, "Norwegian 4×4");
        assert_eq!(prepared.total_intervals, 9);
    }
    let started = start_workout(app.state(), "execution".into(), false)
        .await
        .unwrap();
    let interval = started.interval.unwrap();
    assert_eq!(interval.name, "Warm-up");
    assert!(matches!(
        interval.target,
        training_desktop::workout_status::WorkoutTargetStatus::Ramp {
            from_watts: 120.0,
            to_watts: 180.0,
            ..
        }
    ));
    assert!(
        store
            .saved_workout_plan("ride".into(), "execution".into())
            .await
            .is_ok()
    );
    let saved = workouts::saved_workouts(app.state(), 0).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, "personal");
    assert_eq!(saved[0].name, "Norwegian 4×4");
}

#[tokio::test]
async fn twenty_minute_test_shows_live_measured_power_and_keeps_erg_off() {
    use crate::storage::workouts::TWENTY_MINUTE_TEST_ID;
    use training_core::ftms::procedure::{Command, ControlError};
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    runtime.connect("simulated-ftms", None).await.unwrap();
    let service = service(&runtime).unwrap();
    let generation = eventually(|| {
        let control = service.control_snapshot()?;
        (control.state == State::Owned).then_some(control.generation)
    })
    .await;
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let request = |erg| {
        serde_json::json!({"workoutId":TWENTY_MINUTE_TEST_ID,
        "executionId":"test","activityId":"ride","erg":erg,"selections":[]})
        .to_string()
    };
    assert!(
        prepare_workout(app.state(), request(true))
            .await
            .unwrap_err()
            .message
            .contains("self-paced")
    );
    let preview = prepare_workout(app.state(), request(false)).await.unwrap();
    assert!(preview.settings.ftp_watts.is_none());
    let mut status = start_workout(app.state(), "test".into(), false)
        .await
        .unwrap();
    while status.ordinal.unwrap() < status.total_intervals - 2 {
        status = workout_action(
            app.state(),
            WorkoutCommand::Next {
                seen_interval: status.ordinal,
                execution_id: status.execution_id,
                revision: status.revision,
            },
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        status.interval.unwrap().target,
        training_desktop::workout_status::WorkoutTargetStatus::Open
    ));
    assert_eq!(
        service
            .trainer_command(generation, Command::Power(250))
            .await
            .unwrap_err(),
        ControlError::Unsupported
    );
    let average = eventually(|| service.workout_status()?.test_block_average_watts).await;
    assert!(average > 0);
    assert!(!service.control_snapshot().unwrap().erg_stop_required);
    workout_action(app.state(), WorkoutCommand::Pause {})
        .await
        .unwrap();
    runtime.finish_for_exit().await.unwrap();
    let saved = workouts::store(&runtime)
        .unwrap()
        .activity("ride".into())
        .await
        .unwrap();
    let Some(crate::storage::history::FtpTestResult::Invalid { reason }) = saved.ramp_ftp_estimate
    else {
        panic!("History must explain a paused test")
    };
    assert!(reason.contains("paused"));
    runtime.disconnect().await.unwrap();
}

#[tokio::test]
async fn heart_rate_workout_starts_in_guidance_and_persists_its_resolved_plan() {
    use training_desktop::workout_status::WorkoutTargetStatus;

    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let store = workouts::store(&runtime).unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let request = |id: &str, erg| {
        serde_json::json!({
            "workoutId": id, "executionId": "hr", "activityId": "hr-ride",
            "erg": erg, "heartRate": true, "selections": []
        })
        .to_string()
    };
    let id = "spinbert-endurance-z2-60-v1";
    for unsupported in ["spinbert-ronnestad-30-15-v2", "personal"] {
        assert!(
            prepare_workout(app.state(), request(unsupported, false))
                .await
                .unwrap_err()
                .message
                .contains("unavailable")
        );
    }
    assert!(
        prepare_workout(app.state(), request(id, true))
            .await
            .unwrap_err()
            .message
            .contains("without ERG")
    );
    assert!(
        prepare_workout(app.state(), request(id, false))
            .await
            .unwrap_err()
            .message
            .contains("maximum heart rate")
    );
    store
        .save_athlete_settings(
            AthleteSettings::validate(AthleteSettingsDraft {
                maximum_heart_rate_bpm: Some(190),
                ..crate::test_support::athlete(None)
            })
            .unwrap(),
        )
        .await
        .unwrap();
    runtime.connect("simulated-ftms", None).await.unwrap();
    let service = service(&runtime).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        eventually(|| (service.control_snapshot().unwrap().state == State::Owned).then_some(()))
            .await;
    })
    .await
    .unwrap();

    let prepared = prepare_workout(app.state(), request(id, false))
        .await
        .unwrap();
    assert!(prepared.erg.is_none());
    assert_eq!(prepared.settings.ftp_watts, None);
    let started = start_workout(app.state(), "hr".into(), false)
        .await
        .unwrap();
    assert!(matches!(started.mode, WorkoutMode::Guidance));
    assert!(matches!(
        started.interval.unwrap().target,
        WorkoutTargetStatus::HeartRate {
            lower_bpm: 114.0,
            upper_bpm: 133.0,
        }
    ));
    let history = super::super::control_history::saved_workout_plan(
        app.state(),
        "hr-ride".into(),
        "hr".into(),
    )
    .await
    .unwrap();
    assert!(history.heart_rate_mode);
    assert!(history.recipe.intervals[0].target.contains("% FTP"));
    assert!(matches!(
        history.intervals[0].target,
        WorkoutTargetStatus::HeartRate {
            lower_bpm: 114.0,
            upper_bpm: 133.0,
        }
    ));
    assert!(matches!(
        store
            .workout_revision(id.into())
            .await
            .unwrap()
            .unwrap()
            .steps()[0]
            .prescription,
        Prescription::TimedPowerRamp {
            endpoints: PowerEndpoints::FtpBasisPoints { .. },
            ..
        }
    ));
    assert_eq!(
        service.control_snapshot().unwrap().acknowledged_target,
        None
    );
    runtime.finish_for_exit().await.unwrap();
    let evidence = store
        .control_history("hr-ride".into(), Default::default())
        .await
        .unwrap();
    assert!(evidence.procedures.iter().all(|item| !matches!(
        item.origin,
        training_desktop::storage::control_history::ProcedureOrigin::Workout { .. }
    )));
    runtime.disconnect().await.unwrap();
}

#[tokio::test]
async fn starting_an_edited_workout_uses_the_prepared_recipe_and_keeps_it_hidden() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    let store = service.store.as_ref().cloned().unwrap();
    store
        .save_workout(
            recipe(serde_json::json!({"power":{"watts":{"lower":150,"upper":160}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let prepared = prepare_workout(app.state(), request("first", false))
        .await
        .unwrap();
    assert_eq!(prepared.name, "Training");
    assert!(matches!(prepared.mode, WorkoutMode::Guidance));
    assert_eq!(prepared.total_intervals, 1);
    assert!(prepared.erg.is_none());
    assert!(service.workout_snapshot().is_none());
    assert_eq!(service.status().state, "idle");
    assert!(
        store
            .saved_workout_plan("new-ride".into(), "first".into())
            .await
            .err()
            == Some(training_desktop::storage::StoreError::InvalidData)
    );
    assert!(
        start_workout(app.state(), "wrong-preview".into(), false)
            .await
            .is_err()
    );
    let mut edited = WorkoutDocument::from(&recipe(serde_json::json!("open")));
    edited.header.id = "edited".into();
    edited.header.name = "Edited training".into();
    crate::runtime::workouts::save_workout(
        app.state(),
        serde_json::to_string(&edited).unwrap(),
        Some("recipe".into()),
    )
    .await
    .unwrap();
    let started = start_workout(app.state(), "first".into(), false)
        .await
        .unwrap();
    assert!(matches!(
        started.state,
        training_desktop::workout_status::WorkoutRunState::Running
    ));
    let interval = started.interval.unwrap();
    assert_eq!(interval.name, "Work");
    assert_eq!(interval.step_id, "power");
    assert_eq!(interval.notes, "Relax shoulders");
    assert_eq!(interval.cues, ["Steady"]);
    assert!(matches!(
        interval.target,
        training_desktop::workout_status::WorkoutTargetStatus::Power {
            setpoint_watts: 155.0,
            ..
        }
    ));
    assert_eq!(
        store.workout_revisions(0).await.unwrap(),
        [training_desktop::storage::workouts::WorkoutListing {
            id: "edited".into(),
            name: "Edited training".into(),
        }]
    );
    assert!(
        store
            .saved_workout_plan("new-ride".into(), "first".into())
            .await
            .is_ok()
    );
    assert!(
        start_workout(app.state(), "first".into(), false)
            .await
            .is_err()
    );
    let paused = workout_action(app.state(), WorkoutCommand::Pause {})
        .await
        .unwrap();
    assert!(matches!(
        paused.state,
        training_desktop::workout_status::WorkoutRunState::Paused { .. }
    ));
    assert!(
        workout_action(
            app.state(),
            WorkoutCommand::Resume {
                execution_id: "first".into(),
                revision: started.revision
            }
        )
        .await
        .is_err()
    );
    let resumed = workout_action(
        app.state(),
        WorkoutCommand::Resume {
            execution_id: "first".into(),
            revision: paused.revision,
        },
    )
    .await
    .unwrap();
    let done = workout_action(
        app.state(),
        WorkoutCommand::Next {
            seen_interval: None,
            execution_id: "first".into(),
            revision: resumed.revision,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        done.state,
        training_desktop::workout_status::WorkoutRunState::Completed
    ));
    assert!(done.interval.is_none());
    assert_eq!(service.status().state, "recording");
    assert!(!service.control_state().unwrap().ready);
    runtime.finish_for_exit().await.unwrap();
}
#[tokio::test]
async fn erg_requires_explicit_rounding_consent_and_retains_prepared_athlete_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    let store = service.store.as_ref().cloned().unwrap();
    store
        .save_workout(
            recipe(serde_json::json!({"power":{"ftp_basis_points":{"lower":7500,"upper":7500}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    assert!(
        prepare_workout(app.state(), request("missing-ftp", false))
            .await
            .unwrap_err()
            .message
            .contains("Set FTP")
    );
    let settings = |revision: &str, ftp| {
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: revision.into(),
            effective_utc_ms: 1,
            ..crate::test_support::athlete(Some(ftp))
        })
        .unwrap()
    };
    store
        .save_athlete_settings(settings("old", 241))
        .await
        .unwrap();
    runtime.connect("simulated-ftms", None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        eventually(|| (service.control_snapshot().unwrap().state == State::Owned).then_some(()))
            .await;
        let prepared = prepare_workout(app.state(), request("erg", true))
            .await
            .unwrap();
        assert!(prepared.approximation_required);
        assert!(prepared.erg.unwrap().maximum_error_milliwatts() > 0);
        assert_eq!(service.control_snapshot().unwrap().state, State::Owned);
        assert!(
            start_workout(app.state(), "erg".into(), false)
                .await
                .unwrap_err()
                .message
                .contains("accept")
        );
        assert_eq!(service.status().state, "idle");
        assert!(
            store
                .saved_workout_plan("new-ride".into(), "erg".into())
                .await
                .err()
                == Some(training_desktop::storage::StoreError::InvalidData)
        );
        store
            .save_athlete_settings(settings("new", 300))
            .await
            .unwrap();
        eventually(|| (service.control_snapshot().unwrap().state == State::Owned).then_some(()))
            .await;
        let started = start_workout(app.state(), "erg".into(), true)
            .await
            .unwrap();
        assert!(matches!(started.mode, WorkoutMode::Erg));
        assert!(matches!(
            started.interval.unwrap().target,
            training_desktop::workout_status::WorkoutTargetStatus::Power {
                setpoint_watts: 180.75,
                ..
            }
        ));
        eventually(|| {
            (service.control_snapshot().unwrap().acknowledged_target
                == Some(ControlTarget::Power(181)))
            .then_some(())
        })
        .await;
        let committed = store
            .saved_workout_plan("new-ride".into(), "erg".into())
            .await
            .unwrap()
            .0;
        assert_eq!(committed.plan().settings().snapshot().revision, "old");
        workout_action(app.state(), WorkoutCommand::Stop {})
            .await
            .unwrap();
        assert_eq!(service.status().state, "recording");
        runtime.finish_for_exit().await.unwrap();
        runtime.disconnect().await.unwrap();
    })
    .await
    .expect("synthetic ERG did not converge");
}
#[tokio::test]
async fn failed_new_preparation_invalidates_previous_preview_without_starting_anything() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    service
        .store
        .as_ref()
        .unwrap()
        .save_workout(recipe(serde_json::json!("open")), None)
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    prepare_workout(app.state(), request("first", false))
        .await
        .unwrap();
    assert!(prepare_workout(app.state(), "{}".into()).await.is_err());
    assert!(
        start_workout(app.state(), "first".into(), false)
            .await
            .is_err()
    );
    assert_eq!(service.status().state, "idle");
    assert!(service.workout_snapshot().is_none());
    assert!(
        serde_json::from_value::<WorkoutCommand>(
            serde_json::json!({"kind":"pause","revision":"extra"})
        )
        .is_err()
    );
}

#[tokio::test]
async fn replacing_trainer_connection_rejects_the_original_erg_preparation() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    service
        .store
        .as_ref()
        .unwrap()
        .save_workout(
            recipe(serde_json::json!({"power":{"watts":{"lower":150,"upper":150}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        runtime.connect("simulated-ftms", None).await.unwrap();
        eventually(|| (service.control_snapshot().unwrap().state == State::Owned).then_some(()))
            .await;
        prepare_workout(app.state(), request("old-connection", true))
            .await
            .unwrap();
        let old_generation = service.control_snapshot().unwrap().generation;
        runtime.disconnect().await.unwrap();
        runtime.connect("simulated-ftms", None).await.unwrap();
        eventually(|| {
            let status = service.control_snapshot().unwrap();
            (status.generation > old_generation && status.state == State::Owned).then_some(())
        })
        .await;
        assert!(
            start_workout(app.state(), "old-connection".into(), true)
                .await
                .unwrap_err()
                .message
                .contains("prepared trainer")
        );
        assert_eq!(service.status().state, "idle");
        assert_eq!(service.control_snapshot().unwrap().requested_target, None);
        assert!(
            service
                .store
                .as_ref()
                .unwrap()
                .saved_workout_plan("new-ride".into(), "old-connection".into())
                .await
                .err()
                == Some(training_desktop::storage::StoreError::InvalidData)
        );
        runtime.disconnect().await.unwrap();
    })
    .await
    .expect("synthetic reconnect did not converge");
}

#[test]
fn live_projection_uses_core_ramp_progress_and_preserves_large_clock_values() {
    let mut document =
        serde_json::to_value(WorkoutDocument::from(&recipe(serde_json::json!("open")))).unwrap();
    document["nodes"][0]["step"]["prescription"] = serde_json::json!({"timed_power_ramp":{"durationMs":30000,"endpoints":{"watts":{"from":100,"to":200}}}});
    let workout = WorkoutDocument::decode_json(&document.to_string()).unwrap();
    let settings = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "settings".into(),
        ..crate::test_support::athlete(None)
    })
    .unwrap();
    let plan = workout.resolve(settings, 0, vec![]).unwrap();
    let (mut execution, _) = Execution::start(
        plan.clone(),
        "run".into(),
        ExecutionMode::Guidance,
        Progress {
            now_ms: 0,
            sources: None,
            control_ready: true,
        },
    )
    .unwrap();
    let change = execution.update(
        Progress {
            now_ms: 15000,
            sources: None,
            control_ready: true,
        },
        WorkoutIntent::Observe,
    );
    let status = WorkoutStatus::project(
        &change.snapshot,
        &plan,
        "ride",
        5_000,
        RecordingState::Recording,
    );
    assert_eq!(status.active_ms, "15000");
    assert_eq!(status.step_elapsed_ms, "15000");
    assert!(matches!(
        status.interval.unwrap().target,
        training_desktop::workout_status::WorkoutTargetStatus::Ramp {
            setpoint_watts: 150.0,
            ..
        }
    ));
    let mut snapshot = change.snapshot;
    snapshot.active_ms = u64::MAX;
    snapshot.distance_mm = u64::MAX;
    snapshot.calculated_distance = true;
    snapshot.override_milliwatts = Some(175000);
    let value = serde_json::to_value(WorkoutStatus::project(
        &snapshot,
        &plan,
        "ride",
        5_000,
        RecordingState::Recording,
    ))
    .unwrap();
    assert_eq!(value["activityId"], "ride");
    assert_eq!(value["recordingStartActiveMs"], "5000");
    assert_eq!(value["plannedDurationMs"], "30000");
    assert_eq!(value["activeMs"], u64::MAX.to_string());
    assert_eq!(value["distanceMm"], u64::MAX.to_string());
    assert_eq!(value["calculatedDistance"], true);
    assert_eq!(value["overrideWatts"], 175.0);
}

#[tokio::test]
async fn automatic_reacquisition_keeps_workout_paused_until_explicit_resume() {
    use training_core::ftms::procedure::{Command, Outcome};
    use training_desktop::control_io::ControlEvent;

    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    service
        .store
        .as_ref()
        .unwrap()
        .save_workout(
            recipe(serde_json::json!({"power":{"watts":{"lower":135,"upper":135}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        runtime.connect("simulated-ftms", None).await.unwrap();
        eventually(|| (service.control_snapshot().unwrap().state == State::Owned).then_some(()))
            .await;
        prepare_workout(app.state(), request("automatic-recovery", true))
            .await
            .unwrap();
        start_workout(app.state(), "automatic-recovery".into(), false)
            .await
            .unwrap();
        eventually(|| {
            (service.control_snapshot().unwrap().acknowledged_target
                == Some(ControlTarget::Power(135)))
            .then_some(())
        })
        .await;
        let paused = workout_action(app.state(), WorkoutCommand::Pause {})
            .await
            .unwrap();
        let control = service.control_snapshot().unwrap();
        assert_eq!(control.acknowledged_target, Some(ControlTarget::Power(135)));
        assert!(control.pending.is_none() && control.queued.is_none());
        let generation = service.control_snapshot().unwrap().generation;
        service.note_control(ControlEvent::Status {
            generation,
            received_at_ms: runtime.origin.elapsed_ms(),
            bytes: vec![0x01],
        });
        let status = eventually(|| {
            let status = service.control_state().unwrap();
            (status.snapshot.state == State::Owned
                && status.outcome == Some(Outcome::Acknowledged(Command::Acquire)))
            .then_some(status)
        })
        .await;
        assert_eq!(status.snapshot.generation, generation);
        assert_eq!(status.snapshot.requested_target, None);
        assert_eq!(status.snapshot.acknowledged_target, None);
        let progress = service.workout_snapshot().unwrap();
        assert_eq!(
            progress.state,
            ExecutionState::Paused(PauseReason::ControlLoss)
        );
        assert_eq!(progress.active_ms.to_string(), paused.active_ms);
        assert_eq!(service.status().state, "recording");
        workout_action(
            app.state(),
            WorkoutCommand::Resume {
                execution_id: "automatic-recovery".into(),
                revision: progress.cursor.revision().to_string(),
            },
        )
        .await
        .unwrap();
        eventually(|| {
            (service.control_snapshot().unwrap().acknowledged_target
                == Some(ControlTarget::Power(135)))
            .then_some(())
        })
        .await;
        assert_eq!(
            service.workout_snapshot().unwrap().state,
            ExecutionState::Running
        );
        workout_action(app.state(), WorkoutCommand::Stop {})
            .await
            .unwrap();
        runtime.finish_for_exit().await.unwrap();
        runtime.disconnect().await.unwrap();
    })
    .await
    .expect("automatic ownership recovery must not resume the workout");
}

#[tokio::test]
async fn fresh_link_leaves_erg_workout_target_to_explicit_resume() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    service
        .store
        .as_ref()
        .unwrap()
        .save_workout(
            recipe(serde_json::json!({"power":{"watts":{"lower":135,"upper":135}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let id = "simulated-ftms";
    runtime.connect(id, None).await.unwrap();
    eventually(|| (service.control_state()?.ready).then_some(())).await;
    prepare_workout(app.state(), request("link-loss", true))
        .await
        .unwrap();
    start_workout(app.state(), "link-loss".into(), false)
        .await
        .unwrap();
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(ControlTarget::Power(135)))
            .then_some(())
    })
    .await;

    let generation = runtime.lock().unwrap().sensors.generation(id).unwrap();
    runtime
        .events
        .send(TransportEvent::Disconnected {
            device_id: id.into(),
            generation,
            error: Some(crate::ble::BleError::Transport),
        })
        .await
        .unwrap();
    let paused = eventually(|| {
        service
            .workout_snapshot()
            .filter(|snapshot| snapshot.state == ExecutionState::Paused(PauseReason::ControlLoss))
    })
    .await;
    let returned = eventually(|| service.control_state().filter(|c| c.confirmation_required)).await;
    assert!(returned.snapshot.requested_target.is_none());
    assert_eq!(service.workout_snapshot().unwrap().state, paused.state);
    service
        .trainer_command(
            returned.snapshot.generation,
            training_core::ftms::procedure::Command::Acquire,
        )
        .await
        .unwrap();
    eventually(|| {
        service
            .control_state()
            .filter(|status| status.ready && status.snapshot.state == State::Owned)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1150)).await;
    let snapshot = service.control_snapshot().unwrap();
    assert_eq!(snapshot.requested_target, None);
    assert_eq!(snapshot.acknowledged_target, None);
    assert_eq!(service.workout_snapshot().unwrap().state, paused.state);

    workout_action(
        app.state(),
        WorkoutCommand::Resume {
            execution_id: "link-loss".into(),
            revision: paused.cursor.revision().to_string(),
        },
    )
    .await
    .unwrap();
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(ControlTarget::Power(135)))
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn simulated_trainer_caps_the_prepared_ramp_and_acknowledges_manual_cooldown() {
    use training_desktop::storage::workouts::RAMP_TEST_ID;
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let service = service(&runtime).unwrap();
    runtime.connect("simulated-ftms", None).await.unwrap();
    eventually(|| (service.control_snapshot()?.state == State::Owned).then_some(())).await;
    let request = serde_json::json!({"workoutId":RAMP_TEST_ID,"executionId":"ramp","activityId":"ride","erg":true,"selections":[]});
    let prepared = prepare_workout(app.state(), request.to_string())
        .await
        .unwrap();
    assert_eq!(prepared.total_intervals, 28);
    assert_eq!(prepared.intervals[26].step_id, "ramp-600");
    let started = start_workout(app.state(), "ramp".into(), false)
        .await
        .unwrap();
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(ControlTarget::Power(100)))
            .then_some(())
    })
    .await;
    let stale = workout_action(
        app.state(),
        WorkoutCommand::Next {
            execution_id: started.execution_id.clone(),
            revision: started.revision.clone(),
            seen_interval: Some(1),
        },
    )
    .await
    .unwrap_err();
    assert!(stale.message.contains("progress changed"));
    let first_stage = workout_action(
        app.state(),
        WorkoutCommand::Next {
            seen_interval: started.ordinal,
            execution_id: started.execution_id,
            revision: started.revision,
        },
    )
    .await
    .unwrap();
    assert_eq!(first_stage.ordinal, Some(1));
    assert_eq!(first_stage.interval.unwrap().step_id, "ramp-100");
    let cooled = workout_action(
        app.state(),
        WorkoutCommand::Next {
            seen_interval: first_stage.ordinal,
            execution_id: first_stage.execution_id,
            revision: first_stage.revision,
        },
    )
    .await
    .unwrap();
    assert_eq!(cooled.interval.unwrap().step_id, "cool-down");
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(ControlTarget::Power(80)))
            .then_some(())
    })
    .await;
    let completed = workout_action(
        app.state(),
        WorkoutCommand::Next {
            seen_interval: None,
            execution_id: cooled.execution_id,
            revision: cooled.revision,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        completed.state,
        training_desktop::workout_status::WorkoutRunState::Completed
    ));
    assert!(
        service
            .store
            .as_ref()
            .unwrap()
            .ramp_result("ride".into(), "ramp".into())
            .await
            .unwrap()
            .is_none()
    );
    runtime.finish_for_exit().await.unwrap();
    runtime.disconnect().await.unwrap();
}

#[tokio::test]
async fn phone_nudges_use_the_native_workout_override() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = service(&runtime).unwrap();
    workouts::store(&runtime)
        .unwrap()
        .save_workout(
            recipe(serde_json::json!({"power":{"watts":{"lower":150,"upper":150}}})),
            None,
        )
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    runtime.connect("simulated-ftms", None).await.unwrap();
    eventually(|| service.control_state()?.ready.then_some(())).await;
    prepare_workout(app.state(), request("phone-erg", true))
        .await
        .unwrap();
    start_workout(app.state(), "phone-erg".into(), false)
        .await
        .unwrap();
    eventually(|| {
        (service.control_snapshot()?.acknowledged_target == Some(ControlTarget::Power(150)))
            .then_some(())
    })
    .await;
    for (seen, wanted) in [(150, 155.0), (155, 160.0)] {
        let control = manual_control::TrainerControl::project(service.control_state().unwrap());
        assert_eq!(control.nudge_base_watts, Some(seen));
        manual_control::nudge_power(
            app.state(),
            control.generation,
            5,
            Some(seen),
            control.edit_revision.unwrap(),
        )
        .await
        .unwrap();
        eventually(|| (service.workout_status()?.override_watts == Some(wanted)).then_some(()))
            .await;
    }
    let control = manual_control::TrainerControl::project(service.control_state().unwrap());
    let stale = manual_control::nudge_power(
        app.state(),
        control.generation,
        5,
        Some(150),
        control.edit_revision.unwrap(),
    )
    .await
    .unwrap_err();
    assert!(stale.message.contains("target changed"));
    assert_eq!(
        service.workout_status().unwrap().override_watts,
        Some(160.0)
    );
    runtime.finish_for_exit().await.unwrap();
}
