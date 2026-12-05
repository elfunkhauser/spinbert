use super::*;
use serde_json::{Value, json};

fn original() -> Value {
    json!({
        "header":{"version":1,"id":"original-r1","name":"Original short ride","sport":"cycling"},
        "nodes":[
            {"step":{"id":"warmup","prescription":{"constant":{"end":{"time_ms":120000},"target":{"power":{"ftp_basis_points":{"lower":5000,"upper":5000}}}}},"label":"Warmup","notes":"Independent fixture","cadenceRpm":{"lower":85,"upper":95},"cues":[{"timing":"entry","text":"Start easy"},{"timing":{"at_ms":60000},"text":"Halfway"}]}},
            {"repeat":{"id":"pair","count":2,"children":[
                {"step":{"id":"work","prescription":{"timed_power_ramp":{"durationMs":40000,"endpoints":{"watts":{"from":120,"to":192}}}},"label":"Build","notes":"","cadenceRpm":null,"cues":[]}},
                {"step":{"id":"recovery","prescription":{"constant":{"end":{"time_ms":20000},"target":"open"}},"label":"","notes":"","cadenceRpm":null,"cues":[]}}
            ]}},
            {"step":{"id":"distance","prescription":{"constant":{"end":{"distance_mm":1000000},"target":{"heart_rate":{"bpm":{"lower":130,"upper":145}}}}},"label":"Distance guidance","notes":"","cadenceRpm":null,"cues":[]}},
            {"step":{"id":"manual","prescription":{"constant":{"end":"manual","target":"open"}},"label":"Finish when ready","notes":"","cadenceRpm":null,"cues":[]}}
        ]
    })
}
fn decode(value: &Value) -> Result<Workout, DocumentError> {
    WorkoutDocument::decode_json(&value.to_string())
}
#[test]
fn original_document_preserves_units_identity_repeats_text_and_all_end_conditions() {
    let value = original();
    let workout = decode(&value).unwrap();
    assert_eq!(workout.header().name, "Original short ride");
    assert_eq!(workout.header().id, "original-r1");
    assert_eq!(
        workout.summary(),
        core::Summary {
            occurrences: 7,
            timed_ms: 240000,
            distance_mm: 1000000,
            manual_occurrences: 1,
            cue_firings: 2
        }
    );
    assert_eq!(
        workout.steps()[0].prescription,
        core::Prescription::Constant {
            end: core::EndCondition::TimeMs(120000),
            target: core::Target::Power(core::PowerTarget::FtpBasisPoints(core::Band {
                lower: 5000,
                upper: 5000
            }))
        }
    );
    assert_eq!(
        workout.steps()[0].cues[1],
        core::Cue {
            timing: core::CueTiming::AtMs(60000),
            text: "Halfway".into()
        }
    );
    assert_eq!(
        workout.steps()[3].prescription,
        core::Prescription::Constant {
            end: core::EndCondition::DistanceMm(1000000),
            target: core::Target::HeartRate(core::HeartRateTarget::Bpm(core::Band {
                lower: 130,
                upper: 145
            }))
        }
    );
    let encoded = WorkoutDocument::encode_json(&workout).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), value);
    assert_eq!(WorkoutDocument::decode_json(&encoded).unwrap(), workout);
}
#[test]
fn every_target_and_endpoint_variant_maps_without_resolving_or_reinterpreting_it() {
    for (target, expected) in [
        (
            json!({"power":{"watts":{"lower":0,"upper":200}}}),
            core::Target::Power(core::PowerTarget::Watts(core::Band {
                lower: 0,
                upper: 200,
            })),
        ),
        (
            json!({"power":{"zone":"z2"}}),
            core::Target::Power(core::PowerTarget::Zone("z2".into())),
        ),
        (
            json!({"heart_rate":{"max_hr_basis_points":{"lower":7000,"upper":8000}}}),
            core::Target::HeartRate(core::HeartRateTarget::MaxHrBasisPoints(core::Band {
                lower: 7000,
                upper: 8000,
            })),
        ),
        (
            json!({"heart_rate":{"zone":"hr2"}}),
            core::Target::HeartRate(core::HeartRateTarget::Zone("hr2".into())),
        ),
    ] {
        let mut value = original();
        value["nodes"][0]["step"]["prescription"]["constant"]["target"] = target;
        let workout = decode(&value).unwrap();
        assert_eq!(
            workout.steps()[0].prescription,
            core::Prescription::Constant {
                end: core::EndCondition::TimeMs(120000),
                target: expected
            }
        );
        assert_eq!(
            serde_json::from_str::<Value>(&WorkoutDocument::encode_json(&workout).unwrap())
                .unwrap(),
            value
        );
    }
    let mut value = original();
    value["nodes"][1]["repeat"]["children"][0]["step"]["prescription"]["timed_power_ramp"]["endpoints"] =
        json!({"ftp_basis_points":{"from":10000,"to":5000}});
    let workout = decode(&value).unwrap();
    assert_eq!(
        workout.steps()[1].prescription,
        core::Prescription::TimedPowerRamp {
            duration_ms: 40000,
            endpoints: core::PowerEndpoints::FtpBasisPoints {
                from: 10000,
                to: 5000
            }
        }
    );
    assert_eq!(
        serde_json::from_str::<Value>(&WorkoutDocument::encode_json(&workout).unwrap()).unwrap(),
        value
    );
}
#[test]
fn unsupported_versions_conditions_unknown_fields_and_invalid_numbers_fail_closed() {
    let mut mutations = Vec::new();
    let mut value = original();
    value["header"]["version"] = json!(2);
    mutations.push(value);
    let mut value = original();
    value["header"]["sport"] = json!("running");
    mutations.push(value);
    let mut value = original();
    value["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["header"]["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["cadenceRpm"]["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["cues"][0]["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["nodes"][1]["repeat"]["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["prescription"]["constant"]["end"] = json!({"until_hr":140});
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["prescription"]["constant"]["extra"] = json!(true);
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["prescription"]["constant"]["end"] = json!({"time_ms":-1});
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["prescription"]["constant"]["end"] = json!({"time_ms":1000.5});
    mutations.push(value);
    let mut value = original();
    value["nodes"][0]["step"]["prescription"]["constant"]["target"] =
        json!({"power":{"watts":{"lower":200,"upper":100}}});
    mutations.push(value);
    let mut value = original();
    value["nodes"][1]["repeat"]["count"] = json!(0);
    mutations.push(value);
    let mut value = original();
    value["nodes"][2]["step"]["id"] = json!("warmup");
    mutations.push(value);
    for value in mutations {
        assert!(decode(&value).is_err(), "accepted {value}");
    }
    for document in [
        "{}",
        "[]",
        "null",
        "NaN",
        "Infinity",
        "{\"header\":null,\"header\":null,\"nodes\":[]}",
    ] {
        assert!(WorkoutDocument::decode_json(document).is_err());
    }
    let mut value = original();
    value["header"]["version"] = json!(2);
    assert!(matches!(
        decode(&value),
        Err(DocumentError::Validation(core::ValidationError {
            kind: core::ValidationErrorKind::UnsupportedVersion,
            ..
        }))
    ));
}
#[test]
fn bytes_and_recursion_are_bounded_before_core_validation() {
    let document = original().to_string();
    let padded = format!(
        "{document}{}",
        " ".repeat(core::MAX_DOCUMENT_BYTES - document.len())
    );
    assert!(WorkoutDocument::decode_json(&padded).is_ok());
    assert_eq!(
        WorkoutDocument::decode_json(&(padded + " ")),
        Err(DocumentError::TooLarge)
    );
    let mut value = original();
    let mut node = value["nodes"][0].take();
    for depth in 0..5 {
        node = json!({"repeat":{"id":format!("repeat-{depth}"),"count":1,"children":[node]}});
    }
    value["nodes"] = json!([node]);
    assert!(matches!(decode(&value), Err(DocumentError::Validation(_))));
    let deeply_nested = format!(
        "{{\"header\":{},\"nodes\":[{}{}{}]}}",
        original()["header"],
        "{\"repeat\":{\"id\":\"r\",\"count\":1,\"children\":[".repeat(200),
        original()["nodes"][0],
        "]}}".repeat(200)
    );
    assert_eq!(
        WorkoutDocument::decode_json(&deeply_nested),
        Err(DocumentError::MalformedDocument)
    );
}
#[test]
fn escaped_output_cannot_exceed_the_wire_limit_even_for_a_valid_core_value() {
    let mut value = original();
    let base = value["nodes"][3].clone();
    let nodes = (0..50)
        .map(|index| {
            let mut node = base.clone();
            node["step"]["id"] = json!(format!("step-{index}"));
            node["step"]["notes"] = json!("\u{0001}".repeat(4096));
            node
        })
        .collect::<Vec<_>>();
    value["nodes"] = json!(nodes);
    let document: WorkoutDocument = serde_json::from_value(value).unwrap();
    let workout = document.into_core().unwrap();
    assert_eq!(
        WorkoutDocument::encode_json(&workout),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(workout.steps().len(), 50);
}
