//! FIT Workout adapter. Profile offsets and file fields stay outside training-core.
use crate::workout_conversion::{ConversionNotice, WorkoutSource};
use embedded_io_adapters::std::FromStd;
use rustyfit::{
    Encoder,
    profile::{mesgdef, typedef},
    proto::{FIT, Message},
};
use std::io::Cursor;
use training_core::workout::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FitWorkoutError {
    TooLarge,
    InvalidIdentity,
    ResolutionRequired,
    Unsupported {
        step_id: Option<String>,
        field: &'static str,
    },
    Encoding,
    Malformed,
    InvalidWorkout(ValidationError),
}
#[derive(Debug, Clone, Copy)]
pub struct FileIdentity {
    pub serial_number: u32,
    pub created_unix_seconds: i64,
}
#[derive(Debug, Clone, Copy)]
pub struct FitOptions {
    pub ramp_interval_ms: u64,
}
impl Default for FitOptions {
    fn default() -> Self {
        Self {
            ramp_interval_ms: 1000,
        }
    }
}
pub struct EncodedWorkout {
    /// Proposed bytes only. Nonempty notices require review/acceptance before writing.
    pub bytes: Vec<u8>,
    pub notices: Vec<ConversionNotice>,
}
fn unsupported(step: Option<&Step>, field: &'static str) -> FitWorkoutError {
    FitWorkoutError::Unsupported {
        step_id: step.map(|step| step.id.clone()),
        field,
    }
}
fn text(value: &str, step: Option<&Step>, field: &'static str) -> Result<String, FitWorkoutError> {
    if value.len() > 254 || value.contains('\0') {
        return Err(unsupported(step, field));
    }
    Ok(value.into())
}
fn rounded(band: Band, scale: u32) -> (Band, u32) {
    let lower = (band.lower + scale / 2) / scale;
    let upper = (band.upper + scale / 2) / scale;
    (
        Band { lower, upper },
        (lower * scale)
            .abs_diff(band.lower)
            .max((upper * scale).abs_diff(band.upper)),
    )
}
fn absolute_power(
    band: Band,
    step: &Step,
    ordinal: usize,
    notices: &mut Vec<ConversionNotice>,
) -> Result<Band, FitWorkoutError> {
    let (value, error) = rounded(band, 1000);
    if value.lower == 0 {
        return Err(unsupported(
            Some(step),
            "absolute zero power has an ambiguous FIT offset",
        ));
    }
    if error > 0 {
        notices.push(ConversionNotice::step(
            step.id.clone(),
            ordinal,
            "power",
            format!(
                "Power bounds {}–{} W become {}–{} W at FIT whole-watt precision.",
                f64::from(band.lower) / 1000.0,
                f64::from(band.upper) / 1000.0,
                value.lower,
                value.upper
            ),
            Some(error),
        ));
    }
    Ok(Band {
        lower: value.lower + 1000,
        upper: value.upper + 1000,
    })
}
fn relative(
    band: Band,
    step: &Step,
    ordinal: usize,
    field: &str,
    notices: &mut Vec<ConversionNotice>,
) -> Band {
    let (value, error) = rounded(band, 100);
    if error > 0 {
        notices.push(ConversionNotice::step(
            step.id.clone(),
            ordinal,
            field,
            format!(
                "Relative bounds {}–{}% become {}–{}%. Maximum difference is {} percentage points; the receiving athlete supplies the threshold.",
                f64::from(band.lower) / 100.0,
                f64::from(band.upper) / 100.0,
                value.lower,
                value.upper,
                f64::from(error) / 100.0
            ),
            None,
        ));
    }
    value
}
fn primary(
    step: &Step,
    index: usize,
    ordinal: usize,
    plan: Option<&ResolvedWorkout>,
    notices: &mut Vec<ConversionNotice>,
    wire: &mut mesgdef::WorkoutStep,
) -> Result<(), FitWorkoutError> {
    let Prescription::Constant { target, .. } = &step.prescription else {
        return Err(unsupported(Some(step), "expected constant target"));
    };
    let (kind, band) = match target {
        Target::Open => {
            wire.target_type = typedef::WktStepTarget::OPEN;
            wire.target_value = 0;
            return Ok(());
        }
        Target::Power(target) => {
            let band = match target {
                PowerTarget::Watts(band) => absolute_power(
                    Band {
                        lower: band.lower * 1000,
                        upper: band.upper * 1000,
                    },
                    step,
                    ordinal,
                    notices,
                )?,
                PowerTarget::FtpBasisPoints(band) => {
                    relative(*band, step, ordinal, "power", notices)
                }
                PowerTarget::Zone(_) => {
                    let plan = plan.ok_or(FitWorkoutError::ResolutionRequired)?;
                    let ResolvedPrescription::Constant {
                        target:
                            ResolvedTarget::Power {
                                band_milliwatts, ..
                            },
                        ..
                    } = plan.steps()[index]
                    else {
                        return Err(unsupported(Some(step), "zone resolution"));
                    };
                    notices.push(ConversionNotice::step(
                        step.id.clone(),
                        ordinal,
                        "power_zone",
                        format!(
                            "The saved power zone becomes fixed custom bounds {}–{} W rather than a receiving-device zone.",
                            f64::from(band_milliwatts.lower) / 1000.0,
                            f64::from(band_milliwatts.upper) / 1000.0
                        ),
                        None,
                    ));
                    absolute_power(band_milliwatts, step, ordinal, notices)?
                }
            };
            (typedef::WktStepTarget::POWER, band)
        }
        Target::HeartRate(target) => {
            let band = match target {
                HeartRateTarget::Bpm(band) => Band {
                    lower: band.lower + 100,
                    upper: band.upper + 100,
                },
                HeartRateTarget::MaxHrBasisPoints(band) => {
                    relative(*band, step, ordinal, "heart_rate", notices)
                }
                HeartRateTarget::Zone(_) => {
                    let plan = plan.ok_or(FitWorkoutError::ResolutionRequired)?;
                    let ResolvedPrescription::Constant {
                        target: ResolvedTarget::HeartRate { band_millibpm },
                        ..
                    } = plan.steps()[index]
                    else {
                        return Err(unsupported(Some(step), "zone resolution"));
                    };
                    let (value, error) = rounded(band_millibpm, 1000);
                    if value.lower == 0 {
                        return Err(unsupported(
                            Some(step),
                            "absolute zero HR has an ambiguous FIT offset",
                        ));
                    }
                    notices.push(ConversionNotice::step(
                        step.id.clone(),
                        ordinal,
                        "heart_rate_zone",
                        format!(
                            "The saved HR zone becomes fixed custom {}–{} bpm bounds. Maximum rounding is {} bpm; the receiving zone definition is not used.",
                            value.lower,
                            value.upper,
                            f64::from(error) / 1000.0
                        ),
                        None,
                    ));
                    Band {
                        lower: value.lower + 100,
                        upper: value.upper + 100,
                    }
                }
            };
            (typedef::WktStepTarget::HEART_RATE, band)
        }
    };
    wire.target_type = kind;
    wire.target_value = 0;
    wire.custom_target_value_low = band.lower;
    wire.custom_target_value_high = band.upper;
    Ok(())
}
fn base(
    step: &Step,
    ordinal: usize,
    notices: &mut Vec<ConversionNotice>,
) -> Result<mesgdef::WorkoutStep, FitWorkoutError> {
    let mut wire = mesgdef::WorkoutStep::new();
    wire.wkt_step_name = text(
        &step.label,
        Some(step),
        "step name exceeds 254 bytes or contains NUL",
    )?;
    wire.notes = text(
        &step.notes,
        Some(step),
        "notes exceed 254 bytes or contain NUL",
    )?;
    if let Some(cadence) = step.cadence_rpm {
        notices.push(ConversionNotice::step(
            step.id.clone(),
            ordinal,
            "cadence",
            format!(
                "Cadence guidance {}–{} rpm will be omitted; secondary-target receiver support is not established.",
                cadence.lower, cadence.upper
            ),
            None,
        ));
    }
    if !step.cues.is_empty() {
        notices.push(ConversionNotice::step(
            step.id.clone(),
            ordinal,
            "cues",
            format!(
                "{} timed/entry cues will be omitted; FIT notes do not preserve their timing.",
                step.cues.len()
            ),
            None,
        ));
    }
    Ok(wire)
}
pub fn encode(
    source: WorkoutSource<'_>,
    identity: FileIdentity,
    options: FitOptions,
) -> Result<EncodedWorkout, FitWorkoutError> {
    let (workout, plan) = match source {
        WorkoutSource::Authored(workout) => (workout, None),
        WorkoutSource::Resolved(plan) => (plan.workout(), Some(plan)),
    };
    let created = typedef::DateTime::from_unix_timestamp(identity.created_unix_seconds);
    if identity.serial_number == 0
        || created.0 < typedef::DateTime::MIN.0
        || created.0 == u32::MAX
        || created.unix_timestamp() != Some(identity.created_unix_seconds)
    {
        return Err(FitWorkoutError::InvalidIdentity);
    }
    if options.ramp_interval_ms < 1000 {
        return Err(unsupported(None, "ramp interval must be at least 1000 ms"));
    }
    if workout.summary().occurrences > MAX_AUTHORED_NODES as u64 {
        return Err(FitWorkoutError::TooLarge);
    }
    let name = text(
        &workout.header().name,
        None,
        "workout name exceeds 254 bytes or contains NUL",
    )?;
    let sequence = workout.step_sequence();
    let mut steps = Vec::new();
    let mut notices = Vec::new();
    if workout
        .nodes()
        .iter()
        .any(|node| matches!(node, Node::Repeat { .. }))
    {
        notices.push(ConversionNotice::document("repeats", format!("Finite repeats become {} ordered FIT steps; editable repeat structure is flattened.",sequence.len())));
    }
    for (ordinal, index) in sequence.iter().enumerate() {
        let index = index.get();
        let step = &workout.steps()[index];
        let mut wire = base(step, ordinal, &mut notices)?;
        match step.prescription {
            Prescription::Constant { end, .. } => {
                let (kind, value) = match end {
                    EndCondition::TimeMs(ms) => (typedef::WktStepDuration::TIME, ms),
                    EndCondition::DistanceMm(mm) if mm % 10 == 0 => {
                        (typedef::WktStepDuration::DISTANCE, mm / 10)
                    }
                    EndCondition::DistanceMm(_) => {
                        return Err(unsupported(
                            Some(step),
                            "distance must be exactly representable in centimetres",
                        ));
                    }
                    EndCondition::Manual => (typedef::WktStepDuration::OPEN, 0),
                };
                wire.duration_type = kind;
                wire.duration_value = u32::try_from(value)
                    .ok()
                    .filter(|value| *value != u32::MAX)
                    .ok_or_else(|| {
                        unsupported(Some(step), "duration exceeds FIT precision/range")
                    })?;
                primary(step, index, ordinal, plan, &mut notices, &mut wire)?;
                steps.push(wire);
            }
            Prescription::TimedPowerRamp { duration_ms, .. } => {
                let plan = plan.ok_or(FitWorkoutError::ResolutionRequired)?;
                let prescription = plan.steps()[index];
                let ResolvedPrescription::TimedPowerRamp {
                    from_milliwatts,
                    to_milliwatts,
                    ..
                } = prescription
                else {
                    return Err(unsupported(Some(step), "ramp resolution"));
                };
                let count = (duration_ms / options.ramp_interval_ms).max(1);
                if count > MAX_AUTHORED_NODES as u64
                    || steps.len() + count as usize > MAX_AUTHORED_NODES
                {
                    return Err(FitWorkoutError::TooLarge);
                }
                let longest = duration_ms.div_ceil(count);
                let mut maximum_quantization = 0;
                for part in 0..count {
                    let start = duration_ms * part / count;
                    let end = duration_ms * (part + 1) / count;
                    let midpoint = start + (end - start) / 2;
                    let desired = prescription
                        .power_milliwatts_at(midpoint)
                        .ok_or_else(|| unsupported(Some(step), "ramp sample outside duration"))?;
                    let (point, error) = rounded(
                        Band {
                            lower: desired,
                            upper: desired,
                        },
                        1000,
                    );
                    if point.lower == 0 {
                        return Err(unsupported(
                            Some(step),
                            "ramp sample has ambiguous absolute zero power",
                        ));
                    }
                    maximum_quantization = maximum_quantization.max(error);
                    let mut sample = wire.clone();
                    sample.duration_type = typedef::WktStepDuration::TIME;
                    sample.duration_value = (end - start) as u32;
                    sample.target_type = typedef::WktStepTarget::POWER;
                    sample.target_value = 0;
                    sample.custom_target_value_low = point.lower + 1000;
                    sample.custom_target_value_high = point.upper + 1000;
                    steps.push(sample);
                }
                let trajectory = (u64::from(from_milliwatts.abs_diff(to_milliwatts))
                    * longest.div_ceil(2))
                .div_ceil(duration_ms);
                let maximum = u32::try_from(trajectory).map_err(|_| FitWorkoutError::TooLarge)?
                    + maximum_quantization
                    + 1;
                notices.push(ConversionNotice::step(
                    step.id.clone(),
                    ordinal,
                    "ramp",
                    format!(
                        "Continuous ramp becomes {count} constant steps, each at most {longest} ms, sampled at its midpoint using the saved athlete context. Maximum trajectory plus whole-watt/interpolation error is {maximum} mW. Requested sampling interval was {} ms; fractional durations can require slightly longer steps.",
                        options.ramp_interval_ms
                    ),
                    Some(maximum),
                ));
            }
        }
        if steps.len() > MAX_AUTHORED_NODES {
            return Err(FitWorkoutError::TooLarge);
        }
    }
    let mut fit = FIT::default();
    let mut file = mesgdef::FileId::new();
    file.r#type = typedef::File::WORKOUT;
    file.manufacturer = typedef::Manufacturer::DEVELOPMENT;
    file.product = 0;
    file.serial_number = identity.serial_number;
    file.time_created = created;
    file.product_name = "Training application".into();
    fit.messages.push(Message::from(file));
    let mut summary = mesgdef::Workout::new();
    summary.sport = typedef::Sport::CYCLING;
    summary.wkt_name = name;
    summary.num_valid_steps = steps.len() as u16;
    fit.messages.push(Message::from(summary));
    for (index, mut step) in steps.into_iter().enumerate() {
        step.message_index = typedef::MessageIndex(index as u16);
        fit.messages.push(Message::from(step));
    }
    let mut output = Cursor::new(Vec::new());
    Encoder::new()
        .encode(&mut FromStd::new(&mut output), &mut fit)
        .map_err(|_| FitWorkoutError::Encoding)?;
    let bytes = output.into_inner();
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(FitWorkoutError::TooLarge);
    }
    Ok(EncodedWorkout { bytes, notices })
}
mod import;
pub use import::{ImportedFit, decode};

#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod tests;
