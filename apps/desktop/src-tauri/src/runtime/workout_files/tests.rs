use super::*;
use tauri::Manager;
use training_core::workout::{AthleteSettings, AthleteSettingsDraft};

fn profile(revision: &str, ftp: u32) -> AthleteSettings {
    AthleteSettings::validate(AthleteSettingsDraft {
        revision: revision.into(),
        effective_utc_ms: 1,
        ..crate::test_support::athlete(Some(ftp))
    })
    .unwrap()
}

fn mock_app(runtime: &Arc<SessionRuntime>) -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap()
}

async fn write_export(
    runtime: &SessionRuntime,
    id: &str,
    accept_changes: bool,
    (path, filename): (PickedFile, String),
) -> Result<WorkoutFileResult, AppError> {
    export_with(runtime, id, accept_changes, async |bytes, format| {
        super::super::write_export(path, bytes, format.extension()).await?;
        Ok(Some(filename))
    })
    .await
}

#[tokio::test]
async fn import_preview_requires_notice_acceptance_and_retains_exact_document_on_storage_retry() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let path = dir.path().join("original.zwo");
    std::fs::write(&path,r#"<workout_file><name>Original intervals</name><author>Original author</author><sportType>bike</sportType><workout><SteadyState Duration="60" Power="0.65"/></workout></workout_file>"#).unwrap();
    begin(&runtime, "preview").unwrap();
    let preview = load_import(
        &runtime,
        "preview".into(),
        "revision".into(),
        path.clone(),
        WorkoutFileFormat::Zwo,
    )
    .await
    .unwrap();
    assert_eq!(preview.workout.occurrences, "1");
    assert_eq!(preview.notices[0].field, "author");
    let store = store(&runtime).unwrap();
    assert!(store.workout_revisions(0).await.unwrap().is_empty());
    assert!(commit_import(&runtime, "preview", false).await.is_err());
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert!(commit_import(&runtime, "preview", true).await.is_err());
    drop(candidate);
    std::fs::write(path, b"source changed").unwrap();
    assert!(
        matches!(commit_import(&runtime,"preview",true).await.unwrap(),WorkoutFileResult::Imported {name} if name=="Original intervals")
    );
    assert!(
        store
            .workout_revision("revision".into())
            .await
            .unwrap()
            .is_some()
    );
    assert!(commit_import(&runtime, "preview", true).await.is_err());
    let app = mock_app(&runtime);
    let portable = preview_workout_export(
        app.state(),
        "portable-export".into(),
        "revision".into(),
        WorkoutFileExport::Zwo {},
    )
    .await
    .unwrap();
    assert_eq!(portable.ftp_watts, None);
    assert!(portable.notices.is_empty());
    write_export(
        &runtime,
        "portable-export",
        false,
        (dir.path().join("portable.zwo"), "portable.zwo".into()),
    )
    .await
    .unwrap();
    assert!(
        std::fs::read_to_string(dir.path().join("portable.zwo"))
            .unwrap()
            .contains("Power=\"0.65\"")
    );
    let service = runtime.lock().unwrap().recording.clone().unwrap();
    assert_eq!(service.status().state, "idle");
    assert!(!service.control_state().unwrap().ready);
}
#[tokio::test]
async fn export_uses_frozen_preview_bytes_and_preserves_destination_on_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let store = store(&runtime).unwrap();
    let source=training_desktop::workout_document::WorkoutDocument::decode_json(&serde_json::json!({"header":{"version":1,"id":"recipe","name":"Ride","sport":"cycling"},"nodes":[{"step":{"id":"work","label":"Work","notes":"","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":{"time_ms":60000},"target":{"power":{"watts":{"lower":180,"upper":180}}}}}}}]}).to_string()).unwrap();
    store.save_workout(source, None).await.unwrap();
    store
        .save_athlete_settings(profile("first", 241))
        .await
        .unwrap();
    let app = mock_app(&runtime);
    let preview = preview_workout_export(
        app.state(),
        "export".into(),
        "recipe".into(),
        WorkoutFileExport::Zwo {},
    )
    .await
    .unwrap();
    assert_eq!(preview.ftp_watts, Some(241));
    assert_eq!(preview.notices.len(), 2);
    let path = dir.path().join("out.zwo");
    std::fs::write(&path, "existing").unwrap();
    assert!(
        write_export(&runtime, "export", false, (path.clone(), "out.zwo".into()),)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing");
    store
        .save_athlete_settings(profile("second", 300))
        .await
        .unwrap();
    assert!(
        write_export(
            &runtime,
            "export",
            true,
            (dir.path().join("bad.fit"), "bad.fit".into())
        )
        .await
        .is_err()
    );
    assert!(
        write_export(&runtime, "wrong", true, (path.clone(), "out.zwo".into()),)
            .await
            .is_err()
    );
    let cancelled = export_with(&runtime, "export", true, async |_, _| Ok(None))
        .await
        .unwrap();
    assert!(matches!(cancelled, WorkoutFileResult::Cancelled));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing");
    let exported = write_export(&runtime, "export", true, (path.clone(), "out.zwo".into()))
        .await
        .unwrap();
    assert!(matches!(exported, WorkoutFileResult::Exported { filename } if filename == "out.zwo"));
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("Power=\"0.7469\"")
    );
    assert!(runtime.lock().unwrap().workout_file.is_none());
}
#[tokio::test]
async fn malformed_oversized_and_nonregular_inputs_do_not_create_saved_workouts() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    for (name, bytes) in [
        ("bad.zwo", b"<bad/>".to_vec()),
        ("large.zwo", vec![b'x'; MAX_DOCUMENT_BYTES + 1]),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        begin(&runtime, "bad").unwrap();
        assert!(
            load_import(
                &runtime,
                "bad".into(),
                "revision".into(),
                path,
                WorkoutFileFormat::Zwo
            )
            .await
            .is_err()
        );
    }
    assert!(
        load_import(
            &runtime,
            "directory".into(),
            "revision".into(),
            dir.path().into(),
            WorkoutFileFormat::Zwo
        )
        .await
        .is_err()
    );
    assert!(
        store(&runtime)
            .unwrap()
            .workout_revisions(0)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(runtime.lock().unwrap().workout_file.is_none());
}

#[test]
fn file_preview_exposes_repeat_counts_and_order_before_import() {
    let source=training_desktop::workout_zwo::decode(br#"<workout_file><name>Original repeat</name><sportType>bike</sportType><workout><SteadyState Duration="90" Power="0.65"/><IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="0.90" OffPower="0.45"/></workout></workout_file>"#,"original".into()).unwrap();
    assert_eq!(
        sequence(&source.workout, source.workout.nodes()),
        "Interval 1 → Repeat 2 times (Interval 2 → Interval 3)"
    );
}

fn fit_recipe(id: &str) -> Workout {
    WorkoutDocument::decode_json(&serde_json::json!({"header":{"version":1,"id":id,"name":"Original FIT recipe","sport":"cycling"},"nodes":[
        {"step":{"id":"power","label":"Work","notes":"Keep seated","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":{"time_ms":60001},"target":{"power":{"watts":{"lower":150,"upper":180}}}}}}},
        {"step":{"id":"distance","label":"Distance","notes":"","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":{"distance_mm":1000050},"target":{"heart_rate":{"bpm":{"lower":130,"upper":150}}}}}}},
        {"step":{"id":"manual","label":"Manual","notes":"","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":"manual","target":"open"}}}}
    ]}).to_string()).unwrap()
}
#[tokio::test]
async fn fit_import_requires_approval_and_saves_frozen_recipe_after_source_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let original = fit_recipe("source");
    let encoded = workout_fit::encode(
        WorkoutSource::Authored(&original),
        workout_fit::FileIdentity {
            serial_number: 12345,
            created_unix_seconds: 1700000000,
        },
        workout_fit::FitOptions::default(),
    )
    .unwrap();
    let path = dir.path().join("original.FIT");
    std::fs::write(&path, encoded.bytes).unwrap();
    begin(&runtime, "fit-import").unwrap();
    let preview = load_import(
        &runtime,
        "fit-import".into(),
        "fit-revision".into(),
        path.clone(),
        WorkoutFileFormat::Fit,
    )
    .await
    .unwrap();
    assert_eq!(preview.format, WorkoutFileFormat::Fit);
    assert_eq!(preview.workout.occurrences, "3");
    assert_eq!(preview.workout.timed_ms, "60001");
    assert_eq!(preview.workout.distance_mm, "1000050");
    assert_eq!(preview.workout.manual_steps, "1");
    assert!(preview.workout.intervals[0].target.contains("150 to 180 W"));
    assert!(
        preview.workout.intervals[1]
            .target
            .contains("130 to 150 bpm")
    );
    let store = store(&runtime).unwrap();
    assert!(store.workout_revisions(0).await.unwrap().is_empty());
    assert!(commit_import(&runtime, "fit-import", false).await.is_err());
    assert!(commit_import(&runtime, "stale", true).await.is_err());
    let backup = dir.path().join("copy.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert!(commit_import(&runtime, "fit-import", true).await.is_err());
    drop(candidate);
    std::fs::write(path, b"changed source").unwrap();
    commit_import(&runtime, "fit-import", true).await.unwrap();
    let saved = store
        .workout_revision("fit-revision".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        saved.steps()[0].prescription,
        original.steps()[0].prescription
    );
    assert_eq!(
        saved.steps()[1].prescription,
        original.steps()[1].prescription
    );
    assert!(runtime.lock().unwrap().workout_file.is_none());
    assert!(commit_import(&runtime, "fit-import", true).await.is_err());
}
#[tokio::test]
async fn fit_export_retains_ranges_without_profile_and_atomically_writes_frozen_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    store(&runtime)
        .unwrap()
        .save_workout(fit_recipe("recipe"), None)
        .await
        .unwrap();
    let app = mock_app(&runtime);
    let preview = preview_workout_export(
        app.state(),
        "fit-export".into(),
        "recipe".into(),
        WorkoutFileExport::Fit {
            ramp_interval_ms: 1000,
        },
    )
    .await
    .unwrap();
    assert_eq!(preview.format, WorkoutFileFormat::Fit);
    assert_eq!(preview.ftp_watts, None);
    assert_eq!(preview.filename, "workout.fit");
    assert!(preview.notices.is_empty());
    assert!(preview.workout.intervals[0].target.contains("150 to 180 W"));
    let expected = match &runtime
        .lock()
        .unwrap()
        .workout_file
        .as_ref()
        .unwrap()
        .content
    {
        Content::Export(bytes) => bytes.clone(),
        _ => panic!("expected export"),
    };
    let path = dir.path().join("output.fit");
    std::fs::write(&path, b"existing").unwrap();
    assert!(
        write_export(
            &runtime,
            "wrong",
            false,
            (path.clone(), "output.fit".into())
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    assert!(
        write_export(
            &runtime,
            "fit-export",
            false,
            (dir.path().join("wrong.zwo"), "wrong.zwo".into())
        )
        .await
        .is_err()
    );
    assert!(
        write_export(
            &runtime,
            "fit-export",
            false,
            (dir.path().join("missing/out.fit"), "out.fit".into())
        )
        .await
        .is_err()
    );
    write_export(
        &runtime,
        "fit-export",
        false,
        (path.clone(), "output.fit".into()),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(path).unwrap(), expected);
    let independent = fitparser::from_bytes(&expected).unwrap();
    assert_eq!(independent.len(), 5);
    let power = independent[2]
        .fields()
        .iter()
        .find(|f| f.name() == "custom_target_power_low")
        .unwrap();
    assert_eq!(power.value(), &fitparser::Value::SInt64(1150));
    assert!(runtime.lock().unwrap().workout_file.is_none());
}
#[tokio::test]
async fn fit_ramp_preview_requires_loss_approval_and_retains_resolved_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    let recipe=training_desktop::workout_zwo::decode(br#"<workout_file><name>Original ramp</name><sportType>bike</sportType><workout><Warmup Duration="40.125" PowerLow="0.5" PowerHigh="1"/></workout></workout_file>"#,"ramp".into()).unwrap().workout;
    let store = store(&runtime).unwrap();
    store.save_workout(recipe, None).await.unwrap();
    store
        .save_athlete_settings(profile("first", 240))
        .await
        .unwrap();
    let app = mock_app(&runtime);
    assert!(
        preview_workout_export(
            app.state(),
            "invalid".into(),
            "ramp".into(),
            WorkoutFileExport::Fit {
                ramp_interval_ms: 0
            }
        )
        .await
        .is_err()
    );
    let preview = preview_workout_export(
        app.state(),
        "ramp-preview".into(),
        "ramp".into(),
        WorkoutFileExport::Fit {
            ramp_interval_ms: 2000,
        },
    )
    .await
    .unwrap();
    assert_eq!(preview.ftp_watts, Some(240));
    assert_eq!(preview.workout.occurrences, "20");
    assert_eq!(preview.workout.timed_ms, "40125");
    assert!(
        preview
            .notices
            .iter()
            .any(|notice| notice.field == "ramp" && notice.message.contains("2000 ms"))
    );
    let path = dir.path().join("ramp.fit");
    std::fs::write(&path, b"existing").unwrap();
    assert!(
        write_export(
            &runtime,
            "ramp-preview",
            false,
            (path.clone(), "ramp.fit".into())
        )
        .await
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    store
        .save_athlete_settings(profile("later", 300))
        .await
        .unwrap();
    write_export(
        &runtime,
        "ramp-preview",
        true,
        (path.clone(), "ramp.fit".into()),
    )
    .await
    .unwrap();
    let imported = workout_fit::decode(&std::fs::read(path).unwrap(), "check".into()).unwrap();
    assert!(matches!(
        imported.workout.steps()[0].prescription,
        training_core::workout::Prescription::Constant {
            target: training_core::workout::Target::Power(
                training_core::workout::PowerTarget::Watts(training_core::workout::Band {
                    lower: 123,
                    upper: 123
                })
            ),
            ..
        }
    ));
}

#[test]
fn format_options_require_the_declared_fields_and_camel_case_contract() {
    assert!(matches!(
        serde_json::from_str::<WorkoutFileExport>(r#"{"format":"fit","rampIntervalMs":2000}"#)
            .unwrap(),
        WorkoutFileExport::Fit {
            ramp_interval_ms: 2000
        }
    ));
    for value in [
        r#"{"format":"zwo","rampIntervalMs":1000}"#,
        r#"{"format":"fit","ramp_interval_ms":1000}"#,
        r#"{"format":"fit"}"#,
        r#"{"format":"unknown"}"#,
    ] {
        assert!(serde_json::from_str::<WorkoutFileExport>(value).is_err());
    }
}

#[test]
fn workout_read_stops_one_byte_past_the_limit() {
    assert_eq!(
        read_workout(b"short workout".as_slice()).unwrap(),
        b"short workout"
    );
    let input = std::io::repeat(b'x').take((MAX_DOCUMENT_BYTES + 2) as u64);
    let bytes = read_workout(input).unwrap();
    assert_eq!(bytes.len(), MAX_DOCUMENT_BYTES + 1);
}
