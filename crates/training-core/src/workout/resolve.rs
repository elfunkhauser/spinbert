use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErgChoice {
    #[default]
    Midpoint,
    ManualMilliwatts(u32),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErgSelection {
    pub step_id: String,
    pub choice: ErgChoice,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedTarget {
    Open,
    Power {
        band_milliwatts: Band,
        choice: ErgChoice,
        setpoint_milliwatts: u32,
    },
    HeartRate {
        band_millibpm: Band,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedPrescription {
    Constant {
        end: EndCondition,
        target: ResolvedTarget,
    },
    TimedPowerRamp {
        duration_ms: u64,
        from_milliwatts: u32,
        to_milliwatts: u32,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWorkout {
    workout: Workout,
    settings: AthleteSettings,
    prepared_at_utc_ms: i64,
    algorithm_version: u16,
    heart_rate_mode: bool,
    steps: Vec<ResolvedPrescription>,
    occurrences: Vec<StepIndex>,
}
impl ResolvedWorkout {
    pub fn occurrences(&self) -> &[StepIndex] {
        &self.occurrences
    }
    pub fn workout(&self) -> &Workout {
        &self.workout
    }
    pub fn settings(&self) -> &AthleteSettings {
        &self.settings
    }
    pub fn prepared_at_utc_ms(&self) -> i64 {
        self.prepared_at_utc_ms
    }
    pub fn algorithm_version(&self) -> u16 {
        self.algorithm_version
    }
    pub fn heart_rate_mode(&self) -> bool {
        self.heart_rate_mode
    }
    pub fn steps(&self) -> &[ResolvedPrescription] {
        &self.steps
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveErrorKind {
    FutureSettings,
    ArithmeticOverflow,
    MissingFtp,
    MissingMaximumHeartRate,
    UnsupportedHeartRateConversion,
    UnknownZone,
    ResolvedTargetTooLarge,
    SelectionOutsideBand,
    UnknownSelection,
    DuplicateSelection,
    SelectionNotPowerBand,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveError {
    pub step_id: Option<String>,
    pub kind: ResolveErrorKind,
}

fn scaled(band: Band, base: u32, relative: bool, maximum: u32) -> Result<Band, ResolveErrorKind> {
    let value = |n| {
        let numerator = u64::from(n)
            .checked_mul(u64::from(base))
            .ok_or(ResolveErrorKind::ArithmeticOverflow)?;
        let result = if relative {
            numerator
                .checked_add(5000)
                .ok_or(ResolveErrorKind::ArithmeticOverflow)?
                / 10_000
        } else {
            numerator
        };
        if result > u64::from(maximum) {
            Err(ResolveErrorKind::ResolvedTargetTooLarge)
        } else {
            Ok(result as u32)
        }
    };
    Ok(Band {
        lower: value(band.lower)?,
        upper: value(band.upper)?,
    })
}
fn power(target: &PowerTarget, settings: &AthleteSettingsDraft) -> Result<Band, ResolveErrorKind> {
    match target {
        PowerTarget::Watts(band) => scaled(*band, 1000, false, MAX_POWER_WATTS * 1000),
        PowerTarget::FtpBasisPoints(band) => scaled(
            *band,
            settings.ftp_watts.ok_or(ResolveErrorKind::MissingFtp)? * 1000,
            true,
            MAX_POWER_WATTS * 1000,
        ),
        PowerTarget::Zone(id) => match settings
            .power_zones
            .iter()
            .find(|z| z.id == *id)
            .ok_or(ResolveErrorKind::UnknownZone)?
            .band
        {
            ZoneBand::Absolute(band) => power(&PowerTarget::Watts(band), settings),
            ZoneBand::RelativeBasisPoints(band) => {
                power(&PowerTarget::FtpBasisPoints(band), settings)
            }
        },
    }
}
fn heart_rate(
    target: &HeartRateTarget,
    settings: &AthleteSettingsDraft,
) -> Result<Band, ResolveErrorKind> {
    match target {
        HeartRateTarget::Bpm(band) => scaled(*band, 1000, false, MAX_HR_BPM * 1000),
        HeartRateTarget::MaxHrBasisPoints(band) => scaled(
            *band,
            settings
                .maximum_heart_rate_bpm
                .ok_or(ResolveErrorKind::MissingMaximumHeartRate)?
                * 1000,
            true,
            MAX_HR_BPM * 1000,
        ),
        HeartRateTarget::Zone(id) => match settings
            .heart_rate_zones
            .iter()
            .find(|z| z.id == *id)
            .ok_or(ResolveErrorKind::UnknownZone)?
            .band
        {
            ZoneBand::Absolute(band) => heart_rate(&HeartRateTarget::Bpm(band), settings),
            ZoneBand::RelativeBasisPoints(band) => {
                heart_rate(&HeartRateTarget::MaxHrBasisPoints(band), settings)
            }
        },
    }
}
fn prescription(
    step: &Step,
    settings: &AthleteSettingsDraft,
    choice: Option<ErgChoice>,
) -> Result<ResolvedPrescription, ResolveErrorKind> {
    if choice.is_some()
        && !matches!(
            step.prescription,
            Prescription::Constant {
                target: Target::Power(_),
                ..
            }
        )
    {
        return Err(ResolveErrorKind::SelectionNotPowerBand);
    }
    match &step.prescription {
        Prescription::Constant { end, target } => {
            let target = match target {
                Target::Open => ResolvedTarget::Open,
                Target::HeartRate(target) => ResolvedTarget::HeartRate {
                    band_millibpm: heart_rate(target, settings)?,
                },
                Target::Power(target) => {
                    let band = power(target, settings)?;
                    let choice = choice.unwrap_or_default();
                    let setpoint_milliwatts = match choice {
                        ErgChoice::Midpoint => (band.lower + band.upper).div_ceil(2),
                        ErgChoice::ManualMilliwatts(value) => value,
                    };
                    if !(band.lower..=band.upper).contains(&setpoint_milliwatts) {
                        return Err(ResolveErrorKind::SelectionOutsideBand);
                    }
                    ResolvedTarget::Power {
                        band_milliwatts: band,
                        choice,
                        setpoint_milliwatts,
                    }
                }
            };
            Ok(ResolvedPrescription::Constant { end: *end, target })
        }
        Prescription::TimedPowerRamp {
            duration_ms,
            endpoints,
        } => {
            // Preserve direction; a descending ramp is not an inverted target band.
            let point = |value| Band {
                lower: value,
                upper: value,
            };
            let [from, to] = match *endpoints {
                PowerEndpoints::Watts { from, to } => {
                    [from, to].map(|v| PowerTarget::Watts(point(v)))
                }
                PowerEndpoints::FtpBasisPoints { from, to } => {
                    [from, to].map(|v| PowerTarget::FtpBasisPoints(point(v)))
                }
            };
            Ok(ResolvedPrescription::TimedPowerRamp {
                duration_ms: *duration_ms,
                from_milliwatts: power(&from, settings)?.lower,
                to_milliwatts: power(&to, settings)?.lower,
            })
        }
    }
}

pub(super) fn heart_rate_zone(prescription: &Prescription) -> Option<(EndCondition, usize)> {
    let (end, from, to) = match *prescription {
        Prescription::Constant {
            end,
            target: Target::Power(PowerTarget::FtpBasisPoints(Band { lower, upper })),
        } => (end, lower, upper),
        Prescription::TimedPowerRamp {
            duration_ms,
            endpoints: PowerEndpoints::FtpBasisPoints { from, to },
        } => (EndCondition::TimeMs(duration_ms), from, to),
        _ => return None,
    };
    let zone = match u32::midpoint(from, to) {
        0..=5499 => 0,
        5500..=7500 => 1,
        7501..=9000 => 2,
        9001..=10_500 => 3,
        _ => 4,
    };
    Some((end, zone))
}

fn heart_rate_prescription(
    step: &Step,
    settings: &AthleteSettingsDraft,
) -> Result<ResolvedPrescription, ResolveErrorKind> {
    let (end, zone) = heart_rate_zone(&step.prescription)
        .ok_or(ResolveErrorKind::UnsupportedHeartRateConversion)?;
    let lower = [5000, 6000, 7000, 8000, 9000][zone];
    let target = settings.heart_rate_zones.get(zone).map_or_else(
        || {
            HeartRateTarget::MaxHrBasisPoints(Band {
                lower,
                upper: lower + 1000,
            })
        },
        |zone| HeartRateTarget::Zone(zone.id.clone()),
    );
    Ok(ResolvedPrescription::Constant {
        end,
        target: ResolvedTarget::HeartRate {
            band_millibpm: heart_rate(&target, settings)?,
        },
    })
}

pub(super) enum TargetMode {
    Authored(Vec<ErgSelection>),
    HeartRate,
}

pub(super) fn workout(
    workout: Workout,
    settings: AthleteSettings,
    prepared_at_utc_ms: i64,
    mode: TargetMode,
) -> Result<ResolvedWorkout, ResolveError> {
    if settings.snapshot().effective_utc_ms > prepared_at_utc_ms {
        return Err(ResolveError {
            step_id: None,
            kind: ResolveErrorKind::FutureSettings,
        });
    }
    let (selections, heart_rate_mode) = match mode {
        TargetMode::Authored(selections) => (selections, false),
        TargetMode::HeartRate => (vec![], true),
    };
    if selections.len() > MAX_AUTHORED_NODES {
        return Err(ResolveError {
            step_id: None,
            kind: ResolveErrorKind::UnknownSelection,
        });
    }
    let mut choices = BTreeMap::new();
    for selection in selections {
        if check_id(&selection.step_id).is_err() {
            return Err(ResolveError {
                step_id: None,
                kind: ResolveErrorKind::UnknownSelection,
            });
        }
        if choices
            .insert(selection.step_id.clone(), selection.choice)
            .is_some()
        {
            return Err(ResolveError {
                step_id: Some(selection.step_id),
                kind: ResolveErrorKind::DuplicateSelection,
            });
        }
    }
    let steps = workout
        .steps
        .iter()
        .map(|step| {
            if heart_rate_mode {
                heart_rate_prescription(step, settings.snapshot())
            } else {
                prescription(step, settings.snapshot(), choices.remove(&step.id))
            }
            .map_err(|kind| ResolveError {
                step_id: Some(step.id.clone()),
                kind,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !choices.is_empty() {
        return Err(ResolveError {
            step_id: None,
            kind: ResolveErrorKind::UnknownSelection,
        });
    }
    Ok(ResolvedWorkout {
        occurrences: compile::expand(workout.nodes()),
        workout,
        settings,
        prepared_at_utc_ms,
        algorithm_version: RESOLUTION_VERSION,
        heart_rate_mode,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_power_resolves_to_custom_or_default_heart_rate_zones() {
        let settings = AthleteSettingsDraft {
            revision: "zones".into(),
            effective_utc_ms: 0,
            ftp_watts: None,
            body_weight_kg: None,
            maximum_heart_rate_bpm: Some(200),
            power_zones: vec![],
            heart_rate_zones: vec![Zone {
                id: "recovery".into(),
                band: ZoneBand::Absolute(Band {
                    lower: 90,
                    upper: 115,
                }),
            }],
        };
        let resolve = |prescription, settings: &AthleteSettingsDraft| {
            let step = Step {
                id: "work".into(),
                label: String::new(),
                notes: String::new(),
                prescription,
                cadence_rpm: None,
                cues: vec![],
            };
            heart_rate_prescription(&step, settings)
        };
        let target = |lower: u32, upper: u32| ResolvedPrescription::Constant {
            end: EndCondition::TimeMs(60_000),
            target: ResolvedTarget::HeartRate {
                band_millibpm: Band {
                    lower: lower * 1000,
                    upper: upper * 1000,
                },
            },
        };
        for (power, bpm) in [
            (5499, (90, 115)),
            (5500, (120, 140)),
            (7500, (120, 140)),
            (7600, (140, 160)),
            (9000, (140, 160)),
            (9100, (160, 180)),
            (10_500, (160, 180)),
            (10_600, (180, 200)),
        ] {
            assert_eq!(
                resolve(
                    Prescription::Constant {
                        end: EndCondition::TimeMs(60_000),
                        target: Target::Power(PowerTarget::FtpBasisPoints(Band {
                            lower: power,
                            upper: power
                        })),
                    },
                    &settings
                ),
                Ok(target(bpm.0, bpm.1))
            );
        }
        let ramp = |from, to| Prescription::TimedPowerRamp {
            duration_ms: 60_000,
            endpoints: PowerEndpoints::FtpBasisPoints { from, to },
        };
        assert_eq!(resolve(ramp(5000, 6500), &settings), Ok(target(120, 140)));
        let zones_only = AthleteSettingsDraft {
            maximum_heart_rate_bpm: None,
            ..settings
        };
        assert_eq!(resolve(ramp(6000, 4500), &zones_only), Ok(target(90, 115)));
        assert_eq!(
            resolve(ramp(5000, 6500), &zones_only),
            Err(ResolveErrorKind::MissingMaximumHeartRate)
        );
    }
}
