//! Strict bounded import through the installed codec, with raw field admission before conversion.
use super::*;
use rustyfit::{
    Decoder, DecoderEvent, StreamingIterator,
    profile::lookup,
    proto::{MessageDefinition, Value},
};
use std::collections::BTreeSet;

pub struct ImportedFit {
    pub workout: Workout,
    pub notices: Vec<ConversionNotice>,
}
fn reject(field: &'static str) -> FitWorkoutError {
    unsupported(None, field)
}
fn definition(value: &MessageDefinition) -> Result<(), FitWorkoutError> {
    if !value.developer_field_definitions.is_empty() || value.arch > 1 || value.reserved != 0 {
        return Err(reject("developer fields or invalid definition"));
    }
    let mut fields = BTreeSet::new();
    for field in &value.field_definitions {
        let reference = lookup::field_reference(value.mesg_num, field.num)
            .ok_or_else(|| reject("unknown FIT field"))?;
        if !fields.insert(field.num)
            || reference.base_type != field.base_type
            || reference.array
            || field.size == 0
            || (field.base_type != typedef::FitBaseType::STRING
                && field.size != field.base_type.size())
        {
            return Err(reject("duplicate, array or noncanonical field definition"));
        }
    }
    Ok(())
}
fn message(value: &Message, definition: &MessageDefinition) -> Result<(), FitWorkoutError> {
    if value.header & 0xf0 != 0 || !value.developer_fields.is_empty() {
        return Err(reject("compressed or developer workout message"));
    }
    for field in &value.fields {
        if field.base_type == typedef::FitBaseType::STRING {
            let Value::String(text) = &field.value else {
                return Err(reject("text array"));
            };
            let size = definition
                .field_definitions
                .iter()
                .find(|item| item.num == field.num)
                .ok_or(FitWorkoutError::Malformed)?
                .size as usize;
            // The codec uses lossy UTF-8 decoding and stops at NUL. Reject both silent normalization paths.
            if text.contains('\u{fffd}') || text.len() + 1 != size {
                return Err(reject("noncanonical or invalid UTF-8 text"));
            }
        }
        let allowed = match value.num {
            typedef::MesgNum::WORKOUT_STEP => matches!(field.num, 0..=8 | 19..=22 | 254),
            typedef::MesgNum::WORKOUT => matches!(field.num, 4..=6 | 8 | 11 | 17 | 254),
            typedef::MesgNum::FILE_ID | typedef::MesgNum::FILE_CREATOR => true,
            _ => false,
        };
        if !allowed {
            return Err(reject("unsupported workout semantics"));
        }
    }
    Ok(())
}
fn metadata(notices: &mut Vec<ConversionNotice>, step: Option<&Step>, field: &str, message: &str) {
    notices.push(ConversionNotice {
        step_id: step.map(|s| s.id.clone()),
        ..ConversionNotice::document(field, message)
    });
}
fn target(
    kind: typedef::WktStepTarget,
    zone: u32,
    lower: u32,
    upper: u32,
) -> Result<(Target, Option<Band>), FitWorkoutError> {
    if kind == typedef::WktStepTarget::OPEN {
        if ![0, u32::MAX].contains(&zone)
            || [lower, upper].iter().any(|v| ![0, u32::MAX].contains(v))
        {
            return Err(reject("open target carries conflicting bounds"));
        }
        return Ok((Target::Open, None));
    }
    if zone != 0 || lower == u32::MAX || upper == u32::MAX || lower > upper {
        return Err(reject(
            "zone targets require unavailable receiving-athlete definitions, or invalid custom bounds",
        ));
    }
    let band = Band { lower, upper };
    let target = match kind {
        typedef::WktStepTarget::POWER if upper <= 1000 => {
            Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: lower * 100,
                upper: upper * 100,
            }))
        }
        typedef::WktStepTarget::POWER if lower > 1000 => Target::Power(PowerTarget::Watts(Band {
            lower: lower - 1000,
            upper: upper - 1000,
        })),
        typedef::WktStepTarget::HEART_RATE if upper <= 100 => {
            Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(Band {
                lower: lower * 100,
                upper: upper * 100,
            }))
        }
        typedef::WktStepTarget::HEART_RATE if lower > 100 => {
            Target::HeartRate(HeartRateTarget::Bpm(Band {
                lower: lower - 100,
                upper: upper - 100,
            }))
        }
        typedef::WktStepTarget::CADENCE => return Ok((Target::Open, Some(band))),
        _ => return Err(reject("unsupported or mixed target basis")),
    };
    Ok((target, None))
}
fn step(
    wire: &mesgdef::WorkoutStep,
    index: usize,
    notices: &mut Vec<ConversionNotice>,
) -> Result<Step, FitWorkoutError> {
    let end = match wire.duration_type {
        typedef::WktStepDuration::TIME if wire.duration_value != u32::MAX => {
            EndCondition::TimeMs(u64::from(wire.duration_value))
        }
        typedef::WktStepDuration::DISTANCE if wire.duration_value != u32::MAX => {
            EndCondition::DistanceMm(u64::from(wire.duration_value) * 10)
        }
        typedef::WktStepDuration::OPEN if [0, u32::MAX].contains(&wire.duration_value) => {
            EndCondition::Manual
        }
        _ => return Err(reject("unsupported or invalid duration")),
    };
    let (target, mut cadence) = target(
        wire.target_type,
        wire.target_value,
        wire.custom_target_value_low,
        wire.custom_target_value_high,
    )?;
    if wire.secondary_target_type.0 != u8::MAX {
        if wire.secondary_target_type != typedef::WktStepTarget::CADENCE || cadence.is_some() {
            return Err(reject("unsupported or duplicate secondary target"));
        }
        cadence = self::target(
            wire.secondary_target_type,
            wire.secondary_target_value,
            wire.secondary_custom_target_value_low,
            wire.secondary_custom_target_value_high,
        )?
        .1;
    } else if [
        wire.secondary_target_value,
        wire.secondary_custom_target_value_low,
        wire.secondary_custom_target_value_high,
    ]
    .iter()
    .any(|v| *v != u32::MAX)
    {
        return Err(reject("secondary target fields without type"));
    }
    let step = Step {
        id: format!("step-{index}"),
        label: wire.wkt_step_name.clone(),
        notes: wire.notes.clone(),
        cadence_rpm: cadence,
        cues: vec![],
        prescription: Prescription::Constant { end, target },
    };
    if wire.intensity.0 != u8::MAX {
        if wire.intensity.0 > 7 {
            return Err(reject("unknown intensity"));
        }
        metadata(
            notices,
            Some(&step),
            "intensity",
            "FIT intensity classification is omitted; target bounds, labels and notes are retained.",
        );
    }
    Ok(step)
}
/// Decode exactly one cycling Workout FIT sequence. No file/database/control effects.
pub fn decode(bytes: &[u8], revision_id: String) -> Result<ImportedFit, FitWorkoutError> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(FitWorkoutError::TooLarge);
    }
    let mut cursor = Cursor::new(bytes);
    let mut decoder = Decoder::builder().expand_components(false).build();
    let mut stream = decoder.stream(FromStd::new(&mut cursor));
    let mut definitions: [Option<MessageDefinition>; 16] = std::array::from_fn(|_| None);
    let mut file_id = false;
    let mut summary = None;
    let mut wire_steps = Vec::new();
    let mut notices = Vec::new();
    let mut creator = false;
    let mut complete = false;
    while let Some(event) = stream.next() {
        match event.map_err(|_| FitWorkoutError::Malformed)? {
            DecoderEvent::FileHeader(header) => {
                if usize::from(header.size) + header.data_size as usize + 2 != bytes.len() {
                    return Err(FitWorkoutError::Malformed);
                }
            }
            DecoderEvent::MessageDefinition(value) => {
                definition(value)?;
                definitions[(value.header & 15) as usize] = Some(value.clone());
            }
            DecoderEvent::Message(value) => {
                let definition = definitions[(value.header & 15) as usize]
                    .as_ref()
                    .ok_or(FitWorkoutError::Malformed)?;
                message(value, definition)?;
                match value.num {
                    typedef::MesgNum::FILE_ID
                        if !file_id && summary.is_none() && wire_steps.is_empty() =>
                    {
                        if mesgdef::FileId::from(value).r#type != typedef::File::WORKOUT {
                            return Err(reject("not a workout FIT file"));
                        }
                        file_id = true;
                        metadata(
                            &mut notices,
                            None,
                            "file_identity",
                            "Source FIT file identity/manufacturer metadata is not stored as workout or device identity.",
                        );
                    }
                    typedef::MesgNum::FILE_CREATOR
                        if file_id && !creator && wire_steps.is_empty() =>
                    {
                        creator = true;
                        metadata(
                            &mut notices,
                            None,
                            "file_creator",
                            "Source encoder metadata is not stored in the internal workout.",
                        );
                    }
                    typedef::MesgNum::WORKOUT
                        if file_id && summary.is_none() && wire_steps.is_empty() =>
                    {
                        let workout = mesgdef::Workout::from(value);
                        if workout.sport != typedef::Sport::CYCLING {
                            return Err(reject("only cycling workouts are supported"));
                        }
                        if workout.num_valid_steps == 0
                            || usize::from(workout.num_valid_steps) > MAX_AUTHORED_NODES
                        {
                            return Err(FitWorkoutError::TooLarge);
                        }
                        if !workout.wkt_description.is_empty()
                            || workout.sub_sport.0 != u8::MAX
                            || workout.capabilities.0 != 0
                            || workout.message_index.0 != u16::MAX
                        {
                            metadata(
                                &mut notices,
                                None,
                                "workout_metadata",
                                "Workout description, cycling subtype, capabilities and source index are not retained; steps, targets and step text are retained.",
                            );
                        }
                        summary = Some(workout);
                    }
                    typedef::MesgNum::WORKOUT_STEP if summary.is_some() => {
                        if wire_steps.len() >= MAX_AUTHORED_NODES {
                            return Err(FitWorkoutError::TooLarge);
                        }
                        let step = mesgdef::WorkoutStep::from(value);
                        if usize::from(step.message_index.0) != wire_steps.len() {
                            return Err(reject("nonsequential or flagged step index"));
                        }
                        wire_steps.push(step);
                    }
                    _ => return Err(reject("duplicate, out-of-order or unsupported message")),
                }
            }
            DecoderEvent::Crc(_) => {
                complete = true;
                break;
            }
        }
    }
    if !complete || cursor.position() as usize != bytes.len() {
        return Err(FitWorkoutError::Malformed);
    }
    let summary = summary.ok_or(FitWorkoutError::Malformed)?;
    if usize::from(summary.num_valid_steps) != wire_steps.len() {
        return Err(reject("workout step count mismatch"));
    }
    let mut nodes: Vec<(usize, NodeDraft)> = Vec::new();
    for (index, wire) in wire_steps.iter().enumerate() {
        if wire.duration_type == typedef::WktStepDuration::REPEAT_UNTIL_STEPS_CMPLT {
            if wire.target_type.0 != u8::MAX && wire.target_type != typedef::WktStepTarget::OPEN
                || [
                    wire.custom_target_value_low,
                    wire.custom_target_value_high,
                    wire.secondary_target_value,
                    wire.secondary_custom_target_value_low,
                    wire.secondary_custom_target_value_high,
                ]
                .iter()
                .any(|v| ![0, u32::MAX].contains(v))
                || wire.secondary_target_type.0 != u8::MAX
                || wire.intensity.0 != u8::MAX
                || !wire.wkt_step_name.is_empty()
                || !wire.notes.is_empty()
            {
                return Err(reject("repeat carries additional unsupported semantics"));
            }
            let from = nodes
                .iter()
                .position(|(start, _)| *start == wire.duration_value as usize)
                .ok_or_else(|| reject("forward or overlapping repeat reference"))?;
            let children = nodes.drain(from..).map(|(_, node)| node).collect();
            nodes.push((
                wire.duration_value as usize,
                NodeDraft::Repeat {
                    id: format!("repeat-{index}"),
                    count: wire.target_value,
                    children,
                },
            ));
        } else {
            nodes.push((index, NodeDraft::Step(step(wire, index, &mut notices)?)));
        }
    }
    let workout = Workout::validate(WorkoutDraft {
        header: Header {
            version: DOCUMENT_VERSION,
            id: revision_id,
            name: summary.wkt_name,
            sport: Sport::Cycling,
        },
        nodes: nodes.into_iter().map(|(_, node)| node).collect(),
    })
    .map_err(FitWorkoutError::InvalidWorkout)?;
    Ok(ImportedFit { workout, notices })
}
