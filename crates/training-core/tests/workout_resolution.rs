use training_core::workout::*;

fn band(lower: u32, upper: u32) -> Band {
    Band { lower, upper }
}
fn settings() -> AthleteSettingsDraft {
    AthleteSettingsDraft {
        revision: "athlete-r1".into(),
        effective_utc_ms: 100,
        ftp_watts: Some(240),
        body_weight_kg: None,
        maximum_heart_rate_bpm: Some(190),
        power_zones: vec![Zone {
            id: "power-z2".into(),
            band: ZoneBand::RelativeBasisPoints(band(6000, 7500)),
        }],
        heart_rate_zones: vec![Zone {
            id: "hr-z2".into(),
            band: ZoneBand::RelativeBasisPoints(band(7000, 8000)),
        }],
    }
}

#[test]
fn optional_body_weight_is_validated_in_kilograms() {
    for weight in [None, Some(30), Some(75), Some(250)] {
        let mut draft = settings();
        draft.body_weight_kg = weight;
        assert_eq!(
            AthleteSettings::validate(draft)
                .unwrap()
                .snapshot()
                .body_weight_kg,
            weight
        );
    }
    for weight in [0, 29, 251, u32::MAX] {
        let mut draft = settings();
        draft.body_weight_kg = Some(weight);
        let error = AthleteSettings::validate(draft).unwrap_err();
        assert_eq!(error.field, "body_weight_kg");
        assert_eq!(
            error.kind,
            ValidationErrorKind::Range {
                minimum: 30,
                maximum: 250
            }
        );
    }
}
fn workout(targets: Vec<Target>) -> Workout {
    Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "workout-r1".into(),
            name: "Original".into(),
            sport: Sport::Cycling,
        },
        nodes: targets
            .into_iter()
            .enumerate()
            .map(|(i, target)| {
                NodeDraft::Step(Step {
                    id: format!("s{i}"),
                    prescription: Prescription::Constant {
                        end: EndCondition::TimeMs(60_000),
                        target,
                    },
                    label: String::new(),
                    notes: String::new(),
                    cadence_rpm: None,
                    cues: vec![],
                })
            })
            .collect(),
    })
    .unwrap()
}
fn power(band: Band) -> Target {
    Target::Power(PowerTarget::FtpBasisPoints(band))
}
fn resolve(
    targets: Vec<Target>,
    parameters: AthleteSettingsDraft,
    selections: Vec<ErgSelection>,
) -> Result<ResolvedWorkout, ResolveError> {
    workout(targets).resolve(
        AthleteSettings::validate(parameters).unwrap(),
        100,
        selections,
    )
}

#[test]
fn immutable_resolution_preserves_fractional_targets_settings_and_original_basis() {
    let mut original = settings();
    original.ftp_watts = Some(241);
    original.maximum_heart_rate_bpm = Some(191);
    let resolved = resolve(
        vec![
            power(band(7500, 7500)),
            Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(band(7500, 7500))),
        ],
        original.clone(),
        vec![],
    )
    .unwrap();
    original.ftp_watts = Some(300);
    original.revision = "athlete-r2".into();
    assert_eq!(
        resolved.steps()[0],
        ResolvedPrescription::Constant {
            end: EndCondition::TimeMs(60_000),
            target: ResolvedTarget::Power {
                band_milliwatts: band(180_750, 180_750),
                choice: ErgChoice::Midpoint,
                setpoint_milliwatts: 180_750
            }
        }
    );
    assert_eq!(
        resolved.steps()[1],
        ResolvedPrescription::Constant {
            end: EndCondition::TimeMs(60_000),
            target: ResolvedTarget::HeartRate {
                band_millibpm: band(143_250, 143_250)
            }
        }
    );
    assert_eq!(resolved.settings().snapshot().ftp_watts, Some(241));
    assert_eq!(resolved.settings().snapshot().revision, "athlete-r1");
    assert_eq!(resolved.prepared_at_utc_ms(), 100);
    assert_eq!(resolved.algorithm_version(), 1);
    assert_eq!(
        resolved.workout().steps()[0].prescription,
        Prescription::Constant {
            end: EndCondition::TimeMs(60_000),
            target: power(band(7500, 7500))
        }
    );
    let next = resolve(vec![power(band(7500, 7500))], original, vec![]).unwrap();
    assert!(matches!(
        next.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                setpoint_milliwatts: 225_000,
                ..
            },
            ..
        }
    ));
}

#[test]
fn zones_resolve_saved_bounds_and_do_not_create_a_heart_rate_power_controller() {
    let r = resolve(
        vec![
            Target::Power(PowerTarget::Zone("power-z2".into())),
            Target::HeartRate(HeartRateTarget::Zone("hr-z2".into())),
        ],
        settings(),
        vec![],
    )
    .unwrap();
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                band_milliwatts: Band {
                    lower: 144_000,
                    upper: 180_000
                },
                setpoint_milliwatts: 162_000,
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        r.steps()[1],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::HeartRate {
                band_millibpm: Band {
                    lower: 133_000,
                    upper: 152_000
                }
            },
            ..
        }
    ));
}

#[test]
fn automatic_and_manual_setpoints_use_the_same_resolved_inclusive_band() {
    let target = Target::Power(PowerTarget::Watts(band(180, 200)));
    let automatic = resolve(vec![target.clone()], settings(), vec![]).unwrap();
    assert!(matches!(
        automatic.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                setpoint_milliwatts: 190_000,
                choice: ErgChoice::Midpoint,
                ..
            },
            ..
        }
    ));
    for value in [180_000, 185_000, 200_000] {
        let r = resolve(
            vec![target.clone()],
            settings(),
            vec![ErgSelection {
                step_id: "s0".into(),
                choice: ErgChoice::ManualMilliwatts(value),
            }],
        )
        .unwrap();
        assert_eq!(
            r.steps()[0],
            ResolvedPrescription::Constant {
                end: EndCondition::TimeMs(60_000),
                target: ResolvedTarget::Power {
                    band_milliwatts: band(180_000, 200_000),
                    setpoint_milliwatts: value,
                    choice: ErgChoice::ManualMilliwatts(value)
                }
            }
        );
    }
    for value in [179_999, 200_001] {
        assert_eq!(
            resolve(
                vec![target.clone()],
                settings(),
                vec![ErgSelection {
                    step_id: "s0".into(),
                    choice: ErgChoice::ManualMilliwatts(value)
                }]
            )
            .unwrap_err()
            .kind,
            ResolveErrorKind::SelectionOutsideBand
        );
    }
    let mut p = settings();
    p.ftp_watts = Some(1);
    let r = resolve(vec![power(band(1005, 1015))], p, vec![]).unwrap();
    // Each relative endpoint is exactly half a milliwatt: round up, then midpoint up.
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                band_milliwatts: Band {
                    lower: 101,
                    upper: 102
                },
                setpoint_milliwatts: 102,
                ..
            },
            ..
        }
    ));
}

#[test]
fn settings_are_required_only_by_used_targets_and_cannot_come_from_the_future() {
    let mut p = settings();
    p.ftp_watts = None;
    p.maximum_heart_rate_bpm = None;
    assert!(
        resolve(
            vec![Target::Open, Target::Power(PowerTarget::Watts(band(0, 0)))],
            p.clone(),
            vec![]
        )
        .is_ok()
    );
    assert_eq!(
        resolve(vec![power(band(5000, 5000))], p.clone(), vec![])
            .unwrap_err()
            .kind,
        ResolveErrorKind::MissingFtp
    );
    assert_eq!(
        resolve(
            vec![Target::Power(PowerTarget::Zone("power-z2".into()))],
            p.clone(),
            vec![]
        )
        .unwrap_err()
        .kind,
        ResolveErrorKind::MissingFtp
    );
    assert_eq!(
        resolve(
            vec![Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(band(
                7500, 7500
            )))],
            p,
            vec![]
        )
        .unwrap_err()
        .kind,
        ResolveErrorKind::MissingMaximumHeartRate
    );
    assert_eq!(
        resolve(
            vec![Target::Power(PowerTarget::Zone("unknown".into()))],
            settings(),
            vec![]
        )
        .unwrap_err()
        .kind,
        ResolveErrorKind::UnknownZone
    );
    let mut p = settings();
    p.effective_utc_ms = 101;
    assert_eq!(
        resolve(vec![Target::Open], p, vec![]).unwrap_err().kind,
        ResolveErrorKind::FutureSettings
    );
}

#[test]
fn resolved_power_ceiling_does_not_silently_clip_a_relative_target() {
    let mut p = settings();
    p.ftp_watts = Some(2000);
    let r = resolve(vec![power(band(25_000, 25_000))], p.clone(), vec![]).unwrap();
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                setpoint_milliwatts: 5_000_000,
                ..
            },
            ..
        }
    ));
    let e = resolve(vec![power(band(25_001, 25_001))], p, vec![]).unwrap_err();
    assert_eq!(e.step_id.as_deref(), Some("s0"));
    assert_eq!(e.kind, ResolveErrorKind::ResolvedTargetTooLarge);
}

#[test]
fn invalid_or_duplicate_selections_cannot_target_unrelated_steps() {
    let choice = ErgSelection {
        step_id: "s0".into(),
        choice: ErgChoice::Midpoint,
    };
    assert_eq!(
        resolve(
            vec![power(band(5000, 7500))],
            settings(),
            vec![choice.clone(), choice.clone()]
        )
        .unwrap_err()
        .kind,
        ResolveErrorKind::DuplicateSelection
    );
    assert_eq!(
        resolve(vec![Target::Open], settings(), vec![choice])
            .unwrap_err()
            .kind,
        ResolveErrorKind::SelectionNotPowerBand
    );
    assert_eq!(
        resolve(
            vec![Target::Open],
            settings(),
            vec![ErgSelection {
                step_id: "absent".into(),
                choice: ErgChoice::Midpoint
            }]
        )
        .unwrap_err()
        .kind,
        ResolveErrorKind::UnknownSelection
    );
}

#[test]
fn athlete_setting_bounds_zone_order_and_identity_are_validated_once() {
    for (ftp, valid) in [(0, false), (1, true), (2000, true), (2001, false)] {
        let mut p = settings();
        p.ftp_watts = Some(ftp);
        assert_eq!(AthleteSettings::validate(p).is_ok(), valid);
    }
    for (hr, valid) in [(0, false), (1, true), (300, true), (301, false)] {
        let mut p = settings();
        p.maximum_heart_rate_bpm = Some(hr);
        assert_eq!(AthleteSettings::validate(p).is_ok(), valid);
    }
    let mut p = settings();
    p.power_zones = vec![
        Zone {
            id: "a".into(),
            band: ZoneBand::Absolute(band(100, 200)),
        },
        Zone {
            id: "b".into(),
            band: ZoneBand::Absolute(band(200, 300)),
        },
    ];
    assert!(AthleteSettings::validate(p.clone()).is_ok());
    p.power_zones[1].band = ZoneBand::Absolute(band(199, 300));
    assert_eq!(
        AthleteSettings::validate(p.clone()).unwrap_err().kind,
        ValidationErrorKind::OverlappingZones
    );
    p.power_zones[1].band = ZoneBand::RelativeBasisPoints(band(5000, 7500));
    assert_eq!(
        AthleteSettings::validate(p.clone()).unwrap_err().kind,
        ValidationErrorKind::MixedZoneBasis
    );
    p.power_zones[1].id = "a".into();
    assert_eq!(
        AthleteSettings::validate(p).unwrap_err().kind,
        ValidationErrorKind::DuplicateId
    );
    for (count, valid) in [(32, true), (33, false)] {
        let mut p = settings();
        p.power_zones = (0..count)
            .map(|i| Zone {
                id: format!("z{i}"),
                band: ZoneBand::Absolute(band(i * 10, i * 10 + 10)),
            })
            .collect();
        assert_eq!(AthleteSettings::validate(p).is_ok(), valid);
    }
}

#[test]
fn descending_ramp_resolution_retains_endpoints_and_one_authored_context() {
    let mut document = workout(vec![Target::Open]);
    let mut source = WorkoutDraft {
        header: document.header().clone(),
        nodes: vec![NodeDraft::Step(document.steps()[0].clone())],
    };
    let NodeDraft::Step(s) = &mut source.nodes[0] else {
        unreachable!()
    };
    s.prescription = Prescription::TimedPowerRamp {
        duration_ms: 60_000,
        endpoints: PowerEndpoints::FtpBasisPoints {
            from: 10_000,
            to: 5000,
        },
    };
    document = Workout::validate(source).unwrap();
    let r = document
        .resolve(AthleteSettings::validate(settings()).unwrap(), 100, vec![])
        .unwrap();
    assert_eq!(
        r.steps(),
        &[ResolvedPrescription::TimedPowerRamp {
            duration_ms: 60_000,
            from_milliwatts: 240_000,
            to_milliwatts: 120_000
        }]
    );
}

#[test]
fn one_manual_choice_is_shared_by_repeated_occurrences_without_copying_text() {
    let sample = workout(vec![Target::Power(PowerTarget::Watts(band(180, 200)))]);
    let document = Workout::validate(WorkoutDraft {
        header: sample.header().clone(),
        nodes: vec![NodeDraft::Repeat {
            id: "repeat".into(),
            count: 100,
            children: vec![NodeDraft::Step(sample.steps()[0].clone())],
        }],
    })
    .unwrap();
    let r = document
        .resolve(
            AthleteSettings::validate(settings()).unwrap(),
            100,
            vec![ErgSelection {
                step_id: "s0".into(),
                choice: ErgChoice::ManualMilliwatts(185_000),
            }],
        )
        .unwrap();
    assert_eq!(r.workout().summary().occurrences, 100);
    assert_eq!(r.workout().steps().len(), 1);
    assert_eq!(r.steps().len(), 1);
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                setpoint_milliwatts: 185_000,
                choice: ErgChoice::ManualMilliwatts(185_000),
                ..
            },
            ..
        }
    ));
}

#[test]
fn heart_rate_zone_units_and_required_snapshots_are_independent_of_power() {
    for range in [
        ZoneBand::Absolute(band(0, 100)),
        ZoneBand::Absolute(band(1, 301)),
        ZoneBand::RelativeBasisPoints(band(99, 5000)),
        ZoneBand::RelativeBasisPoints(band(100, 10_001)),
    ] {
        let mut p = settings();
        p.heart_rate_zones[0].band = range;
        assert_eq!(
            AthleteSettings::validate(p).unwrap_err().field,
            "heart_rate_zones"
        );
    }
    let mut p = settings();
    p.maximum_heart_rate_bpm = None;
    p.heart_rate_zones[0].band = ZoneBand::Absolute(band(130, 145));
    let r = resolve(
        vec![Target::HeartRate(HeartRateTarget::Zone("hr-z2".into()))],
        p,
        vec![],
    )
    .unwrap();
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::HeartRate {
                band_millibpm: Band {
                    lower: 130_000,
                    upper: 145_000
                }
            },
            ..
        }
    ));
    let r = resolve(
        vec![Target::Power(PowerTarget::Watts(band(0, 0)))],
        settings(),
        vec![],
    )
    .unwrap();
    assert!(matches!(
        r.steps()[0],
        ResolvedPrescription::Constant {
            target: ResolvedTarget::Power {
                band_milliwatts: Band { lower: 0, upper: 0 },
                setpoint_milliwatts: 0,
                ..
            },
            ..
        }
    ));
}
