use super::*;

fn wire_step(
    index: u16,
    duration_type: u8,
    duration_value: u32,
    target_type: u8,
    lower: u32,
    upper: u32,
) -> mesgdef::WorkoutStep {
    let mut step = mesgdef::WorkoutStep::new();
    step.message_index = typedef::MessageIndex(index);
    step.duration_type = typedef::WktStepDuration(duration_type);
    step.duration_value = duration_value;
    step.target_type = typedef::WktStepTarget(target_type);
    step.target_value = 0;
    step.custom_target_value_low = lower;
    step.custom_target_value_high = upper;
    step
}
fn messages(steps: Vec<mesgdef::WorkoutStep>) -> Vec<Message> {
    let mut id = mesgdef::FileId::new();
    id.r#type = typedef::File(5);
    let mut workout = mesgdef::Workout::new();
    workout.sport = typedef::Sport(2);
    workout.num_valid_steps = steps.len() as u16;
    workout.wkt_name = "Original fixture".into();
    let mut messages = vec![Message::from(id), Message::from(workout)];
    messages.extend(steps.into_iter().map(Message::from));
    messages
}
fn bytes(messages: Vec<Message>) -> Vec<u8> {
    let mut fit = FIT {
        messages,
        ..FIT::default()
    };
    let mut cursor = Cursor::new(Vec::new());
    Encoder::new()
        .encode(&mut FromStd::new(&mut cursor), &mut fit)
        .unwrap();
    cursor.into_inner()
}
fn fixture(steps: Vec<mesgdef::WorkoutStep>) -> Vec<u8> {
    bytes(messages(steps))
}
fn import(bytes: &[u8]) -> ImportedFit {
    decode(bytes, "imported".into()).unwrap()
}

#[test]
fn original_wire_fixture_retains_units_target_bases_and_step_text() {
    let mut power = wire_step(0, 0, 60001, 4, 1150, 1180);
    power.wkt_step_name = "Warm up ä".into();
    power.notes = "Stay seated".into();
    power.secondary_target_type = typedef::WktStepTarget(3);
    power.secondary_target_value = 0;
    power.secondary_custom_target_value_low = 80;
    power.secondary_custom_target_value_high = 90;
    let file = fixture(vec![
        power,
        wire_step(1, 1, 100005, 1, 230, 250),
        wire_step(2, 5, 0, 4, 65, 76),
        wire_step(3, 0, 1000, 1, 65, 76),
    ]);
    let independent = fitparser::from_bytes(&file).unwrap();
    assert_eq!(independent.len(), 6);
    let value = import(&file);
    assert_eq!(value.workout.header().id, "imported");
    assert_eq!(value.workout.header().name, "Original fixture");
    let steps = value.workout.steps();
    assert_eq!(steps[0].label, "Warm up ä");
    assert_eq!(steps[0].notes, "Stay seated");
    assert_eq!(
        steps[0].cadence_rpm,
        Some(Band {
            lower: 80,
            upper: 90
        })
    );
    assert_eq!(
        steps[0].prescription,
        Prescription::Constant {
            end: EndCondition::TimeMs(60001),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: 150,
                upper: 180
            }))
        }
    );
    assert_eq!(
        steps[1].prescription,
        Prescription::Constant {
            end: EndCondition::DistanceMm(1000050),
            target: Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 130,
                upper: 150
            }))
        }
    );
    assert_eq!(
        steps[2].prescription,
        Prescription::Constant {
            end: EndCondition::Manual,
            target: Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: 6500,
                upper: 7600
            }))
        }
    );
    assert_eq!(
        steps[3].prescription,
        Prescription::Constant {
            end: EndCondition::TimeMs(1000),
            target: Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                lower: 6500,
                upper: 7600
            }))
        }
    );
    assert_eq!(value.notices[0].field, "file_identity");
}
#[test]
fn finite_nested_repeats_preserve_occurrences_and_reject_crossing_references() {
    let first = wire_step(0, 0, 1000, 4, 1100, 1100);
    let second = wire_step(1, 0, 2000, 4, 1200, 1200);
    let mut repeat = wire_step(2, 6, 0, 2, u32::MAX, u32::MAX);
    repeat.target_value = 2;
    let third = wire_step(3, 0, 3000, 4, 1300, 1300);
    let mut outer = wire_step(4, 6, 0, 2, u32::MAX, u32::MAX);
    outer.target_value = 2;
    let value = import(&fixture(vec![
        first.clone(),
        second.clone(),
        repeat.clone(),
        third.clone(),
        outer.clone(),
    ]));
    assert_eq!(value.workout.summary().occurrences, 10);
    assert_eq!(value.workout.summary().timed_ms, 18000);
    assert_eq!(
        value
            .workout
            .step_sequence()
            .iter()
            .map(|i| i.get())
            .collect::<Vec<_>>(),
        [0, 1, 0, 1, 2, 0, 1, 0, 1, 2]
    );
    assert!(matches!(
        &value.workout.nodes()[0],
        Node::Repeat { count: 2, .. }
    ));
    outer.duration_value = 1;
    assert!(matches!(
        decode(
            &fixture(vec![first, second, repeat, third, outer]),
            "bad".into()
        ),
        Err(FitWorkoutError::Unsupported { .. })
    ));
    let mut forward = wire_step(1, 6, 1, 2, u32::MAX, u32::MAX);
    forward.target_value = 2;
    assert!(
        decode(
            &fixture(vec![wire_step(0, 0, 1000, 2, 0, 0), forward]),
            "bad".into()
        )
        .is_err()
    );
}
#[test]
fn metadata_requires_notices_and_cadence_is_advisory() {
    let mut cadence = wire_step(0, 0, 1000, 3, 80, 90);
    cadence.intensity = typedef::Intensity(0);
    let mut data = messages(vec![cadence]);
    let mut summary = mesgdef::Workout::from(&data[1]);
    summary.wkt_description = "Original workout description".into();
    summary.sub_sport = typedef::SubSport(6);
    data[1] = Message::from(summary);
    let value = import(&bytes(data));
    assert_eq!(
        value.workout.steps()[0].cadence_rpm,
        Some(Band {
            lower: 80,
            upper: 90
        })
    );
    assert!(matches!(
        value.workout.steps()[0].prescription,
        Prescription::Constant {
            target: Target::Open,
            ..
        }
    ));
    assert_eq!(
        value
            .notices
            .iter()
            .map(|n| n.field.as_str())
            .collect::<Vec<_>>(),
        ["file_identity", "workout_metadata", "intensity"]
    );
}
#[test]
fn malformed_integrity_order_counts_indices_and_boundaries_fail() {
    let steps = vec![wire_step(0, 0, 1000, 2, 0, 0)];
    let original = fixture(steps.clone());
    for length in 0..original.len() {
        assert!(
            decode(&original[..length], "bad".into()).is_err(),
            "accepted prefix length {length}"
        );
    }
    for offset in 0..original.len() {
        for mask in [1, 0x80, 0xff] {
            let mut corrupt = original.clone();
            corrupt[offset] ^= mask;
            assert!(
                decode(&corrupt, "bad".into()).is_err(),
                "accepted corruption at byte {offset}"
            );
        }
    }
    let mut corrupt = original.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 1;
    assert!(decode(&corrupt, "bad".into()).is_err());
    let mut trailing = original.clone();
    trailing.extend(&original);
    assert!(decode(&trailing, "bad".into()).is_err());
    trailing = original.clone();
    trailing.push(0);
    assert!(decode(&trailing, "bad".into()).is_err());
    assert!(matches!(
        decode(&vec![0; MAX_DOCUMENT_BYTES + 1], "bad".into()),
        Err(FitWorkoutError::TooLarge)
    ));
    for case in 0..6 {
        let mut data = messages(steps.clone());
        match case {
            0 => data.swap(0, 1),
            1 => {
                let mut s = mesgdef::Workout::from(&data[1]);
                s.num_valid_steps = 2;
                data[1] = Message::from(s);
            }
            2 => {
                let mut s = mesgdef::WorkoutStep::from(&data[2]);
                s.message_index = typedef::MessageIndex(1);
                data[2] = Message::from(s);
            }
            3 => {
                let mut s = mesgdef::Workout::from(&data[1]);
                s.sport = typedef::Sport(1);
                data[1] = Message::from(s);
            }
            4 => data.push(data[1].clone()),
            _ => {
                let mut s = mesgdef::FileId::from(&data[0]);
                s.r#type = typedef::File(4);
                data[0] = Message::from(s);
            }
        }
        assert!(
            decode(&bytes(data), "bad".into()).is_err(),
            "accepted case {case}"
        );
    }
}
#[test]
fn unsupported_semantics_mixed_units_and_expansion_fail() {
    let original = wire_step(0, 0, 1000, 4, 1150, 1180);
    for case in 0..11 {
        let mut step = original.clone();
        match case {
            0 => step.duration_type = typedef::WktStepDuration(2),
            1 => step.target_value = 2,
            2 => step.custom_target_value_low = 900,
            3 => step.custom_target_value_high = 1100,
            4 => step.custom_target_value_low = u32::MAX,
            5 => step.equipment = typedef::WorkoutEquipment(1),
            6 => step.secondary_target_type = typedef::WktStepTarget(1),
            7 => step.secondary_target_value = 0,
            8 => step.target_type = typedef::WktStepTarget(0),
            9 => step.duration_value = 999,
            _ => step.intensity = typedef::Intensity(42),
        }
        assert!(
            decode(&fixture(vec![step]), "bad".into()).is_err(),
            "accepted case {case}"
        );
    }
    let mut repeat = wire_step(1, 6, 0, 2, u32::MAX, u32::MAX);
    repeat.target_value = 101;
    assert!(decode(&fixture(vec![original, repeat]), "bad".into()).is_err());
    let oversized = (0..=MAX_AUTHORED_NODES)
        .map(|i| wire_step(i as u16, 0, 1000, 2, 0, 0))
        .collect();
    assert!(matches!(
        decode(&fixture(oversized), "bad".into()),
        Err(FitWorkoutError::TooLarge)
    ));
}
#[test]
fn strict_field_admission_rejects_duplicates_unknowns_and_hidden_text() {
    use rustyfit::proto::{Field, Value};
    for case in 0..6 {
        let mut data = messages(vec![wire_step(0, 0, 1000, 2, 0, 0)]);
        match case {
            0 => {
                let duplicate = data[2].fields[0].clone();
                data[2].fields.push(duplicate);
            }
            1 => data[2].fields.push(Field {
                num: 100,
                base_type: typedef::FitBaseType::UINT32,
                value: Value::Uint32(1),
                is_expanded: false,
            }),
            2 => {
                let mut s = mesgdef::WorkoutStep::from(&data[2]);
                s.notes = "before\0after".into();
                data[2] = Message::from(s);
            }
            3 => {
                let mut s = mesgdef::WorkoutStep::from(&data[2]);
                s.notes = "\u{fffd}".into();
                data[2] = Message::from(s);
            }
            4 => {
                let field = data[2].fields.iter_mut().find(|f| f.num == 2).unwrap();
                field.value = Value::VecUint32(vec![1000, 2000]);
            }
            _ => {
                let field = data[2].fields.iter_mut().find(|f| f.num == 2).unwrap();
                field.base_type = typedef::FitBaseType::UINT16;
                field.value = Value::Uint16(1000);
            }
        }
        assert!(
            decode(&bytes(data), "bad".into()).is_err(),
            "accepted case {case}"
        );
    }
}
#[test]
fn exported_constant_recipes_import_without_target_or_end_loss() {
    let file = fixture(vec![
        wire_step(0, 0, 1001, 4, 1150, 1180),
        wire_step(1, 1, 100005, 1, 230, 250),
        wire_step(2, 5, 0, 4, 65, 76),
    ]);
    let workout = import(&file).workout;
    let encoded = encode(
        WorkoutSource::Authored(&workout),
        FileIdentity {
            serial_number: 1,
            created_unix_seconds: 1700000000,
        },
        FitOptions::default(),
    )
    .unwrap();
    let again = import(&encoded.bytes).workout;
    assert_eq!(workout.steps(), again.steps());
    assert!(encoded.notices.is_empty());
}
