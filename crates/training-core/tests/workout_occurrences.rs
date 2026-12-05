mod common;

use training_core::workout::*;

fn step(id: &str, prescription: Prescription) -> NodeDraft {
    NodeDraft::Step(Step {
        label: format!("Label {id}"),
        notes: "Original authoring text".into(),
        ..common::step(id, prescription)
    })
}
fn timed(id: &str, duration_ms: u64, watts: u32) -> NodeDraft {
    step(
        id,
        Prescription::Constant {
            end: EndCondition::TimeMs(duration_ms),
            target: common::power(watts),
        },
    )
}
fn prepare(nodes: Vec<NodeDraft>) -> ResolvedWorkout {
    Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "original-revision".into(),
            name: "Original intervals".into(),
            sport: Sport::Cycling,
        },
        nodes,
    })
    .unwrap()
    .resolve(
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: "athlete".into(),
            effective_utc_ms: 0,
            ftp_watts: Some(240),
            body_weight_kg: None,
            maximum_heart_rate_bpm: None,
            power_zones: vec![],
            heart_rate_zones: vec![],
        })
        .unwrap(),
        100,
        vec![],
    )
    .unwrap()
}
#[test]
fn repeated_pairs_retain_the_order_and_source_steps() {
    let plan = prepare(vec![NodeDraft::Repeat {
        id: "pair".into(),
        count: 3,
        children: vec![timed("work", 30000, 264), timed("recovery", 60000, 120)],
    }]);
    let values = plan
        .occurrences()
        .iter()
        .map(|occurrence| {
            (
                plan.workout().steps()[occurrence.get()].id.as_str(),
                plan.steps()[occurrence.get()].power_milliwatts_at(0),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        vec![
            ("work", Some(264000)),
            ("recovery", Some(120000)),
            ("work", Some(264000)),
            ("recovery", Some(120000)),
            ("work", Some(264000)),
            ("recovery", Some(120000))
        ]
    );
    assert_eq!(plan.workout().summary().timed_ms, 270000);
    assert_eq!(plan.workout().steps().len(), 2);
    assert_eq!(plan.steps().len(), 2);
}
#[test]
fn nested_repeats_expand_in_order_without_repeating_authored_steps() {
    let plan = prepare(vec![NodeDraft::Repeat {
        id: "outer".into(),
        count: 2,
        children: vec![
            timed("a", 20000, 200),
            NodeDraft::Repeat {
                id: "inner".into(),
                count: 3,
                children: vec![timed("b", 10000, 100)],
            },
        ],
    }]);
    let values = plan
        .occurrences()
        .iter()
        .map(|occurrence| plan.workout().steps()[occurrence.get()].id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(values, ["a", "b", "b", "b", "a", "b", "b", "b"]);
    assert_eq!(plan.workout().summary().timed_ms, 100000);
    assert_eq!(plan.steps().len(), 2);
}
#[test]
fn largest_legal_expansion_keeps_only_two_authored_steps() {
    let plan = prepare(vec![NodeDraft::Repeat {
        id: "outer".into(),
        count: 64,
        children: vec![NodeDraft::Repeat {
            id: "inner".into(),
            count: 64,
            children: vec![timed("a", 1000, 100), timed("b", 1000, 200)],
        }],
    }]);
    assert_eq!(plan.occurrences().len(), 8192);
    assert_eq!(plan.steps().len(), 2);
    let last = &plan.occurrences()[8191];
    assert_eq!(plan.workout().steps()[last.get()].id, "b");
}
#[test]
fn ramps_interpolate_current_time_in_both_directions_and_never_emit_an_expired_endpoint() {
    for (from, to, expected) in [
        (120000, 240000, [120000, 120002, 180000, 239998]),
        (240000, 120000, [240000, 239998, 180000, 120002]),
    ] {
        let ramp = ResolvedPrescription::TimedPowerRamp {
            duration_ms: 60000,
            from_milliwatts: from,
            to_milliwatts: to,
        };
        assert_eq!(
            [0, 1, 30000, 59999].map(|time| ramp.power_milliwatts_at(time).unwrap()),
            expected
        );
        assert_eq!(ramp.power_milliwatts_at(60000), None);
        assert_eq!(ramp.power_milliwatts_at(u64::MAX), None);
    }
    for (from, to) in [(100, 101), (101, 100)] {
        assert_eq!(
            ResolvedPrescription::TimedPowerRamp {
                duration_ms: 1000,
                from_milliwatts: from,
                to_milliwatts: to
            }
            .power_milliwatts_at(500),
            Some(101)
        );
    }
    let wide = ResolvedPrescription::TimedPowerRamp {
        duration_ms: u64::MAX,
        from_milliwatts: u32::MAX,
        to_milliwatts: u32::MAX,
    };
    assert_eq!(wide.power_milliwatts_at(u64::MAX - 1), Some(u32::MAX));
}
#[test]
fn resolved_ftp_ramps_and_guidance_retain_missing_vs_zero_power() {
    let plan = prepare(vec![
        step(
            "ramp",
            Prescription::TimedPowerRamp {
                duration_ms: 60000,
                endpoints: PowerEndpoints::FtpBasisPoints {
                    from: 5000,
                    to: 10000,
                },
            },
        ),
        timed("zero", 1000, 0),
        step(
            "hr",
            Prescription::Constant {
                end: EndCondition::Manual,
                target: Target::HeartRate(HeartRateTarget::Bpm(Band {
                    lower: 130,
                    upper: 145,
                })),
            },
        ),
        step(
            "open",
            Prescription::Constant {
                end: EndCondition::DistanceMm(1000000),
                target: Target::Open,
            },
        ),
    ]);
    assert_eq!(plan.steps()[0].power_milliwatts_at(30000), Some(180000));
    assert_eq!(plan.steps()[1].power_milliwatts_at(999), Some(0));
    assert_eq!(plan.steps()[1].power_milliwatts_at(1000), None);
    assert_eq!(plan.steps()[2].power_milliwatts_at(u64::MAX), None);
    assert_eq!(plan.steps()[3].power_milliwatts_at(1000), None);
}
