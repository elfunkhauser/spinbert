use super::*;
use serde_json::{Value, json};
use training_core::workout::*;

fn plan() -> ResolvedWorkout {
    WorkoutDocument::decode_json(r#"{"header":{"version":1,"id":"original-workout-r1","name":"Original prepared sample","sport":"cycling"},"nodes":[{"repeat":{"id":"repeat","count":2,"children":[{"step":{"id":"power","prescription":{"constant":{"end":{"time_ms":60000},"target":{"power":{"ftp_basis_points":{"lower":7500,"upper":7500}}}}},"label":"Original interval","notes":"Independently authored sample","cadenceRpm":{"lower":85,"upper":95},"cues":[{"timing":"entry","text":"Ride"}]}}]}}]}"#).unwrap().resolve(AthleteSettings::validate(AthleteSettingsDraft { revision:"athlete-r1".into(),effective_utc_ms:10,ftp_watts:Some(241),body_weight_kg:None,maximum_heart_rate_bpm:Some(191),power_zones:vec![],heart_rate_zones:vec![] }).unwrap(),100,vec![]).unwrap()
}
fn trainer() -> TrainerBinding {
    TrainerBinding {
        device_id: "synthetic-trainer".into(),
        generation: 7,
        capabilities: Capabilities {
            features: Features {
                measurement_bits: 0,
                target_bits: 1 << 3,
            },
            power_range: Some(PowerRange {
                minimum_watts: 0,
                maximum_watts: 600,
                increment_watts: 1,
            }),
            inclination_range: None,
            simulation_limits: None,
            resistance_limits: None,
        },
    }
}
fn accepted() -> PreparedContext {
    let plan = plan();
    let trainer = trainer();
    let preview = BoundErgPreview::prepare(&plan, &trainer).unwrap();
    PreparedContext::new(
        "activity-r1".into(),
        "execution-r1".into(),
        plan,
        ContextMode::Erg {
            trainer,
            accepted_preview: Some(preview),
        },
    )
    .unwrap()
}
fn decode(value: &Value) -> Result<PreparedContext, ContextError> {
    PreparedContext::decode_json(&value.to_string())
}
#[test]
fn context_round_trip_preserves_original_fractional_resolution_settings_occurrences_and_accepted_preview()
 {
    let original = accepted();
    let json = original.encode_json().unwrap();
    let doc: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["resolutionVersion"], 1);
    assert_eq!(doc["preparedAtUtcMs"], "100");
    assert_eq!(doc["occurrences"], json!([0, 0]));
    assert_eq!(
        doc["steps"][0]["constant"]["target"]["power"]["setpointMilliwatts"],
        180750
    );
    assert_eq!(
        doc["setup"]["erg"]["preview"]["steps"][0]["point"]["power"],
        json!({"requestedMilliwatts":180750,"commandWatts":181,"errorMilliwatts":250})
    );
    assert_eq!(doc["setup"]["erg"]["binding"]["generation"], "7");
    assert_eq!(doc["setup"]["erg"]["approximationAccepted"], true);
    let restored = PreparedContext::decode_json(&json).unwrap();
    assert_eq!(restored, original);
    assert_eq!(restored.activity_id(), "activity-r1");
    assert_eq!(restored.execution_id(), "execution-r1");
    assert_eq!(restored.mode(), ExecutionMode::Erg);
    assert_eq!(restored.plan().settings().snapshot().ftp_watts, Some(241));
    assert_eq!(restored.erg_preview().unwrap().generation(), 7);
    let mut later = restored.plan().settings().snapshot().clone();
    later.revision = "athlete-r2".into();
    later.ftp_watts = Some(300);
    assert!(AthleteSettings::validate(later).is_ok());
    assert_eq!(restored, original);
}
#[test]
fn rounding_requires_acceptance_of_the_same_target_device_generation_and_capability_envelope() {
    let plan = plan();
    let binding = trainer();
    let preview = BoundErgPreview::prepare(&plan, &binding).unwrap();
    assert_eq!(
        PreparedContext::new(
            "a".into(),
            "e".into(),
            plan.clone(),
            ContextMode::Erg {
                trainer: binding.clone(),
                accepted_preview: None
            }
        )
        .unwrap_err(),
        ContextError::ApproximationRequired
    );
    for changed in [
        TrainerBinding {
            generation: 8,
            ..binding.clone()
        },
        TrainerBinding {
            device_id: "other".into(),
            ..binding.clone()
        },
        TrainerBinding {
            capabilities: Capabilities {
                power_range: Some(PowerRange {
                    increment_watts: 5,
                    ..binding.capabilities.power_range.unwrap()
                }),
                ..binding.capabilities
            },
            ..binding.clone()
        },
    ] {
        assert_eq!(
            PreparedContext::new(
                "a".into(),
                "e".into(),
                plan.clone(),
                ContextMode::Erg {
                    trainer: changed,
                    accepted_preview: Some(preview.clone())
                }
            )
            .unwrap_err(),
            ContextError::PreviewChanged
        );
    }
    let mut changed = serde_json::to_value(ContextDocument::from(&accepted())).unwrap();
    changed["setup"]["erg"]["approximationAccepted"] = json!(false);
    assert_eq!(
        decode(&changed).unwrap_err(),
        ContextError::ApproximationRequired
    );
}
#[test]
fn saved_resolved_values_occurrences_and_preview_cannot_disagree_with_the_saved_source_snapshot() {
    let original = serde_json::to_value(ContextDocument::from(&accepted())).unwrap();
    for pointer in [
        "/steps/0/constant/target/power/setpointMilliwatts",
        "/steps/0/constant/target/power/bandMilliwatts/lower",
        "/occurrences/0",
        "/setup/erg/preview/steps/0/point/power/commandWatts",
        "/setup/erg/preview/maximumErrorMilliwatts",
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(pointer).unwrap() = json!(999);
        assert!(decode(&changed).is_err(), "accepted {pointer}");
    }
    let mut changed = original.clone();
    changed["athlete"]["ftpWatts"] = json!(300);
    assert!(matches!(
        decode(&changed),
        Err(ContextError::ResolvedMismatch)
    ));
    let mut changed = original;
    changed["steps"] = json!([]);
    assert_eq!(
        decode(&changed).unwrap_err(),
        ContextError::ResolvedMismatch
    );
}
#[test]
fn strict_context_versions_timestamps_bindings_and_unknown_fields_fail_closed() {
    let original = serde_json::to_value(ContextDocument::from(&accepted())).unwrap();
    let mut changed = original.clone();
    changed["version"] = json!(2);
    assert_eq!(
        decode(&changed).unwrap_err(),
        ContextError::UnsupportedVersion
    );
    let mut changed = original.clone();
    changed["resolutionVersion"] = json!(2);
    assert_eq!(
        decode(&changed).unwrap_err(),
        ContextError::UnsupportedResolutionVersion
    );
    for text in ["0100", "100.0", "+100", "9223372036854775808"] {
        let mut changed = original.clone();
        changed["preparedAtUtcMs"] = json!(text);
        assert_eq!(
            decode(&changed).unwrap_err(),
            ContextError::InvalidTimestamp
        );
    }
    for text in ["0", "07", "-1", "18446744073709551616"] {
        let mut changed = original.clone();
        changed["setup"]["erg"]["binding"]["generation"] = json!(text);
        assert_eq!(decode(&changed).unwrap_err(), ContextError::InvalidBinding);
    }
    for pointer in [
        "",
        "/workout/header",
        "/athlete",
        "/steps/0/constant",
        "/setup/erg/binding",
        "/setup/erg/preview",
    ] {
        let mut changed = original.clone();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        assert!(
            decode(&changed).is_err(),
            "accepted unknown field {pointer}"
        );
    }
    for pointer in ["/activityId", "/executionId", "/setup/erg/binding/deviceId"] {
        let mut changed = original.clone();
        *changed.pointer_mut(pointer).unwrap() = json!(" ");
        assert!(decode(&changed).is_err());
    }
    let mut changed = original;
    changed["athlete"]["effectiveUtcMs"] = json!("101");
    assert!(matches!(decode(&changed), Err(ContextError::Resolution(_))));
}
#[test]
fn guidance_needs_no_trainer_and_precision_survives_large_timestamp_and_generation_values() {
    let mut doc = serde_json::to_value(ContextDocument::from(&accepted())).unwrap();
    doc["preparedAtUtcMs"] = json!(i64::MAX.to_string());
    doc["setup"]["erg"]["binding"]["generation"] = json!(u64::MAX.to_string());
    let restored = decode(&doc).unwrap();
    assert_eq!(restored.plan().prepared_at_utc_ms(), i64::MAX);
    assert_eq!(restored.erg_preview().unwrap().generation(), u64::MAX);
    let guided =
        PreparedContext::new("a".into(), "guidance".into(), plan(), ContextMode::Guidance).unwrap();
    assert_eq!(guided.mode(), ExecutionMode::Guidance);
    assert!(guided.erg_preview().is_none());
    assert_eq!(
        PreparedContext::decode_json(&guided.encode_json().unwrap()).unwrap(),
        guided
    );
}
#[test]
fn overall_bytes_are_checked_before_parsing_and_recursion_is_guarded() {
    let json = accepted().encode_json().unwrap();
    let padded = format!("{json}{}", " ".repeat(MAX_CONTEXT_BYTES - json.len()));
    assert!(PreparedContext::decode_json(&padded).is_ok());
    assert_eq!(
        PreparedContext::decode_json(&(padded + " ")),
        Err(ContextError::TooLarge)
    );
    for json in ["{}", "null", "[]", "NaN"] {
        assert!(PreparedContext::decode_json(json).is_err());
    }
    let mut deep = serde_json::to_value(ContextDocument::from(&accepted())).unwrap();
    let mut node = deep["workout"]["nodes"][0].take();
    for depth in 0..200 {
        node = json!({"repeat":{"id":format!("deep-{depth}"),"count":1,"children":[node]}});
    }
    deep["workout"]["nodes"] = json!([node]);
    assert_eq!(decode(&deep), Err(ContextError::MalformedDocument));
}

#[test]
fn manual_selection_and_exact_grid_do_not_need_approximation_consent() {
    let base = plan();
    let source = Workout::validate(WorkoutDraft {
        header: base.workout().header().clone(),
        nodes: vec![NodeDraft::Step(Step {
            id: "band".into(),
            prescription: Prescription::Constant {
                end: EndCondition::Manual,
                target: Target::Power(PowerTarget::Watts(Band {
                    lower: 180,
                    upper: 200,
                })),
            },
            label: String::new(),
            notes: String::new(),
            cadence_rpm: None,
            cues: vec![],
        })],
    })
    .unwrap();
    let resolved = source
        .resolve(
            base.settings().clone(),
            100,
            vec![ErgSelection {
                step_id: "band".into(),
                choice: ErgChoice::ManualMilliwatts(185000),
            }],
        )
        .unwrap();
    let context = PreparedContext::new(
        "a".into(),
        "manual-selection".into(),
        resolved,
        ContextMode::Erg {
            trainer: trainer(),
            accepted_preview: None,
        },
    )
    .unwrap();
    assert!(
        !context
            .erg_preview()
            .unwrap()
            .preview()
            .requires_approximation()
    );
    let doc: Value = serde_json::from_str(&context.encode_json().unwrap()).unwrap();
    assert_eq!(doc["setup"]["erg"]["approximationAccepted"], false);
    assert_eq!(
        doc["steps"][0]["constant"]["target"]["power"]["choice"],
        json!({"manual_milliwatts":185000})
    );
    assert_eq!(decode(&doc).unwrap(), context);
}
#[test]
fn all_resolved_prescriptions_keep_end_conditions_and_explicit_units_without_a_trainer() {
    let base = plan();
    let step = |id: &str, prescription| {
        NodeDraft::Step(Step {
            id: id.into(),
            prescription,
            label: String::new(),
            notes: String::new(),
            cadence_rpm: None,
            cues: vec![],
        })
    };
    let source = Workout::validate(WorkoutDraft {
        header: base.workout().header().clone(),
        nodes: vec![
            step(
                "ramp",
                Prescription::TimedPowerRamp {
                    duration_ms: 60000,
                    endpoints: PowerEndpoints::FtpBasisPoints {
                        from: 10000,
                        to: 5000,
                    },
                },
            ),
            step(
                "hr",
                Prescription::Constant {
                    end: EndCondition::DistanceMm(1000000),
                    target: Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                        lower: 7500,
                        upper: 7500,
                    })),
                },
            ),
            step(
                "open",
                Prescription::Constant {
                    end: EndCondition::Manual,
                    target: Target::Open,
                },
            ),
        ],
    })
    .unwrap()
    .resolve(base.settings().clone(), 100, vec![])
    .unwrap();
    let context = PreparedContext::new(
        "a".into(),
        "all-targets".into(),
        source,
        ContextMode::Guidance,
    )
    .unwrap();
    let doc: Value = serde_json::from_str(&context.encode_json().unwrap()).unwrap();
    assert_eq!(
        doc["steps"][0],
        json!({"timed_power_ramp":{"durationMs":60000,"fromMilliwatts":241000,"toMilliwatts":120500}})
    );
    assert_eq!(
        doc["steps"][1],
        json!({"constant":{"end":{"distance_mm":1000000},"target":{"heart_rate":{"bandMillibpm":{"lower":143250,"upper":143250}}}}})
    );
    assert_eq!(
        doc["steps"][2],
        json!({"constant":{"end":"manual","target":"open"}})
    );
    assert_eq!(decode(&doc).unwrap(), context);
}
#[test]
fn maximum_authored_tree_and_athlete_snapshot_fit_the_context_without_repeating_source_text() {
    let build = |notes: usize| {
        let mut nodes = (0..2044)
            .map(|index| {
                NodeDraft::Step(Step {
                    id: format!("{index:04}{}", "i".repeat(124)),
                    prescription: Prescription::Constant {
                        end: EndCondition::Manual,
                        target: Target::Power(PowerTarget::Watts(Band {
                            lower: 180,
                            upper: 200,
                        })),
                    },
                    label: "l".repeat(120),
                    notes: "n".repeat(notes),
                    cadence_rpm: None,
                    cues: vec![],
                })
            })
            .collect::<Vec<_>>();
        for depth in 0..4 {
            nodes = vec![NodeDraft::Repeat {
                id: format!("repeat-{depth}"),
                count: if depth == 0 { 4 } else { 1 },
                children: nodes,
            }];
        }
        Workout::validate(WorkoutDraft {
            header: Header {
                version: 1,
                id: "large-original".into(),
                name: "Original bounded stress fixture".into(),
                sport: Sport::Cycling,
            },
            nodes,
        })
    };
    let mut low = 0_usize;
    let mut high = 512_usize;
    while low < high {
        let middle = (low + high).div_ceil(2);
        let legal = build(middle)
            .ok()
            .is_some_and(|workout| WorkoutDocument::encode_json(&workout).is_ok());
        if legal {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let workout = build(low).unwrap();
    let source_bytes = WorkoutDocument::encode_json(&workout).unwrap().len();
    assert!(source_bytes > 1_000_000);
    assert!(WorkoutDocument::encode_json(&build(low + 1).unwrap()).is_err());
    let zone_id = |index| format!("{index:03}{}", "\u{0001}".repeat(125));
    let athlete = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "large-athlete".into(),
        effective_utc_ms: 0,
        ftp_watts: Some(240),
        body_weight_kg: None,
        maximum_heart_rate_bpm: Some(190),
        power_zones: (0..32)
            .map(|i| Zone {
                id: zone_id(i),
                band: ZoneBand::Absolute(Band {
                    lower: i * 10,
                    upper: i * 10 + 5,
                }),
            })
            .collect(),
        heart_rate_zones: (0..32)
            .map(|i| Zone {
                id: zone_id(i),
                band: ZoneBand::RelativeBasisPoints(Band {
                    lower: 100 + i * 100,
                    upper: 150 + i * 100,
                }),
            })
            .collect(),
    })
    .unwrap();
    assert!(
        serde_json::to_string(&SettingsDocument::from(&athlete))
            .unwrap()
            .len()
            < crate::storage::athlete::MAX_SETTINGS_BYTES
    );
    let resolved = workout.resolve(athlete, 100, vec![]).unwrap();
    assert_eq!(resolved.occurrences().len(), 8176);
    assert_eq!(resolved.workout().steps().len(), 2044);
    let context = PreparedContext::new(
        "large-activity".into(),
        "large-execution".into(),
        resolved,
        ContextMode::Erg {
            trainer: trainer(),
            accepted_preview: None,
        },
    )
    .unwrap();
    let encoded = context.encode_json().unwrap();
    assert!(encoded.len() < MAX_CONTEXT_BYTES);
    assert_eq!(PreparedContext::decode_json(&encoded).unwrap(), context);
}
