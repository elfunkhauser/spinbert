mod common;

use common::constant as step;
use training_core::workout::*;

fn timed(id: &str, ms: u64) -> NodeDraft {
    step(id, EndCondition::TimeMs(ms), Target::Open)
}
fn repeat(id: &str, count: u32, children: Vec<NodeDraft>) -> NodeDraft {
    NodeDraft::Repeat {
        id: id.into(),
        count,
        children,
    }
}
fn draft(nodes: Vec<NodeDraft>) -> WorkoutDraft {
    WorkoutDraft {
        header: Header {
            version: 1,
            id: "test".into(),
            name: "Training".into(),
            sport: Sport::Cycling,
        },
        nodes,
    }
}
fn validate(nodes: Vec<NodeDraft>) -> Result<Workout, ValidationError> {
    Workout::validate(draft(nodes))
}

#[test]
fn original_warmup_example_retains_authoring_units_and_finite_duration() {
    let relative = |id, ms, basis| {
        step(
            id,
            EndCondition::TimeMs(ms),
            Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: basis,
                upper: basis,
            })),
        )
    };
    let workout = validate(vec![
        relative("warm", 120_000, 5000),
        relative("work", 180_000, 7500),
        step(
            "recover",
            EndCondition::TimeMs(60_000),
            Target::Power(PowerTarget::Watts(Band {
                lower: 100,
                upper: 100,
            })),
        ),
        relative("cool", 120_000, 4000),
    ])
    .unwrap();
    assert_eq!(
        workout.summary(),
        Summary {
            occurrences: 4,
            timed_ms: 480_000,
            ..Summary::default()
        }
    );
    assert_eq!(workout.steps().len(), 4);
    assert_eq!(workout.header().name, "Training");
    assert_eq!(
        workout.steps()[0].prescription,
        Prescription::Constant {
            end: EndCondition::TimeMs(120_000),
            target: Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: 5000,
                upper: 5000
            }))
        }
    );
}

#[test]
fn nested_repeats_count_occurrences_without_copying_authored_steps() {
    let workout = validate(vec![repeat(
        "outer",
        2,
        vec![
            timed("a", 20_000),
            repeat("inner", 3, vec![timed("b", 10_000)]),
        ],
    )])
    .unwrap();
    assert_eq!(
        workout.summary(),
        Summary {
            occurrences: 8,
            timed_ms: 100_000,
            ..Summary::default()
        }
    );
    assert_eq!(workout.steps().len(), 2);
    let Node::Repeat {
        count, children, ..
    } = &workout.nodes()[0]
    else {
        panic!("repeat lost")
    };
    assert_eq!(*count, 2);
    let Node::Step(index) = children[0] else {
        panic!("step lost")
    };
    assert_eq!(workout.steps()[index.get()].id, "a");
    let Node::Repeat {
        count, children, ..
    } = &children[1]
    else {
        panic!("nested repeat lost")
    };
    assert_eq!(*count, 3);
    let Node::Step(index) = children[0] else {
        panic!("step lost")
    };
    assert_eq!(workout.steps()[index.get()].id, "b");
}

#[test]
fn manual_and_distance_ends_do_not_invent_duration() {
    let workout = validate(vec![
        step("open", EndCondition::Manual, Target::Open),
        step("km", EndCondition::DistanceMm(1_000_000), Target::Open),
    ])
    .unwrap();
    assert_eq!(
        workout.summary(),
        Summary {
            occurrences: 2,
            distance_mm: 1_000_000,
            manual_occurrences: 1,
            ..Summary::default()
        }
    );
    for (value, valid) in [
        (0, false),
        (1, true),
        (1_000_000_000, true),
        (1_000_000_001, false),
    ] {
        assert_eq!(
            validate(vec![step(
                "d",
                EndCondition::DistanceMm(value),
                Target::Open
            )])
            .is_ok(),
            valid
        );
    }
    assert!(
        validate(vec![repeat(
            "distance",
            5,
            vec![step(
                "d",
                EndCondition::DistanceMm(1_000_000_000),
                Target::Open
            )]
        )])
        .is_ok()
    );
    assert_eq!(
        validate(vec![repeat(
            "distance",
            6,
            vec![step(
                "d",
                EndCondition::DistanceMm(1_000_000_000),
                Target::Open
            )]
        )])
        .unwrap_err()
        .field,
        "distance_mm"
    );
}

#[test]
fn duration_boundaries_apply_to_steps_and_expanded_totals() {
    for (ms, valid) in [
        (999, false),
        (1000, true),
        (86_400_000, true),
        (86_400_001, false),
    ] {
        assert_eq!(validate(vec![timed("s", ms)]).is_ok(), valid);
    }
    assert!(validate(vec![timed("a", 43_200_000), timed("b", 43_200_000)]).is_ok());
    assert_eq!(
        validate(vec![timed("a", 43_200_000), timed("b", 43_200_001)])
            .unwrap_err()
            .field,
        "timed_ms"
    );
    assert_eq!(
        validate(vec![repeat("r", 100, vec![timed("s", 86_400_000)])])
            .unwrap_err()
            .field,
        "timed_ms"
    );
}

#[test]
fn target_and_advisory_bands_have_distinct_units_and_bounds() {
    let cases = [
        (
            Target::Power(PowerTarget::Watts(Band {
                lower: 0,
                upper: 5000,
            })),
            true,
        ),
        (
            Target::Power(PowerTarget::Watts(Band {
                lower: 0,
                upper: 5001,
            })),
            false,
        ),
        (
            Target::Power(PowerTarget::Watts(Band {
                lower: 200,
                upper: 100,
            })),
            false,
        ),
        (
            Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: 0,
                upper: 100_000,
            })),
            true,
        ),
        (
            Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: 0,
                upper: 100_001,
            })),
            false,
        ),
        (
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 1,
                upper: 300,
            })),
            true,
        ),
        (
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 0,
                upper: 300,
            })),
            false,
        ),
        (
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: 1,
                upper: 301,
            })),
            false,
        ),
        (
            Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                lower: 100,
                upper: 10_000,
            })),
            true,
        ),
        (
            Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                lower: 99,
                upper: 10_000,
            })),
            false,
        ),
        (
            Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                lower: 100,
                upper: 10_001,
            })),
            false,
        ),
        (Target::Power(PowerTarget::Zone("zone-2".into())), true),
        (Target::Power(PowerTarget::Zone(" ".into())), false),
    ];
    for (target, valid) in cases {
        assert_eq!(
            validate(vec![step("s", EndCondition::Manual, target)]).is_ok(),
            valid
        );
    }
    for (band, valid) in [
        (
            Band {
                lower: 1,
                upper: 250,
            },
            true,
        ),
        (
            Band {
                lower: 0,
                upper: 250,
            },
            false,
        ),
        (
            Band {
                lower: 1,
                upper: 251,
            },
            false,
        ),
    ] {
        let mut node = timed("s", 1000);
        let NodeDraft::Step(step) = &mut node else {
            unreachable!()
        };
        step.cadence_rpm = Some(band);
        assert_eq!(validate(vec![node]).is_ok(), valid);
    }
}

#[test]
fn ramp_shape_preserves_direction_and_rejects_invalid_endpoints() {
    for (endpoints, valid) in [
        (PowerEndpoints::Watts { from: 5000, to: 0 }, true),
        (PowerEndpoints::Watts { from: 0, to: 5001 }, false),
        (
            PowerEndpoints::FtpBasisPoints {
                from: 100_000,
                to: 0,
            },
            true,
        ),
        (
            PowerEndpoints::FtpBasisPoints {
                from: 0,
                to: 100_001,
            },
            false,
        ),
    ] {
        let NodeDraft::Step(mut s) = timed("s", 1000) else {
            unreachable!()
        };
        s.prescription = Prescription::TimedPowerRamp {
            duration_ms: 1000,
            endpoints,
        };
        assert_eq!(validate(vec![NodeDraft::Step(s)]).is_ok(), valid);
    }
}

#[test]
fn empty_documents_unknown_versions_and_duplicate_node_ids_fail_with_paths() {
    assert_eq!(
        validate(vec![]).unwrap_err().kind,
        ValidationErrorKind::Empty
    );
    let mut doc = draft(vec![timed("s", 1000)]);
    doc.header.version = 2;
    assert_eq!(
        Workout::validate(doc).unwrap_err().kind,
        ValidationErrorKind::UnsupportedVersion
    );
    assert_eq!(
        validate(vec![repeat("r", 1, vec![])]).unwrap_err().field,
        "nodes"
    );
    let err = validate(vec![repeat(
        "r",
        1,
        vec![timed("a", 1000), timed("a", 1000)],
    )])
    .unwrap_err();
    assert_eq!(
        err,
        ValidationError {
            path: vec![0, 1],
            field: "id",
            kind: ValidationErrorKind::DuplicateId
        }
    );
    assert_eq!(
        validate(vec![repeat("same", 1, vec![timed("same", 1000)])])
            .unwrap_err()
            .kind,
        ValidationErrorKind::DuplicateId
    );
}

#[test]
fn repeats_and_document_nodes_are_bounded_before_expansion() {
    for (count, valid) in [(0, false), (1, true), (100, true), (101, false)] {
        assert_eq!(
            validate(vec![repeat("r", count, vec![timed("s", 1000)])]).is_ok(),
            valid
        );
    }
    for (depth, valid) in [(4, true), (5, false)] {
        let mut node = timed("s", 1000);
        for i in 0..depth {
            node = repeat(&format!("r{i}"), 1, vec![node]);
        }
        assert_eq!(validate(vec![node]).is_ok(), valid);
    }
    for (count, valid) in [(128, true), (129, false)] {
        let nodes = (0..count).map(|i| timed(&format!("s{i}"), 1000)).collect();
        assert_eq!(validate(vec![repeat("r", 64, nodes)]).is_ok(), valid);
    }
    for (count, valid) in [(2048, true), (2049, false)] {
        let nodes = (0..count)
            .map(|i| step(&format!("s{i}"), EndCondition::Manual, Target::Open))
            .collect();
        assert_eq!(validate(nodes).is_ok(), valid);
    }
}

#[test]
fn text_limits_count_unicode_scalars_but_ids_and_budget_count_bytes() {
    for (count, valid) in [(120, true), (121, false)] {
        let mut doc = draft(vec![timed("s", 1000)]);
        doc.header.name = "é".repeat(count);
        assert_eq!(Workout::validate(doc).is_ok(), valid);
    }
    for (count, valid) in [(64, true), (65, false)] {
        assert_eq!(
            validate(vec![timed(&"é".repeat(count), 1000)]).is_ok(),
            valid
        );
    }
    for (count, valid) in [(4096, true), (4097, false)] {
        let NodeDraft::Step(mut s) = timed("s", 1000) else {
            unreachable!()
        };
        s.notes = "x".repeat(count);
        assert_eq!(validate(vec![NodeDraft::Step(s)]).is_ok(), valid);
    }
    for (count, valid) in [(255, true), (256, false)] {
        let nodes = (0..count)
            .map(|i| {
                let NodeDraft::Step(mut s) = timed(&format!("s{i}"), 1000) else {
                    unreachable!()
                };
                s.notes = "x".repeat(4096);
                NodeDraft::Step(s)
            })
            .collect();
        assert_eq!(validate(nodes).is_ok(), valid);
    }
}

#[test]
fn cue_offsets_counts_and_expansion_are_bounded_without_copying_text() {
    for (at, valid) in [(0, true), (999, true), (1000, false)] {
        let NodeDraft::Step(mut s) = timed("s", 1000) else {
            unreachable!()
        };
        s.cues.push(Cue {
            timing: CueTiming::AtMs(at),
            text: "Go".into(),
        });
        assert_eq!(validate(vec![NodeDraft::Step(s)]).is_ok(), valid);
    }
    let NodeDraft::Step(mut open) = step("s", EndCondition::Manual, Target::Open) else {
        unreachable!()
    };
    open.cues.push(Cue {
        timing: CueTiming::AtMs(0),
        text: "Go".into(),
    });
    assert_eq!(
        validate(vec![NodeDraft::Step(open)]).unwrap_err().kind,
        ValidationErrorKind::InvalidCueOffset
    );
    let with_cues = |id: String, count| {
        let NodeDraft::Step(mut s) = timed(&id, 1000) else {
            unreachable!()
        };
        s.cues = (0..count)
            .map(|_| Cue {
                timing: CueTiming::Entry,
                text: "Go".into(),
            })
            .collect();
        NodeDraft::Step(s)
    };
    assert!(validate(vec![with_cues("s".into(), 16)]).is_ok());
    assert!(validate(vec![with_cues("s".into(), 17)]).is_err());
    for (steps, valid) in [(16, true), (17, false)] {
        assert_eq!(
            validate((0..steps).map(|i| with_cues(format!("s{i}"), 16)).collect()).is_ok(),
            valid
        );
    }
    for (count, valid) in [(32, true), (33, false)] {
        let nodes = (0..16).map(|i| with_cues(format!("s{i}"), 16)).collect();
        assert_eq!(validate(vec![repeat("r", count, nodes)]).is_ok(), valid);
    }
}

#[test]
fn metadata_and_text_budget_boundaries_are_exact() {
    for (length, valid) in [(120, true), (121, false)] {
        let NodeDraft::Step(mut s) = timed("s", 1000) else {
            unreachable!()
        };
        s.label = "é".repeat(length);
        assert_eq!(validate(vec![NodeDraft::Step(s)]).is_ok(), valid);
    }
    for (length, valid) in [(512, true), (513, false)] {
        let NodeDraft::Step(mut s) = timed("s", 1000) else {
            unreachable!()
        };
        s.cues.push(Cue {
            timing: CueTiming::Entry,
            text: "é".repeat(length),
        });
        assert_eq!(validate(vec![NodeDraft::Step(s)]).is_ok(), valid);
    }
    for blank in ["", "   "] {
        let mut document = draft(vec![timed("s", 1000)]);
        document.header.name = blank.into();
        assert_eq!(Workout::validate(document).unwrap_err().field, "name");
        assert_eq!(validate(vec![timed(blank, 1000)]).unwrap_err().field, "id");
    }
    // Header text is 12 bytes, s0..s255 are 914 bytes, then 255 full notes.
    // The final 3170 bytes bring authored text to exactly 1 MiB.
    for (last_note, valid) in [(3170, true), (3171, false)] {
        let nodes = (0..256)
            .map(|i| {
                let NodeDraft::Step(mut s) = timed(&format!("s{i}"), 1000) else {
                    unreachable!()
                };
                s.notes = "x".repeat(if i == 255 { last_note } else { 4096 });
                NodeDraft::Step(s)
            })
            .collect();
        assert_eq!(validate(nodes).is_ok(), valid);
    }
}
