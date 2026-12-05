use super::*;
use crate::test_support::field;
fn identity() -> FileIdentity {
    FileIdentity {
        serial_number: 12345,
        created_unix_seconds: 1700000000,
    }
}
fn original(nodes: serde_json::Value) -> Workout {
    crate::workout_document::WorkoutDocument::decode_json(&serde_json::json!({"header":{"version":1,"id":"original","name":"Original workout","sport":"cycling"},"nodes":nodes}).to_string()).unwrap()
}
fn step(id: &str, end: serde_json::Value, target: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"step":{"id":id,"label":"","notes":"","cadenceRpm":null,"cues":[],"prescription":{"constant":{"end":end,"target":target}}}})
}
#[test]
fn independent_decoder_reads_workout_order_units_bounds_and_crc() {
    let workout = original(serde_json::json!([
        step(
            "power",
            serde_json::json!({"time_ms":60000}),
            serde_json::json!({"power":{"watts":{"lower":150,"upper":180}}})
        ),
        step(
            "hr",
            serde_json::json!({"distance_mm":1000000}),
            serde_json::json!({"heart_rate":{"bpm":{"lower":130,"upper":150}}})
        ),
        step(
            "manual",
            serde_json::json!("manual"),
            serde_json::json!("open")
        )
    ]));
    let output = encode(
        WorkoutSource::Authored(&workout),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    assert!(output.notices.is_empty());
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    use fitparser::profile::MesgNum;
    assert_eq!(
        decoded
            .iter()
            .map(|message| message.kind())
            .collect::<Vec<_>>(),
        [
            MesgNum::FileId,
            MesgNum::Workout,
            MesgNum::WorkoutStep,
            MesgNum::WorkoutStep,
            MesgNum::WorkoutStep
        ]
    );
    assert_eq!(
        field(&decoded[0], "type"),
        Some(&fitparser::Value::String("workout".into()))
    );
    assert_eq!(
        field(&decoded[1], "num_valid_steps"),
        Some(&fitparser::Value::UInt16(3))
    );
    assert_eq!(
        field(&decoded[2], "duration_time"),
        Some(&fitparser::Value::Float64(60.0))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_power_low"),
        Some(&fitparser::Value::SInt64(1150))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_power_high"),
        Some(&fitparser::Value::SInt64(1180))
    );
    assert_eq!(
        field(&decoded[3], "duration_distance"),
        Some(&fitparser::Value::Float64(1000.0))
    );
    assert_eq!(
        field(&decoded[3], "custom_target_heart_rate_low"),
        Some(&fitparser::Value::SInt64(230))
    );
    assert_eq!(
        field(&decoded[4], "duration_type"),
        Some(&fitparser::Value::String("open".into()))
    );
    let mut corrupt = output.bytes;
    corrupt[20] ^= 0x01;
    assert!(fitparser::from_bytes(&corrupt).is_err());
}
#[test]
fn relative_precision_and_advisory_losses_are_explicit_without_collapsing_ranges() {
    let mut data = step(
        "relative",
        serde_json::json!({"time_ms":1000}),
        serde_json::json!({"power":{"ftp_basis_points":{"lower":6525,"upper":7575}}}),
    );
    data["step"]["cadenceRpm"] = serde_json::json!({"lower":80,"upper":90});
    data["step"]["cues"] = serde_json::json!([{"timing":"entry","text":"Go"}]);
    let workout = original(serde_json::json!([data]));
    let output = encode(
        WorkoutSource::Authored(&workout),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    assert_eq!(
        output
            .notices
            .iter()
            .map(|notice| notice.field.as_str())
            .collect::<Vec<_>>(),
        ["cadence", "cues", "power"]
    );
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(
        field(&decoded[2], "custom_target_power_low"),
        Some(&fitparser::Value::SInt64(65))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_power_high"),
        Some(&fitparser::Value::SInt64(76))
    );
}

fn resolved(workout: Workout) -> ResolvedWorkout {
    let athlete = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "profile".into(),
        maximum_heart_rate_bpm: Some(190),
        ..crate::test_support::athlete(Some(241))
    })
    .unwrap();
    workout.resolve(athlete, 0, vec![]).unwrap()
}
#[test]
fn odd_millisecond_ramp_bound_covers_the_actual_integer_midpoint() {
    let workout = original(
        serde_json::json!([{"step":{"id":"ramp","label":"","notes":"","cadenceRpm":null,"cues":[],"prescription":{"timed_power_ramp":{"durationMs":1001,"endpoints":{"watts":{"from":1,"to":5000}}}}}}]),
    );
    let plan = resolved(workout);
    let output = encode(
        WorkoutSource::Resolved(&plan),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(
        field(&decoded[2], "duration_time"),
        Some(&fitparser::Value::Float64(1.001))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_power_low"),
        Some(&fitparser::Value::SInt64(3498))
    );
    let error = output
        .notices
        .iter()
        .find(|notice| notice.field == "ramp")
        .unwrap()
        .maximum_error_milliwatts
        .unwrap();
    assert!(
        error >= 2502000,
        "The last ramp endpoint is 2502 W above the exported point; reported bound was {error} mW"
    );
}

#[test]
fn repeats_preserve_order_indices_names_and_notes() {
    let mut first = step(
        "first",
        serde_json::json!({"time_ms":1000}),
        serde_json::json!({"power":{"watts":{"lower":150,"upper":180}}}),
    );
    first["step"]["label"] = serde_json::json!("Warm up ä");
    first["step"]["notes"] = serde_json::json!("Stay seated");
    let second = step(
        "second",
        serde_json::json!("manual"),
        serde_json::json!("open"),
    );
    let workout = original(
        serde_json::json!([{"repeat":{"id":"pair","count":2,"children":[first, second]}}]),
    );
    let output = encode(
        WorkoutSource::Authored(&workout),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    assert_eq!(output.notices.len(), 1);
    assert_eq!(output.notices[0].field, "repeats");
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(decoded.len(), 6);
    for (index, message) in decoded[2..].iter().enumerate() {
        assert_eq!(
            field(message, "message_index"),
            Some(&fitparser::Value::SInt64(index as i64))
        );
        if index % 2 == 0 {
            assert_eq!(
                field(message, "wkt_step_name"),
                Some(&fitparser::Value::String("Warm up ä".into()))
            );
            assert_eq!(
                field(message, "notes"),
                Some(&fitparser::Value::String("Stay seated".into()))
            );
            assert_eq!(
                field(message, "custom_target_power_high"),
                Some(&fitparser::Value::SInt64(1180))
            );
        } else {
            assert_eq!(
                field(message, "target_type"),
                Some(&fitparser::Value::String("open".into()))
            );
        }
    }
}

#[test]
fn encoding_rejects_invalid_identity_precision_and_ambiguous_absolute_zero() {
    let workout = original(serde_json::json!([step(
        "open",
        serde_json::json!({"time_ms":1000}),
        serde_json::json!("open")
    )]));
    for identity in [
        FileIdentity {
            serial_number: 0,
            ..identity()
        },
        FileIdentity {
            created_unix_seconds: 0,
            ..identity()
        },
        FileIdentity {
            created_unix_seconds: i64::MAX,
            ..identity()
        },
    ] {
        assert!(matches!(
            encode(
                WorkoutSource::Authored(&workout),
                identity,
                FitOptions::default()
            ),
            Err(FitWorkoutError::InvalidIdentity)
        ));
    }
    assert!(matches!(
        encode(
            WorkoutSource::Authored(&workout),
            identity(),
            FitOptions {
                ramp_interval_ms: 999
            }
        ),
        Err(FitWorkoutError::Unsupported { .. })
    ));
    for data in [
        step(
            "distance",
            serde_json::json!({"distance_mm":1001}),
            serde_json::json!("open"),
        ),
        step(
            "zero",
            serde_json::json!({"time_ms":1000}),
            serde_json::json!({"power":{"watts":{"lower":0,"upper":0}}}),
        ),
    ] {
        let workout = original(serde_json::json!([data]));
        assert!(matches!(
            encode(
                WorkoutSource::Authored(&workout),
                identity(),
                FitOptions::default()
            ),
            Err(FitWorkoutError::Unsupported { .. })
        ));
    }
    for notes in ["a".repeat(255), "a\0b".into()] {
        let mut data = step(
            "label",
            serde_json::json!("manual"),
            serde_json::json!("open"),
        );
        data["step"]["notes"] = serde_json::json!(notes);
        let workout = original(serde_json::json!([data]));
        assert!(matches!(
            encode(
                WorkoutSource::Authored(&workout),
                identity(),
                FitOptions::default()
            ),
            Err(FitWorkoutError::Unsupported { .. })
        ));
    }
    let mut data = step(
        "label",
        serde_json::json!("manual"),
        serde_json::json!("open"),
    );
    data["step"]["notes"] = serde_json::json!("ä".repeat(127));
    let workout = original(serde_json::json!([data]));
    let output = encode(
        WorkoutSource::Authored(&workout),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(
        field(&decoded[2], "notes"),
        Some(&fitparser::Value::String("ä".repeat(127)))
    );
}

#[test]
fn ramp_preserves_total_time_reports_approximation_and_enforces_step_budget() {
    for (duration, expected_count, interval) in
        [(40125, 40, 1000), (40125, 20, 2000), (2049000, 1, 2049000)]
    {
        let workout = original(
            serde_json::json!([{"step":{"id":"ramp","label":"","notes":"","cadenceRpm":null,"cues":[],"prescription":{"timed_power_ramp":{"durationMs":duration,"endpoints":{"watts":{"from":100,"to":300}}}}}}]),
        );
        assert!(matches!(
            encode(
                WorkoutSource::Authored(&workout),
                identity(),
                FitOptions::default()
            ),
            Err(FitWorkoutError::ResolutionRequired)
        ));
        let plan = resolved(workout);
        if duration == 2049000 {
            assert!(matches!(
                encode(
                    WorkoutSource::Resolved(&plan),
                    identity(),
                    FitOptions::default()
                ),
                Err(FitWorkoutError::TooLarge)
            ));
        }
        let output = encode(
            WorkoutSource::Resolved(&plan),
            identity(),
            FitOptions {
                ramp_interval_ms: interval,
            },
        )
        .unwrap();
        let decoded = fitparser::from_bytes(&output.bytes).unwrap();
        assert_eq!(decoded.len(), expected_count + 2);
        let mut time = 0u64;
        let mut previous = 0;
        let bound = output
            .notices
            .iter()
            .find(|notice| notice.field == "ramp")
            .unwrap()
            .maximum_error_milliwatts
            .unwrap();
        for message in &decoded[2..] {
            let Some(fitparser::Value::Float64(seconds)) = field(message, "duration_time") else {
                panic!("missing duration")
            };
            let ms = (seconds * 1000.0).round() as u64;
            let Some(fitparser::Value::SInt64(power)) = field(message, "custom_target_power_low")
            else {
                panic!("missing power")
            };
            let power = (*power as u32 - 1000) * 1000;
            assert!(power >= previous);
            previous = power;
            for elapsed in [time, time + ms] {
                let desired = if elapsed == duration {
                    300000
                } else {
                    plan.steps()[0].power_milliwatts_at(elapsed).unwrap()
                };
                assert!(power.abs_diff(desired) <= bound);
            }
            time += ms;
        }
        assert_eq!(time, duration);
    }
}

#[test]
fn zones_require_context_and_export_its_fixed_bounds() {
    let workout = original(serde_json::json!([
        step(
            "power",
            serde_json::json!({"time_ms":1000}),
            serde_json::json!({"power":{"zone":"z"}})
        ),
        step(
            "hr",
            serde_json::json!("manual"),
            serde_json::json!({"heart_rate":{"zone":"z"}})
        )
    ]));
    assert!(matches!(
        encode(
            WorkoutSource::Authored(&workout),
            identity(),
            FitOptions::default()
        ),
        Err(FitWorkoutError::ResolutionRequired)
    ));
    let athlete = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "profile".into(),
        effective_utc_ms: 0,
        ftp_watts: Some(241),
        body_weight_kg: None,
        maximum_heart_rate_bpm: Some(190),
        power_zones: vec![Zone {
            id: "z".into(),
            band: ZoneBand::RelativeBasisPoints(Band {
                lower: 6500,
                upper: 7500,
            }),
        }],
        heart_rate_zones: vec![Zone {
            id: "z".into(),
            band: ZoneBand::Absolute(Band {
                lower: 130,
                upper: 150,
            }),
        }],
    })
    .unwrap();
    let plan = workout.resolve(athlete, 0, vec![]).unwrap();
    let output = encode(
        WorkoutSource::Resolved(&plan),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    assert!(
        output
            .notices
            .iter()
            .any(|notice| notice.field == "power_zone")
    );
    assert!(
        output
            .notices
            .iter()
            .any(|notice| notice.field == "heart_rate_zone")
    );
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(
        field(&decoded[2], "custom_target_power_low"),
        Some(&fitparser::Value::SInt64(1157))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_power_high"),
        Some(&fitparser::Value::SInt64(1181))
    );
    assert_eq!(
        field(&decoded[3], "custom_target_heart_rate_low"),
        Some(&fitparser::Value::SInt64(230))
    );
    assert_eq!(
        field(&decoded[3], "custom_target_heart_rate_high"),
        Some(&fitparser::Value::SInt64(250))
    );
}

#[test]
fn relative_hr_retains_its_basis_and_rejects_a_zone_rounding_to_ambiguous_zero() {
    let workout = original(serde_json::json!([step(
        "hr",
        serde_json::json!({"time_ms":1000}),
        serde_json::json!({"heart_rate":{"max_hr_basis_points":{"lower":6525,"upper":7575}}})
    )]));
    let output = encode(
        WorkoutSource::Authored(&workout),
        identity(),
        FitOptions::default(),
    )
    .unwrap();
    let decoded = fitparser::from_bytes(&output.bytes).unwrap();
    assert_eq!(
        field(&decoded[2], "custom_target_heart_rate_low"),
        Some(&fitparser::Value::SInt64(65))
    );
    assert_eq!(
        field(&decoded[2], "custom_target_heart_rate_high"),
        Some(&fitparser::Value::SInt64(76))
    );
    assert_eq!(output.notices[0].field, "heart_rate");
    assert!(output.notices[0].message.contains("percentage points"));
    let workout = original(serde_json::json!([step(
        "hr",
        serde_json::json!("manual"),
        serde_json::json!({"heart_rate":{"zone":"z"}})
    )]));
    let athlete = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "profile".into(),
        effective_utc_ms: 0,
        ftp_watts: None,
        body_weight_kg: None,
        maximum_heart_rate_bpm: Some(1),
        power_zones: vec![],
        heart_rate_zones: vec![Zone {
            id: "z".into(),
            band: ZoneBand::RelativeBasisPoints(Band {
                lower: 100,
                upper: 100,
            }),
        }],
    })
    .unwrap();
    let plan = workout.resolve(athlete, 0, vec![]).unwrap();
    assert!(matches!(
        encode(
            WorkoutSource::Resolved(&plan),
            identity(),
            FitOptions::default()
        ),
        Err(FitWorkoutError::Unsupported { .. })
    ));
}
