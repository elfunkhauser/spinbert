mod ramp;

use super::*;
use tauri::Manager;

#[test]
fn optional_twenty_minute_test_follows_the_ramp_and_has_self_paced_efforts() {
    let tests: Vec<_> = predefined::catalog()
        .unwrap()
        .iter()
        .filter(|entry| matches!(entry.workout_type, WorkoutType::Test))
        .map(|entry| &entry.document)
        .collect();
    assert_eq!(
        tests
            .iter()
            .map(|w| w.header().name.as_str())
            .collect::<Vec<_>>(),
        ["Ramp test", "20-minute test"]
    );
    let workout = tests[1];
    let steps: Vec<_> = workout
        .step_sequence()
        .iter()
        .map(|index| {
            let step = &workout.steps()[index.get()];
            let Prescription::Constant {
                end: EndCondition::TimeMs(duration),
                target: Target::Open,
            } = step.prescription
            else {
                panic!("expected a timed free-ride interval")
            };
            (step.id.as_str(), duration / 1000)
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("warm-up", 840),
            ("build", 60),
            ("recover", 60),
            ("build", 60),
            ("recover", 60),
            ("build", 60),
            ("recover", 60),
            ("all-out", 300),
            ("easy", 600),
            ("test-block", 1200),
            ("cool-down", 600),
        ]
    );
}

#[test]
fn built_in_workouts_validate_as_timed_workouts() {
    let documents = built_in_workouts().unwrap();
    assert_eq!(documents.len(), 10);
    assert_eq!(
        documents
            .iter()
            .map(|entry| entry.heart_rate_zone_count)
            .collect::<Vec<_>>(),
        [
            None,
            None,
            Some(4),
            Some(4),
            None,
            Some(3),
            Some(2),
            Some(2),
            None,
            None
        ],
    );
    let mut ids = std::collections::HashSet::new();
    for (document, seconds) in documents
        .iter()
        .map(|entry| &entry.document)
        .zip([2400, 2970, 3600, 3660, 3660, 4800, 3600, 5400, 6360, 3900])
    {
        assert!(document.header.id.starts_with(BUILT_IN_WORKOUT_PREFIX));
        assert!(ids.insert(&document.header.id));
        let workout =
            WorkoutDocument::decode_json(&serde_json::to_string(document).unwrap()).unwrap();
        assert_eq!(workout.summary().timed_ms, seconds * 1000);
        assert!(!workout.steps()[0].notes.is_empty());
        for step in workout.steps() {
            assert!(matches!(
                step.prescription,
                Prescription::Constant {
                    end: EndCondition::TimeMs(_),
                    target: Target::Power(_) | Target::Open,
                } | Prescription::TimedPowerRamp {
                    endpoints: PowerEndpoints::FtpBasisPoints { .. },
                    ..
                }
            ));
        }
    }
}

#[test]
fn built_in_intervals_match_the_documented_work_and_recovery() {
    // (seconds, lower %FTP, upper %FTP), in riding order.
    let sets = |work: &[(u64, u32, u32)], count: usize, recovery| {
        let mut intervals = work.to_vec();
        for _ in 1..count {
            intervals.push(recovery);
            intervals.extend_from_slice(work);
        }
        intervals
    };
    let mut short = [(30, 120, 120), (15, 60, 60)].repeat(12);
    short.push((30, 120, 120));
    let expected = [
        sets(&[(240, 106, 110)], 4, (180, 55, 55)),
        sets(&short, 3, (180, 60, 60)),
        sets(&[(1200, 95, 100)], 2, (300, 55, 55)),
        sets(&[(720, 88, 93)], 3, (300, 55, 55)),
        sets(&[(120, 95, 95), (60, 105, 105)].repeat(4), 3, (300, 55, 55)),
        sets(&[(1800, 80, 85)], 2, (300, 60, 60)),
        vec![(3000, 65, 70)],
        vec![(4800, 65, 70)],
    ];
    for (entry, expected) in predefined::catalog().unwrap().iter().zip(expected) {
        let workout = &entry.document;
        let steps = workout.step_sequence();
        let actual: Vec<_> = steps[1..steps.len() - 1]
            .iter()
            .map(|i| {
                let Prescription::Constant {
                    end: EndCondition::TimeMs(ms),
                    target: Target::Power(PowerTarget::FtpBasisPoints(band)),
                } = workout.steps()[i.get()].prescription
                else {
                    panic!("expected FTP interval")
                };
                (ms / 1000, band.lower / 100, band.upper / 100)
            })
            .collect();
        assert_eq!(actual, expected, "{}", workout.header().name);
        let endurance = workout.header().name.starts_with("Endurance");
        for (index, seconds, from, to) in [
            (
                0,
                if endurance { 300 } else { 600 },
                50,
                if endurance { 65 } else { 75 },
            ),
            (steps.len() - 1, 300, 60, 45),
        ] {
            assert_eq!(
                workout.steps()[steps[index].get()].prescription,
                Prescription::TimedPowerRamp {
                    duration_ms: seconds * 1000,
                    endpoints: PowerEndpoints::FtpBasisPoints {
                        from: from * 100,
                        to: to * 100
                    }
                }
            );
        }
    }
}

#[test]
fn ramp_test_resolves_without_ftp() {
    use training_core::workout::{AthleteSettings, AthleteSettingsDraft};
    use training_desktop::storage::workouts::RAMP_TEST_ID;

    assert!(matches!(
        built_in_workouts().unwrap().last().unwrap().workout_type,
        WorkoutType::Test
    ));
    let workout = built_in_workout(RAMP_TEST_ID)
        .unwrap()
        .unwrap()
        .document
        .clone();
    let settings = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "no-ftp".into(),
        effective_utc_ms: 0,
        ftp_watts: None,
        body_weight_kg: None,
        maximum_heart_rate_bpm: None,
        power_zones: vec![],
        heart_rate_zones: vec![],
    })
    .unwrap();
    let expected = [(300, 100)]
        .into_iter()
        .chain((100..=2000).step_by(20).map(|watts| (60, watts)))
        .chain([(300, 80)])
        .collect::<Vec<_>>();
    assert_eq!(
        workout
            .steps()
            .iter()
            .map(|step| {
                let Prescription::Constant {
                    end: EndCondition::TimeMs(duration),
                    target: Target::Power(PowerTarget::Watts(Band { lower, upper })),
                } = step.prescription
                else {
                    panic!("unexpected prescription {:?}", step.prescription);
                };
                assert_eq!(lower, upper);
                (duration / 1000, lower)
            })
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        workout.resolve(settings, 1, vec![]).unwrap().steps().len(),
        98
    );
}

#[tokio::test]
async fn spinbert_ids_cannot_be_written_or_deleted_through_library_commands() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let built_in = &built_in_workouts().unwrap()[0].document;
    let id = &built_in.header.id;
    let json = serde_json::to_string(built_in).unwrap();
    assert!(matches!(
        delete_workout(app.state(), id.clone())
            .await
            .unwrap_err()
            .code,
        ErrorCode::Protocol
    ));
    for (json, replaces) in [(json, None), (document("edit"), Some(id.clone()))] {
        assert!(matches!(
            save_workout(app.state(), json, replaces)
                .await
                .unwrap_err()
                .code,
            ErrorCode::Protocol
        ));
    }
    assert_eq!(
        saved_workout(app.state(), id.clone())
            .await
            .unwrap()
            .as_ref(),
        Some(built_in)
    );
    assert!(saved_workouts(app.state(), 0).await.unwrap().is_empty());
}

fn document(id: &str) -> String {
    serde_json::json!({"header":{"version":1,"id":id,"name":"Intervals","sport":"cycling"},"nodes":[
        {"repeat":{"id":"repeat","count":2,"children":[{"step":{"id":"work","label":"Work","notes":"","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":{"time_ms":60000},"target":{"power":{"watts":{"lower":150,"upper":150}}}}}}}]}},
        {"step":{"id":"ramp","label":"Finish","notes":"","cadenceRpm":null,"cues":[],"prescription":{"timed_power_ramp":{"durationMs":30000,"endpoints":{"watts":{"from":150,"to":200}}}}}}
    ]}).to_string()
}
#[tokio::test]
async fn library_and_preview_round_trip_repeats_and_ramps_without_recording_or_control() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = runtime.lock().unwrap().recording.clone().unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let original = document("first");
    let preview = preview_workout(original.clone()).await.unwrap();
    assert_eq!(preview.occurrences, "3");
    assert_eq!(preview.timed_ms, "150000");
    assert_eq!(preview.distance_mm, "0");
    assert_eq!(preview.manual_steps, "0");
    assert_eq!(preview.intervals.len(), 2);
    assert_eq!(preview.sequence, [0, 0, 1]);
    assert_eq!(
        preview
            .sequence
            .iter()
            .map(|&index| preview.intervals[index].id.as_str())
            .collect::<Vec<_>>(),
        ["work", "work", "ramp"]
    );
    assert_eq!(preview.intervals[0].target, "Power 150 W");
    assert_eq!(preview.intervals[1].target, "Ramp 150 to 200 W");
    let saved = save_workout(app.state(), original.clone(), None)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        serde_json::from_str::<serde_json::Value>(&original).unwrap()
    );
    assert_eq!(
        saved_workout(app.state(), "first".into()).await.unwrap(),
        Some(saved.clone())
    );
    save_workout(app.state(), original, None).await.unwrap();
    assert_eq!(saved_workouts(app.state(), 0).await.unwrap().len(), 1);
    let mut conflicting = serde_json::to_value(&saved).unwrap();
    conflicting["header"]["name"] = "Different".into();
    assert!(matches!(
        save_workout(app.state(), conflicting.to_string(), None)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Storage
    ));
    assert_eq!(
        saved_workout(app.state(), "first".into()).await.unwrap(),
        Some(saved)
    );
    save_workout(app.state(), document("second"), None)
        .await
        .unwrap();
    assert_eq!(
        saved_workouts(app.state(), 0)
            .await
            .unwrap()
            .iter()
            .map(|w| w.id.as_str())
            .collect::<Vec<_>>(),
        vec!["second", "first"]
    );
    assert_eq!(saved_workouts(app.state(), 1).await.unwrap()[0].id, "first");
    assert_eq!(
        saved_workout(app.state(), "missing".into()).await.unwrap(),
        None
    );
    assert_eq!(service.status().state, "idle");
    assert!(!service.control_state().unwrap().ready);
}
#[tokio::test]
async fn malformed_and_invalid_workouts_report_useful_core_errors_without_saving() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let mut invalid = serde_json::from_str::<serde_json::Value>(&document("invalid")).unwrap();
    invalid["nodes"][0]["repeat"]["children"][0]["step"]["prescription"]["constant"]["end"]["time_ms"] =
        500.into();
    let error = save_workout(app.state(), invalid.to_string(), None)
        .await
        .unwrap_err();
    assert!(matches!(error.code, ErrorCode::Protocol));
    assert!(error.message.contains("Interval 1.1"));
    assert!(error.message.contains("1 and 86400 seconds"));
    for invalid in [
        "{}".into(),
        "x".repeat(training_core::workout::MAX_DOCUMENT_BYTES + 1),
    ] {
        assert!(matches!(
            preview_workout(invalid).await.unwrap_err().code,
            ErrorCode::Protocol
        ));
    }
    assert!(saved_workouts(app.state(), 0).await.unwrap().is_empty());
}
#[tokio::test]
async fn staged_restore_blocks_new_versions_but_not_read_only_preview_or_library() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let store = store(&runtime).unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    save_workout(app.state(), document("first"), None)
        .await
        .unwrap();
    let path = directory.path().join("backup.sqlite");
    store.backup(path.clone()).await.unwrap();
    let candidate = store.prepare_restore(path).await.unwrap();
    let error = save_workout(app.state(), document("second"), None)
        .await
        .unwrap_err();
    assert!(matches!(error.code, ErrorCode::Storage));
    assert!(error.message.contains("Wait and retry"));
    assert_eq!(
        preview_workout(document("second"))
            .await
            .unwrap()
            .occurrences,
        "3"
    );
    assert_eq!(saved_workouts(app.state(), 0).await.unwrap().len(), 1);
    drop(candidate);
    save_workout(app.state(), document("second"), None)
        .await
        .unwrap();
}
#[tokio::test]
async fn unavailable_storage_is_not_an_empty_library() {
    let runtime = SessionRuntime::new(true);
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    assert!(matches!(
        saved_workouts(app.state(), 0).await.unwrap_err().code,
        ErrorCode::Storage
    ));
    assert_eq!(
        preview_workout(document("unsaved"))
            .await
            .unwrap()
            .occurrences,
        "3"
    );
}
