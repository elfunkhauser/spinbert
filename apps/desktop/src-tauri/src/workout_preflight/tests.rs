use super::*;
use training_core::{ftms::control::Features, workout::*};

fn prepare(target: Target, ftp: u32, choice: Option<ErgChoice>, repeat: u32) -> ResolvedWorkout {
    let step = NodeDraft::Step(Step {
        id: "original-step".into(),
        prescription: Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target,
        },
        label: "Original".into(),
        notes: String::new(),
        cadence_rpm: None,
        cues: vec![],
    });
    Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "original-r1".into(),
            name: "Original preview".into(),
            sport: Sport::Cycling,
        },
        nodes: vec![NodeDraft::Repeat {
            id: "repeat".into(),
            count: repeat,
            children: vec![step],
        }],
    })
    .unwrap()
    .resolve(
        AthleteSettings::validate(crate::test_support::athlete(Some(ftp))).unwrap(),
        0,
        choice
            .into_iter()
            .map(|choice| ErgSelection {
                step_id: "original-step".into(),
                choice,
            })
            .collect(),
    )
    .unwrap()
}
fn capabilities(minimum: i16, maximum: i16, increment: u16) -> Capabilities {
    Capabilities {
        features: Features {
            measurement_bits: 0,
            target_bits: 1 << 3,
        },
        power_range: Some(PowerRange {
            minimum_watts: minimum,
            maximum_watts: maximum,
            increment_watts: increment,
        }),
        inclination_range: None,
        simulation_limits: None,
        resistance_limits: None,
    }
}
#[test]
fn preflight_retains_fractional_original_values_and_reports_the_proposed_change_once_per_authored_step()
 {
    let plan = prepare(
        Target::Power(PowerTarget::FtpBasisPoints(Band {
            lower: 7500,
            upper: 7500,
        })),
        241,
        None,
        100,
    );
    let before = plan.clone();
    let preview = preview_workout(&plan, capabilities(50, 600, 1)).unwrap();
    assert!(preview.requires_approximation());
    assert_eq!(preview.maximum_error_milliwatts(), 250);
    assert_eq!(preview.steps().len(), 1);
    assert_eq!(plan.occurrences().len(), 100);
    let StepPowerPreview::Point(point) = &preview.steps()[0] else {
        panic!()
    };
    assert_eq!(
        point.power,
        CommandPowerPreview {
            requested_milliwatts: 180750,
            command_watts: 181,
            error_milliwatts: 250
        }
    );
    assert!(point.outside_authored_band);
    assert_eq!(
        point.resolved_band_milliwatts,
        BandDocument {
            lower: 180750,
            upper: 180750
        }
    );
    assert_eq!(plan, before);
}
#[test]
fn automatic_and_manual_band_selections_share_the_same_command_preview_policy() {
    let target = Target::Power(PowerTarget::Watts(Band {
        lower: 180,
        upper: 200,
    }));
    let auto = preview_workout(
        &prepare(target.clone(), 240, None, 1),
        capabilities(50, 600, 10),
    )
    .unwrap();
    assert!(!auto.requires_approximation());
    let selected = preview_workout(
        &prepare(target, 240, Some(ErgChoice::ManualMilliwatts(185000)), 1),
        capabilities(50, 600, 10),
    )
    .unwrap();
    assert_eq!(selected.maximum_error_milliwatts(), 5000);
    let StepPowerPreview::Point(point) = &selected.steps()[0] else {
        panic!()
    };
    assert_eq!(point.choice, ErgChoiceDocument::ManualMilliwatts(185000));
    assert_eq!(point.power.command_watts, 190);
    assert!(!point.outside_authored_band);
}
#[test]
fn a_range_or_feature_problem_is_explicit_and_does_not_clamp_or_invent_readiness() {
    let plan = prepare(
        Target::Power(PowerTarget::Watts(Band { lower: 0, upper: 0 })),
        240,
        None,
        1,
    );
    let error = preview_workout(&plan, capabilities(50, 600, 1)).unwrap_err();
    assert_eq!(error.kind, PreflightErrorKind::OutOfRange);
    assert_eq!(error.step_id.as_deref(), Some("original-step"));
    let mut no_feature = capabilities(0, 600, 1);
    no_feature.features.target_bits = 0;
    assert_eq!(
        preview_workout(&plan, no_feature).unwrap_err().kind,
        PreflightErrorKind::PowerUnsupported
    );
    let mut no_range = capabilities(0, 600, 1);
    no_range.power_range = None;
    assert_eq!(
        preview_workout(&plan, no_range).unwrap_err().kind,
        PreflightErrorKind::PowerRangeUnavailable
    );
    assert_eq!(
        preview_workout(&plan, capabilities(0, 600, 0))
            .unwrap_err()
            .kind,
        PreflightErrorKind::InvalidRange
    );
    let valid_zero = preview_workout(&plan, capabilities(0, 600, 1)).unwrap();
    assert!(!valid_zero.requires_approximation());
}
#[test]
fn guidance_steps_do_not_create_power_previews_and_serialization_keeps_explicit_units() {
    let plan = prepare(Target::Open, 240, None, 1);
    let preview = preview_workout(&plan, capabilities(0, 600, 1)).unwrap();
    assert!(preview.steps().is_empty());
    assert!(!preview.requires_approximation());
    assert_eq!(
        serde_json::to_value(preview).unwrap(),
        serde_json::json!({"range":{"minimumWatts":0,"maximumWatts":600,"incrementWatts":1},"steps":[],"maximumErrorMilliwatts":0})
    );
}

#[test]
fn ramp_preflight_reports_the_interior_error_even_when_both_endpoint_commands_are_exact() {
    for (from, to) in [(100, 200), (200, 100)] {
        let settings = prepare(Target::Open, 240, None, 1).settings().clone();
        let workout = Workout::validate(WorkoutDraft {
            header: Header {
                version: 1,
                id: "original-ramp".into(),
                name: "Original ramp preview".into(),
                sport: Sport::Cycling,
            },
            nodes: vec![NodeDraft::Step(Step {
                id: "ramp".into(),
                prescription: Prescription::TimedPowerRamp {
                    duration_ms: 60000,
                    endpoints: PowerEndpoints::Watts { from, to },
                },
                label: String::new(),
                notes: String::new(),
                cadence_rpm: None,
                cues: vec![],
            })],
        })
        .unwrap()
        .resolve(settings, 0, vec![])
        .unwrap();
        let preview = preview_workout(&workout, capabilities(0, 600, 5)).unwrap();
        assert_eq!(preview.maximum_error_milliwatts(), 2500);
        assert!(preview.requires_approximation());
        let StepPowerPreview::Ramp(ramp) = &preview.steps()[0] else {
            panic!()
        };
        assert_eq!(ramp.from.command_watts, i16::try_from(from).unwrap());
        assert_eq!(ramp.to.command_watts, i16::try_from(to).unwrap());
        assert_eq!(ramp.from.error_milliwatts, 0);
        assert_eq!(ramp.to.error_milliwatts, 0);
        assert_eq!(ramp.maximum_error_milliwatts, 2500);
    }
}
