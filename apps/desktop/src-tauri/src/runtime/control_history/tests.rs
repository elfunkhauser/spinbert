use super::*;
use tauri::Manager;
use training_core::workout::{AthleteSettings, AthleteSettingsDraft};

#[tokio::test]
async fn saved_plan_keeps_original_profile_targets_order_cues_and_activation_evidence_without_starting()
 {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let store = workouts::store(&runtime).unwrap();
    let settings = |id: &str, ftp| {
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: id.into(),
            effective_utc_ms: 1,
            body_weight_kg: None,
            maximum_heart_rate_bpm: Some(190),
            ..crate::test_support::athlete(Some(ftp))
        })
        .unwrap()
    };
    let workout=training_desktop::workout_document::WorkoutDocument::decode_json(&serde_json::json!({"header":{"version":1,"id":"original","name":"Original saved plan","sport":"cycling"},"nodes":[{"repeat":{"id":"pair","count":2,"children":[{"step":{"id":"work","label":"Work","notes":"Keep seated","cadenceRpm":{"lower":80,"upper":90},"cues":[{"timing":"entry","text":"Go"},{"timing":{"at_ms":5000},"text":"Drink"}],"prescription":{"constant":{"end":{"time_ms":10000},"target":{"power":{"ftp_basis_points":{"lower":6500,"upper":7500}}}}}}}]}}]}).to_string()).unwrap();
    let plan = workout
        .resolve(settings("original-profile", 241), 1700000000000, vec![])
        .unwrap();
    let context = training_desktop::workout_context::PreparedContext::new(
        "ride".into(),
        "execution".into(),
        plan,
        training_desktop::workout_context::ContextMode::Guidance,
    )
    .unwrap();
    store
        .commit_workout_context(
            context,
            training_desktop::storage::workout_contexts::ActivityAssociation::Create {
                start_utc_ms: 1700000000000,
            },
        )
        .await
        .unwrap();
    store
        .save_athlete_settings(settings("current-profile", 300))
        .await
        .unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let read = saved_workout_plan(app.state(), "ride".into(), "execution".into())
        .await
        .unwrap();
    assert!(!read.activation_recorded);
    assert_eq!(read.settings.revision, "original-profile");
    assert_eq!(read.settings.ftp_watts, Some(241));
    assert_eq!(read.sequence, vec![1, 1]);
    assert_eq!(read.intervals.len(), 1);
    assert_eq!(read.intervals[0].notes, "Keep seated");
    assert_eq!(
        read.intervals[0].cues,
        vec!["At interval start: Go", "At 5 seconds: Drink"]
    );
    assert_eq!(
        read.recipe.intervals[0].target,
        "Power 65 to 75 % FTP · cadence 80 to 90 rpm"
    );
    let training_desktop::workout_status::WorkoutTargetStatus::Power {
        lower_watts,
        upper_watts,
        setpoint_watts,
    } = read.intervals[0].target
    else {
        panic!("expected power band");
    };
    assert_eq!(
        (lower_watts, upper_watts, setpoint_watts),
        (156.65, 180.75, 168.7)
    );
    assert!(
        saved_workout_plan(app.state(), "other-ride".into(), "execution".into())
            .await
            .is_err()
    );
    let service = runtime.lock().unwrap().recording.clone().unwrap();
    assert_eq!(service.status().state, "idle");
    assert!(service.workout_snapshot().is_none());
    assert!(!service.control_state().unwrap().ready);
    use training_desktop::storage::{SampleBatch, StoredEvent};
    store.append("ride".into(),SampleBatch{start_utc_ms:None,samples:vec![],events:vec![StoredEvent{sequence:1,elapsed_ms:0,payload:serde_json::json!({"version":1,"kind":"timer","action":"Started"})},StoredEvent{sequence:2,elapsed_ms:0,payload:serde_json::json!({"version":1,"kind":"workout","executionId":"execution","fact":{"action":"started","atMs":0}})}],elapsed_ms:1000,active_ms:1000,state:training_core::recording::RecordingState::Completed,end_utc_ms:Some(1700000001000)}).await.unwrap();
    let page = saved_control_history(app.state(), "ride".into(), ControlHistoryOffsets::default())
        .await
        .unwrap();
    assert!(page.baseline.is_none());
    assert_eq!(page.workouts[0].name, "Original saved plan");
    assert_eq!(page.events.len(), 1);
    assert!(
        saved_workout_plan(app.state(), "ride".into(), "execution".into())
            .await
            .unwrap()
            .activation_recorded
    );
}
