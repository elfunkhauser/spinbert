use super::*;
use crate::workout_conversion::WorkoutSource;
use training_core::workout::*;
fn document(body: &str) -> String {
    format!(
        "<workout_file><name>Original &amp; independent</name><sportType>bike</sportType><workout>{body}</workout></workout_file>"
    )
}
#[test]
fn original_timed_intervals_preserve_relative_basis_and_repeat_order() {
    let xml = document(
        r#"<SteadyState Duration="90" Power="0.65"/><IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="0.90" OffPower="0.45"/>"#,
    );
    let decoded = decode(xml.as_bytes(), "imported".into()).unwrap();
    assert_eq!(decoded.workout.header().name, "Original & independent");
    assert_eq!(decoded.workout.header().id, "imported");
    assert!(decoded.notices.is_empty());
    assert_eq!(decoded.workout.summary().occurrences, 5);
    assert_eq!(decoded.workout.summary().timed_ms, 210000);
    let settings = AthleteSettings::validate(crate::test_support::athlete(Some(240))).unwrap();
    let resolved = decoded.workout.resolve(settings, 0, vec![]).unwrap();
    let targets = resolved
        .occurrences()
        .iter()
        .map(|occurrence| {
            resolved.steps()[occurrence.get()]
                .power_milliwatts_at(0)
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(targets, vec![156000, 216000, 108000, 216000, 108000]);
}
#[test]
fn ramps_keep_endpoint_direction_free_ride_is_timed_and_metadata_is_disclosed() {
    let xml=document(r#"<Warmup Duration="40.125" PowerLow="0.5" PowerHigh="0.8" Cadence="90"/><Cooldown Duration="30" PowerLow="1.0" PowerHigh="0.25"/><FreeRide Duration="60"></FreeRide>"#).replace("<name>","<author>Original sample</author><description><![CDATA[A < B]]></description><name>");
    let imported = decode(xml.as_bytes(), "ramps".into()).unwrap();
    assert_eq!(
        imported
            .notices
            .iter()
            .map(|notice| notice.field.as_str())
            .collect::<Vec<_>>(),
        ["author", "description"]
    );
    assert!(matches!(
        imported.workout.steps()[0].prescription,
        Prescription::TimedPowerRamp {
            duration_ms: 40125,
            endpoints: PowerEndpoints::FtpBasisPoints {
                from: 5000,
                to: 8000
            }
        }
    ));
    assert_eq!(
        imported.workout.steps()[0].cadence_rpm,
        Some(Band {
            lower: 90,
            upper: 90
        })
    );
    assert!(matches!(
        imported.workout.steps()[1].prescription,
        Prescription::TimedPowerRamp {
            endpoints: PowerEndpoints::FtpBasisPoints {
                from: 10000,
                to: 2500
            },
            ..
        }
    ));
    assert!(matches!(
        imported.workout.steps()[2].prescription,
        Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target: Target::Open
        }
    ));
}
#[test]
fn unknown_semantics_and_precision_are_never_silently_removed_or_rounded() {
    for body in [
        r#"<SteadyState Duration="60" Power="0.6" units="watts"/>"#,
        r#"<FreeRide Duration="60" Power="0.5"/>"#,
        r#"<SteadyState Duration="60" Power="0.6"><textevent timeoffset="1" message="Go" unknown="1"/></SteadyState>"#,
        r#"<IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="0.9" OffPower="0.5" Cadence="90"/>"#,
        r#"<SteadyState Duration="60" Power="0.6" hr="140"/>"#,
        r#"<Mystery Duration="60"/>"#,
    ] {
        assert!(
            matches!(
                decode(document(body).as_bytes(), "unsupported".into()),
                Err(ZwoError::Unsupported { .. })
            ),
            "{body}"
        );
    }
    for value in [
        "NaN",
        "inf",
        "-0.5",
        "1e0",
        "0.650001",
        "99999999999999999999999999999999",
        ".5",
    ] {
        let xml = document(&format!(r#"<SteadyState Duration="60" Power="{value}"/>"#));
        assert!(
            matches!(
                decode(xml.as_bytes(), "precision".into()),
                Err(ZwoError::Precision { .. })
            ),
            "{value}"
        );
    }
    let xml = document(r#"<SteadyState Duration="1.00001" Power="0.6"/>"#);
    assert!(matches!(
        decode(xml.as_bytes(), "precision".into()),
        Err(ZwoError::Precision { .. })
    ));
    assert!(
        decode(
            document(r#"<SteadyState Duration="1.000000" Power="0.650000"/>"#).as_bytes(),
            "exact".into()
        )
        .is_ok()
    );
}
#[test]
fn workout_cues_round_trip_exact_offsets_and_xml_attribute_text() {
    let body = r#"<Ramp Duration="12" PowerLow="0.5" PowerHigh="0.8"><textevent timeoffset="0" message="Start"/><textevent timeoffset="1.125" message="A &amp; &quot;B&quot;&#10;C&#9;D&#13;E"></textevent></Ramp><FreeRide Duration="20"/>"#;
    let imported = decode(document(body).as_bytes(), "source".into()).unwrap();
    let cues = &imported.workout.steps()[0].cues;
    assert_eq!(cues.len(), 2);
    assert_eq!(
        cues[0],
        Cue {
            timing: CueTiming::Entry,
            text: "Start".into()
        }
    );
    assert_eq!(
        cues[1],
        Cue {
            timing: CueTiming::AtMs(1125),
            text: "A & \"B\"\nC\tD\rE".into()
        }
    );
    assert!(imported.workout.steps()[1].cues.is_empty());
    let exported = encode(WorkoutSource::Authored(&imported.workout)).unwrap();
    assert!(exported.notices.is_empty());
    assert!(
        exported
            .xml
            .contains(r#"<textevent timeoffset="1.125" message="#)
    );
    let decoded = decode(exported.xml.as_bytes(), "round-trip".into()).unwrap();
    assert!(exported.xml.contains(r#"message="Start" duration="10"/>"#));
    assert!(decoded.notices.is_empty());
    assert_eq!(decoded.workout.steps()[0].cues, *cues);
}

#[test]
fn workout_cue_offsets_span_the_whole_intervals_block_once() {
    let body = r#"<IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="1" OffPower="0.5"><textevent timeoffset="20" message="Recover"/><textevent timeoffset="65" message="Last push"/></IntervalsT>"#;
    let source = decode(document(body).as_bytes(), "source".into()).unwrap();
    assert_eq!(source.notices[0].field, "repeats");
    assert!(
        decode(
            document(&body.replace(r#"timeoffset="65""#, r#"timeoffset="120""#)).as_bytes(),
            "outside".into()
        )
        .is_err()
    );
    assert_eq!(source.workout.summary().cue_firings, 2);
    assert_eq!(source.workout.summary().timed_ms, 120_000);
    let xml = encode(WorkoutSource::Authored(&source.workout))
        .unwrap()
        .xml;
    let result = decode(xml.as_bytes(), "flattened".into()).unwrap();
    let steps = result.workout.steps();
    assert_eq!(steps.len(), 4);
    assert!(steps[0].cues.is_empty() && steps[3].cues.is_empty());
    assert_eq!(
        steps[1].cues,
        [Cue {
            timing: CueTiming::Entry,
            text: "Recover".into()
        }]
    );
    assert_eq!(
        steps[2].cues,
        [Cue {
            timing: CueTiming::AtMs(5000),
            text: "Last push".into()
        }]
    );
}

#[test]
fn invalid_workout_cues_are_rejected() {
    for (offset, text, count) in [
        ("10", "Go", 1),
        ("-1", "Go", 1),
        ("0.0001", "Go", 1),
        ("0", " ", 1),
        ("0", &"é".repeat(513), 1),
        ("0", "Go", 17),
    ] {
        let cues = format!(r#"<textevent timeoffset="{offset}" message="{text}"/>"#).repeat(count);
        assert!(matches!(
            decode(
                document(&format!(r#"<FreeRide Duration="10">{cues}</FreeRide>"#)).as_bytes(),
                "invalid".into()
            ),
            Err(ZwoError::Precision { .. } | ZwoError::InvalidWorkout(_))
        ));
    }
}
#[test]
fn workout_cue_duration_changes_are_disclosed_once() {
    let body = r#"<FreeRide Duration="60"><textevent timeoffset="1" duration="5" message="Go"/><textevent timeoffset="12" duration="10" message="Breathe"/></FreeRide>"#;
    let imported = decode(document(body).as_bytes(), "duration".into()).unwrap();
    assert_eq!(imported.workout.steps()[0].cues.len(), 2);
    assert_eq!(imported.notices.len(), 1);
    assert_eq!(imported.notices[0].field, "cue duration");
}
#[test]
fn repeated_workout_cues_export_per_occurrence_within_the_reimport_budget() {
    let imported = decode(
        document(r#"<FreeRide Duration="10"><textevent timeoffset="1" message="Go"/></FreeRide>"#)
            .as_bytes(),
        "source".into(),
    )
    .unwrap();
    let mut step = imported.workout.steps()[0].clone();
    let repeated = |count, step| {
        Workout::validate(WorkoutDraft {
            header: imported.workout.header().clone(),
            nodes: vec![NodeDraft::Repeat {
                id: "repeat".into(),
                count,
                children: vec![NodeDraft::Step(step)],
            }],
        })
        .unwrap()
    };
    let exported = encode(WorkoutSource::Authored(&repeated(2, step.clone()))).unwrap();
    assert_eq!(exported.xml.matches("<textevent ").count(), 2);
    step.cues = vec![step.cues[0].clone(); 3];
    assert!(matches!(
        encode(WorkoutSource::Authored(&repeated(100, step))),
        Err(ZwoError::TooLarge)
    ));
}
#[test]
fn xml_security_structure_and_core_limits_fail_without_io() {
    for xml in [
        "<!DOCTYPE workout_file [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><workout_file/>",
        "<workout_file><name>&unknown;</name></workout_file>",
        "<workout_file><name>&#0;</name></workout_file>",
        "<workout_file><workout></workout_file>",
        "<workout_file/><workout_file/>",
        "<?xml version='1.0' encoding='iso-8859-1'?><workout_file/>",
        "<workout_file><name><nested/></name></workout_file>",
    ] {
        assert!(decode(xml.as_bytes(), "bad".into()).is_err(), "{xml}");
    }
    let duplicate = document(r#"<SteadyState Duration="60" Duration="30" Power="0.5"/>"#);
    assert!(matches!(
        decode(duplicate.as_bytes(), "bad".into()),
        Err(ZwoError::Malformed)
    ));
    assert!(
        decode(
            document(r#"<SteadyState Duration="0.999" Power="0.5"/>"#).as_bytes(),
            "bad".into()
        )
        .is_err()
    );
    assert!(
        decode(
            document(r#"<SteadyState Duration="86400.001" Power="0.5"/>"#).as_bytes(),
            "bad".into()
        )
        .is_err()
    );
    assert!(decode(document(r#"<IntervalsT Repeat="4294967295" OnDuration="20" OffDuration="40" OnPower="0.9" OffPower="0.5"/>"#).as_bytes(),"bad".into()).is_err());
    assert!(matches!(
        decode(&vec![b' '; MAX_DOCUMENT_BYTES + 1], "bad".into()),
        Err(ZwoError::TooLarge)
    ));
    assert!(decode(&[0xff], "bad".into()).is_err());
}

fn resolved(prescription: Prescription, ftp: Option<u32>) -> ResolvedWorkout {
    let workout = Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "export".into(),
            name: "Original & exported".into(),
            sport: Sport::Cycling,
        },
        nodes: vec![NodeDraft::Step(Step {
            id: "work".into(),
            label: String::new(),
            notes: String::new(),
            cadence_rpm: None,
            cues: vec![],
            prescription,
        })],
    })
    .unwrap();
    let settings = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "profile".into(),
        maximum_heart_rate_bpm: Some(190),
        ..crate::test_support::athlete(ftp)
    })
    .unwrap();
    workout.resolve(settings, 0, vec![]).unwrap()
}
#[test]
fn export_escapes_names_preserves_exact_fractional_ramp_and_reimports_original_order() {
    let plan = resolved(
        Prescription::TimedPowerRamp {
            duration_ms: 40125,
            endpoints: PowerEndpoints::FtpBasisPoints {
                from: 5000,
                to: 8125,
            },
        },
        Some(240),
    );
    let exported = encode(WorkoutSource::Resolved(&plan)).unwrap();
    assert!(exported.notices.is_empty());
    assert_eq!(exported.xml, include_str!("fixtures/original-ramp.zwo"));
    assert!(
        exported
            .xml
            .contains("<name>Original &amp; exported</name>")
    );
    assert!(
        exported
            .xml
            .contains("<Ramp Duration=\"40.125\" PowerLow=\"0.5\" PowerHigh=\"0.8125\"/>")
    );
    let imported = decode(exported.xml.as_bytes(), "new-revision".into()).unwrap();
    assert_eq!(
        imported.workout.steps()[0].prescription,
        plan.workout().steps()[0].prescription
    );
    let sample=decode(document(r#"<SteadyState Duration="90" Power="0.65"/><IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="0.90" OffPower="0.45"/>"#).as_bytes(),"repeat".into()).unwrap();
    let settings = AthleteSettings::validate(AthleteSettingsDraft {
        revision: "profile".into(),
        ..crate::test_support::athlete(Some(240))
    })
    .unwrap();
    let output = encode(WorkoutSource::Resolved(
        &sample.workout.resolve(settings, 0, vec![]).unwrap(),
    ))
    .unwrap();
    assert_eq!(output.notices.len(), 1);
    assert_eq!(output.notices[0].field, "repeats");
    let step_lines = output
        .xml
        .lines()
        .filter(|line| line.starts_with("<SteadyState"))
        .collect::<Vec<_>>();
    assert_eq!(
        step_lines,
        vec![
            "<SteadyState Duration=\"90\" Power=\"0.65\"/>",
            "<SteadyState Duration=\"20\" Power=\"0.9\"/>",
            "<SteadyState Duration=\"40\" Power=\"0.45\"/>",
            "<SteadyState Duration=\"20\" Power=\"0.9\"/>",
            "<SteadyState Duration=\"40\" Power=\"0.45\"/>"
        ]
    );
    let imported = decode(output.xml.as_bytes(), "flattened".into()).unwrap();
    assert_eq!(imported.workout.summary().timed_ms, 210000);
    assert_eq!(imported.workout.summary().occurrences, 5);
}
#[test]
fn absolute_power_conversion_quantifies_ftp_dependency_and_never_drops_text_silently() {
    let plan = resolved(
        Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: 180,
                upper: 180,
            })),
        },
        Some(241),
    );
    let output = encode(WorkoutSource::Resolved(&plan)).unwrap();
    assert!(output.xml.contains("Power=\"0.7469\""));
    assert_eq!(output.notices.len(), 1);
    assert_eq!(output.notices[0].maximum_error_milliwatts, Some(3));
    assert_eq!(output.notices[0].step_id.as_deref(), Some("work"));
    assert_eq!(output.notices[0].occurrence, Some(0));
    assert!(output.notices[0].message.contains("receiving FTP changes"));
    let mut document = serde_json::to_value(crate::workout_document::WorkoutDocument::from(
        plan.workout(),
    ))
    .unwrap();
    document["nodes"][0]["step"]["label"] = "Push".into();
    document["nodes"][0]["step"]["notes"] = "Stay steady".into();
    document["nodes"][0]["step"]["cues"] = serde_json::json!([{"timing":"entry","text":"Go"}]);
    let authored =
        crate::workout_document::WorkoutDocument::decode_json(&document.to_string()).unwrap();
    let plan = authored
        .resolve(plan.settings().clone(), 0, vec![])
        .unwrap();
    let output = encode(WorkoutSource::Resolved(&plan)).unwrap();
    assert_eq!(
        output
            .notices
            .iter()
            .map(|notice| notice.field.as_str())
            .collect::<Vec<_>>(),
        ["label", "notes", "power"]
    );
    assert!(output.notices.iter().all(|notice|notice.step_id.as_deref()==Some("work")&&notice.occurrence==Some(0)));
    assert!(!output.xml.contains("Push"));
}
#[test]
fn exports_reject_unsupported_ends_hr_missing_basis_and_unrepresentable_relative_targets() {
    for (end, target, ftp) in [
        (EndCondition::Manual, Target::Open, Some(240)),
        (EndCondition::DistanceMm(1000000), Target::Open, Some(240)),
        (
            EndCondition::TimeMs(60000),
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 130,
                upper: 150,
            })),
            Some(240),
        ),
        (
            EndCondition::TimeMs(60000),
            Target::Power(PowerTarget::Watts(Band {
                lower: 180,
                upper: 180,
            })),
            None,
        ),
        (
            EndCondition::TimeMs(60000),
            Target::Power(PowerTarget::Watts(Band {
                lower: 5000,
                upper: 5000,
            })),
            Some(100),
        ),
    ] {
        assert!(matches!(
            encode(WorkoutSource::Resolved(&resolved(
                Prescription::Constant { end, target },
                ftp
            ))),
            Err(ZwoError::Unsupported { .. })
        ));
    }
}
#[test]
fn byte_node_and_repeat_boundaries_are_checked_before_unbounded_expansion() {
    let basic = document(r#"<SteadyState Duration="1" Power="0.5"/>"#);
    let padding = MAX_DOCUMENT_BYTES - basic.len();
    let exact = format!("{basic}{}", " ".repeat(padding));
    assert!(decode(exact.as_bytes(), "exact".into()).is_ok());
    assert!(decode(&exact.as_bytes()[..exact.len() - 1], "below".into()).is_ok());
    assert!(matches!(
        decode(format!("{exact} ").as_bytes(), "above".into()),
        Err(ZwoError::TooLarge)
    ));
    let steps = r#"<SteadyState Duration="1" Power="0.5"/>"#;
    assert!(
        decode(
            document(&steps.repeat(MAX_AUTHORED_NODES)).as_bytes(),
            "nodes".into()
        )
        .is_ok()
    );
    assert!(matches!(
        decode(
            document(&steps.repeat(MAX_AUTHORED_NODES + 1)).as_bytes(),
            "nodes".into()
        ),
        Err(ZwoError::TooLarge)
    ));
    for count in [1, 100] {
        assert!(decode(document(&format!(r#"<IntervalsT Repeat="{count}" OnDuration="1" OffDuration="1" OnPower="0.5" OffPower="0.5"/>"#)).as_bytes(),"count".into()).is_ok());
    }
    assert!(decode(document(r#"<IntervalsT Repeat="101" OnDuration="1" OffDuration="1" OnPower="0.5" OffPower="0.5"/>"#).as_bytes(),"count".into()).is_err());
    assert!(
        decode(
            format!("<!-- invalid -- comment -->{basic}").as_bytes(),
            "comment".into()
        )
        .is_err()
    );
    assert!(decode(format!("<![CDATA[ ]]>{basic}").as_bytes(), "cdata".into()).is_err());
}

#[test]
fn power_error_bound_includes_fractional_milliwatt_error_without_rounding_it_away() {
    let plan = resolved(
        Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: 180,
                upper: 180,
            })),
        },
        Some(201),
    );
    let output = encode(WorkoutSource::Resolved(&plan)).unwrap();
    assert!(output.xml.contains("Power=\"0.8955\""));
    // 0.8955 * 201 W is 179.9955 W, so the bound must cover 4.5 mW.
    assert_eq!(output.notices[0].maximum_error_milliwatts, Some(5));
}

#[test]
fn portable_relative_recipes_export_without_inventing_an_athlete_snapshot() {
    let imported=decode(document(r#"<IntervalsT Repeat="2" OnDuration="20" OffDuration="40" OnPower="0.9" OffPower="0.45"/><Ramp Duration="40.125" PowerLow="0.5" PowerHigh="0.8125"/>"#).as_bytes(),"portable".into()).unwrap();
    let output = encode(WorkoutSource::Authored(&imported.workout)).unwrap();
    assert_eq!(output.xml.matches("<SteadyState").count(), 4);
    assert!(output.xml.contains("PowerHigh=\"0.8125\""));
    assert_eq!(output.notices.len(), 1);
    assert_eq!(output.notices[0].field, "repeats");
    let absolute = resolved(
        Prescription::Constant {
            end: EndCondition::TimeMs(1000),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: 180,
                upper: 180,
            })),
        },
        Some(241),
    );
    assert!(matches!(
        encode(WorkoutSource::Authored(absolute.workout())),
        Err(ZwoError::ResolutionRequired)
    ));
}

#[test]
fn range_loss_is_quantified_separately_from_file_numeric_error() {
    let plan = resolved(
        Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: 150,
                upper: 250,
            })),
        },
        Some(241),
    );
    let output = encode(WorkoutSource::Resolved(&plan)).unwrap();
    assert!(
        output.notices[0]
            .message
            .contains("Resolved band 150–250 W becomes the selected 200 W point")
    );
    assert!(
        output.notices[0]
            .message
            .contains("removing up to 50 W of permitted range")
    );
    assert_eq!(output.notices[0].maximum_error_milliwatts, Some(6));
}
