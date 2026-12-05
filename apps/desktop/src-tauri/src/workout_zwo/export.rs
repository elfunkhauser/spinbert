use super::*;
use crate::workout_conversion::WorkoutSource;
use std::fmt::Write;
use training_core::workout::*;

#[derive(Debug)]
pub struct ExportedZwo {
    /// Proposed bytes only. Callers must present notices before any file write.
    pub xml: String,
    pub notices: Vec<ConversionNotice>,
}
fn decimal(value: u64, digits: u32) -> String {
    let scale = 10u64.pow(digits);
    let fraction = value % scale;
    if fraction == 0 {
        return (value / scale).to_string();
    }
    format!(
        "{}.{:0width$}",
        value / scale,
        fraction,
        width = digits as usize
    )
    .trim_end_matches('0')
    .to_owned()
}
fn fraction(milliwatts: u32, ftp: u32, field: &str) -> Result<(u32, u32), ZwoError> {
    let base = u64::from(ftp) * 1000;
    let points = (u64::from(milliwatts) * 10000 + base / 2) / base;
    let points = u32::try_from(points)
        .ok()
        .filter(|points| *points <= MAX_POWER_BASIS_POINTS)
        .ok_or_else(|| ZwoError::Unsupported {
            field: format!("{field}: converted power exceeds the relative target limit"),
        })?;
    let error = (u64::from(points) * base)
        .abs_diff(u64::from(milliwatts) * 10000)
        .div_ceil(10000);
    Ok((
        points,
        u32::try_from(error).map_err(|_| ZwoError::TooLarge)?,
    ))
}
fn text_loss(notices: &mut Vec<ConversionNotice>, step: &Step, ordinal: usize, field: &str) {
    notices.push(ConversionNotice::step(
        step.id.clone(),
        ordinal,
        field,
        "This step text is not represented by the supported ZWO subset and will be omitted.",
        None,
    ));
}
fn power_notice(
    notices: &mut Vec<ConversionNotice>,
    step: &Step,
    ordinal: usize,
    ftp: u32,
    error: u32,
    detail: String,
) {
    notices.push(ConversionNotice::step(
        step.id.clone(), ordinal, "power",
        format!("{detail} Export uses FTP-relative power at the saved FTP of {ftp} W. A different receiving FTP changes the watts. Maximum numeric error at the saved FTP is {error} mW."),
        Some(error),
    ));
}
pub fn encode(source: WorkoutSource<'_>) -> Result<ExportedZwo, ZwoError> {
    let (workout, plan) = match source {
        WorkoutSource::Authored(workout) => (workout, None),
        WorkoutSource::Resolved(plan) => (plan.workout(), Some(plan)),
    };
    if !super::import::text_valid(&workout.header().name) {
        return Err(ZwoError::Malformed);
    }
    let summary = workout.summary();
    if summary.occurrences > MAX_AUTHORED_NODES as u64 || summary.cue_firings > MAX_AUTHORED_CUES {
        return Err(ZwoError::TooLarge);
    }
    let sequence = workout.step_sequence();
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<workout_file><name>{}</name><sportType>bike</sportType><workout>\n",
        quick_xml::escape::escape(&workout.header().name)
    );
    let mut notices = Vec::new();
    if workout
        .nodes()
        .iter()
        .any(|node| matches!(node, Node::Repeat { .. }))
    {
        notices.push(ConversionNotice::document("repeats", format!("Finite repeat groups are flattened into {} ordered intervals. Execution order and repetitions are preserved; the editable repeat structure is not.",sequence.len())));
    }
    let ftp = plan.and_then(|plan| plan.settings().snapshot().ftp_watts);
    for (ordinal, index) in sequence.iter().enumerate() {
        let index = index.get();
        let authored = &workout.steps()[index];
        for (field, present) in [
            ("label", !authored.label.is_empty()),
            ("notes", !authored.notes.is_empty()),
        ] {
            if present {
                text_loss(&mut notices, authored, ordinal, field);
            }
        }
        let relative = |watts: u32| {
            fraction(
                watts,
                ftp.ok_or_else(|| ZwoError::Unsupported {
                    field: format!("{}: FTP required for power conversion", authored.id),
                })?,
                &authored.id,
            )
        };
        let (tag, attributes) = match &authored.prescription {
            Prescription::Constant {
                end: EndCondition::TimeMs(ms),
                target,
            } => {
                let duration = decimal(*ms, 3);
                match target {
                    Target::Open => ("FreeRide", format!("Duration=\"{duration}\"")),
                    Target::Power(power) => {
                        let point = if let PowerTarget::FtpBasisPoints(band) = power
                            && band.lower == band.upper
                        {
                            band.lower
                        } else {
                            let plan = plan.ok_or(ZwoError::ResolutionRequired)?;
                            let ResolvedPrescription::Constant {
                                target:
                                    ResolvedTarget::Power {
                                        setpoint_milliwatts,
                                        band_milliwatts,
                                        ..
                                    },
                                ..
                            } = plan.steps()[index]
                            else {
                                return Err(ZwoError::Unsupported {
                                    field: authored.id.clone(),
                                });
                            };
                            let (points, error) = relative(setpoint_milliwatts)?;
                            power_notice(
                                &mut notices,
                                authored,
                                ordinal,
                                ftp.expect("conversion checked FTP"),
                                error,
                                format!(
                                    "Resolved band {}–{} W becomes the selected {} W point, removing up to {} W of permitted range.",
                                    f64::from(band_milliwatts.lower) / 1000.0,
                                    f64::from(band_milliwatts.upper) / 1000.0,
                                    f64::from(setpoint_milliwatts) / 1000.0,
                                    f64::from(
                                        setpoint_milliwatts.abs_diff(band_milliwatts.lower).max(
                                            setpoint_milliwatts.abs_diff(band_milliwatts.upper)
                                        )
                                    ) / 1000.0
                                ),
                            );
                            points
                        };
                        (
                            "SteadyState",
                            format!(
                                "Duration=\"{duration}\" Power=\"{}\"",
                                decimal(u64::from(point), 4)
                            ),
                        )
                    }
                    Target::HeartRate(_) => {
                        return Err(ZwoError::Unsupported {
                            field: format!("{}: heart-rate target", authored.id),
                        });
                    }
                }
            }
            Prescription::TimedPowerRamp {
                duration_ms,
                endpoints,
            } => {
                let (from, to) = match endpoints {
                    PowerEndpoints::FtpBasisPoints { from, to } => (*from, *to),
                    PowerEndpoints::Watts { .. } => {
                        let plan = plan.ok_or(ZwoError::ResolutionRequired)?;
                        let ResolvedPrescription::TimedPowerRamp {
                            from_milliwatts,
                            to_milliwatts,
                            ..
                        } = plan.steps()[index]
                        else {
                            return Err(ZwoError::Unsupported {
                                field: authored.id.clone(),
                            });
                        };
                        let (from, from_error) = relative(from_milliwatts)?;
                        let (to, to_error) = relative(to_milliwatts)?;
                        power_notice(
                            &mut notices,
                            authored,
                            ordinal,
                            ftp.expect("conversion checked FTP"),
                            from_error.max(to_error) + 1,
                            format!(
                                "Absolute ramp {} → {} W becomes an FTP-relative ramp.",
                                f64::from(from_milliwatts) / 1000.0,
                                f64::from(to_milliwatts) / 1000.0
                            ),
                        );
                        (from, to)
                    }
                };
                (
                    "Ramp",
                    format!(
                        "Duration=\"{}\" PowerLow=\"{}\" PowerHigh=\"{}\"",
                        decimal(*duration_ms, 3),
                        decimal(u64::from(from), 4),
                        decimal(u64::from(to), 4)
                    ),
                )
            }
            _ => {
                return Err(ZwoError::Unsupported {
                    field: format!("{}: distance or manual end condition", authored.id),
                });
            }
        };
        let cadence = match authored.cadence_rpm {
            None => String::new(),
            Some(band) if band.lower == band.upper => format!(" Cadence=\"{}\"", band.lower),
            Some(_) => {
                return Err(ZwoError::Unsupported {
                    field: format!("{}: cadence range", authored.id),
                });
            }
        };
        write!(xml, "<{tag} {attributes}{cadence}").map_err(|_| ZwoError::TooLarge)?;
        if authored.cues.is_empty() {
            xml.push_str("/>\n");
        } else {
            xml.push_str(">\n");
            let duration = decimal(WORKOUT_CUE_DISPLAY_MS, 3);
            for cue in &authored.cues {
                if !super::import::text_valid(&cue.text) {
                    return Err(ZwoError::Malformed);
                }
                let offset = decimal(cue.timing.offset_ms(), 3);
                let tag = quick_xml::events::BytesStart::new("textevent").with_attributes([
                    ("timeoffset", offset.as_str()),
                    ("message", cue.text.as_str()),
                    ("duration", duration.as_str()),
                ]);
                writeln!(xml, "<{}/>", tag.as_ref()).map_err(|_| ZwoError::TooLarge)?;
            }
            writeln!(xml, "</{tag}>").map_err(|_| ZwoError::TooLarge)?;
        }
        if xml.len() > MAX_DOCUMENT_BYTES {
            return Err(ZwoError::TooLarge);
        }
    }
    xml.push_str("</workout></workout_file>\n");
    if xml.len() > MAX_DOCUMENT_BYTES {
        return Err(ZwoError::TooLarge);
    }
    Ok(ExportedZwo { xml, notices })
}
