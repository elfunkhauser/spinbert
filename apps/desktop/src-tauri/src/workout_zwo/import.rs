use super::*;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::collections::BTreeMap;
use training_core::workout::*;

// Decimal input is exact at millisecond/basis-point precision; no float or silent rounding.
fn fixed(value: &str, digits: u32, field: &str) -> Result<u64, ZwoError> {
    let error = || ZwoError::Precision {
        field: field.into(),
    };
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let fraction = fraction.trim_end_matches('0');
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > digits as usize
    {
        return Err(error());
    }
    let scale = 10u64.pow(digits);
    whole
        .parse::<u64>()
        .ok()
        .and_then(|whole| whole.checked_mul(scale))
        .and_then(|whole| {
            let fraction = if fraction.is_empty() {
                0
            } else {
                fraction.parse::<u64>().ok()? * 10u64.pow(digits - fraction.len() as u32)
            };
            whole.checked_add(fraction)
        })
        .ok_or_else(error)
}
fn unsupported(field: impl Into<String>) -> ZwoError {
    ZwoError::Unsupported {
        field: field.into(),
    }
}
fn attributes(start: &BytesStart<'_>) -> Result<BTreeMap<String, String>, ZwoError> {
    start
        .attributes()
        .map(|attribute| {
            let attribute = attribute.map_err(|_| ZwoError::Malformed)?;
            let key = attribute.key.as_ref().to_owned();
            let value = attribute
                .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                .map_err(|_| ZwoError::Malformed)?
                .into_owned();
            Ok((key, value))
        })
        .collect()
}
fn number(
    attributes: &mut BTreeMap<String, String>,
    key: &str,
    digits: u32,
) -> Result<u64, ZwoError> {
    let value = attributes
        .remove(key)
        .ok_or_else(|| unsupported(format!("Missing {key}")))?;
    fixed(&value, digits, key)
}
fn step(id: String, prescription: Prescription, cadence_rpm: Option<Band>) -> NodeDraft {
    NodeDraft::Step(Step {
        id,
        prescription,
        label: String::new(),
        notes: String::new(),
        cadence_rpm,
        cues: vec![],
    })
}
fn power(attributes: &mut BTreeMap<String, String>, key: &str) -> Result<u32, ZwoError> {
    u32::try_from(number(attributes, key, 4)?)
        .map_err(|_| ZwoError::Precision { field: key.into() })
}
fn constant(id: String, duration: u64, power: u32, cadence: Option<Band>) -> NodeDraft {
    step(
        id,
        Prescription::Constant {
            end: EndCondition::TimeMs(duration),
            target: Target::Power(PowerTarget::FtpBasisPoints(Band {
                lower: power,
                upper: power,
            })),
        },
        cadence,
    )
}
fn interval(
    name: &str,
    mut attributes: BTreeMap<String, String>,
    ordinal: usize,
) -> Result<NodeDraft, ZwoError> {
    let id = format!("zwo-{}", ordinal + 1);
    let cadence = attributes
        .remove("Cadence")
        .map(|value| {
            let value =
                u32::try_from(fixed(&value, 0, "Cadence")?).map_err(|_| ZwoError::Precision {
                    field: "Cadence".into(),
                })?;
            Ok::<_, ZwoError>(Band {
                lower: value,
                upper: value,
            })
        })
        .transpose()?;
    let node = match name {
        "SteadyState" => {
            let duration = number(&mut attributes, "Duration", 3)?;
            let target = power(&mut attributes, "Power")?;
            constant(id, duration, target, cadence)
        }
        "FreeRide" => step(
            id,
            Prescription::Constant {
                end: EndCondition::TimeMs(number(&mut attributes, "Duration", 3)?),
                target: Target::Open,
            },
            cadence,
        ),
        "Warmup" | "Cooldown" | "Ramp" => {
            let duration_ms = number(&mut attributes, "Duration", 3)?;
            let from = power(&mut attributes, "PowerLow")?;
            let to = power(&mut attributes, "PowerHigh")?;
            step(
                id,
                Prescription::TimedPowerRamp {
                    duration_ms,
                    endpoints: PowerEndpoints::FtpBasisPoints { from, to },
                },
                cadence,
            )
        }
        "IntervalsT" => {
            if cadence.is_some() {
                return Err(unsupported("IntervalsT.Cadence"));
            }
            let count = u32::try_from(number(&mut attributes, "Repeat", 0)?).map_err(|_| {
                ZwoError::Precision {
                    field: "Repeat".into(),
                }
            })?;
            let on = number(&mut attributes, "OnDuration", 3)?;
            let off = number(&mut attributes, "OffDuration", 3)?;
            let on_power = power(&mut attributes, "OnPower")?;
            let off_power = power(&mut attributes, "OffPower")?;
            NodeDraft::Repeat {
                id: id.clone(),
                count,
                children: vec![
                    constant(format!("{id}-on"), on, on_power, None),
                    constant(format!("{id}-off"), off, off_power, None),
                ],
            }
        }
        _ => return Err(unsupported(name)),
    };
    if let Some(key) = attributes.keys().next() {
        return Err(unsupported(format!("{name}.{key}")));
    }
    Ok(node)
}
pub(super) fn text_valid(text: &str) -> bool {
    text.chars().all(|c| matches!(c,'\t'|'\n'|'\r'|'\u{20}'..='\u{D7FF}'|'\u{E000}'..='\u{FFFD}'|'\u{10000}'..='\u{10FFFF}'))
}
fn workout_cue(offset: u64, text: String) -> Cue {
    Cue {
        timing: if offset == 0 {
            CueTiming::Entry
        } else {
            CueTiming::AtMs(offset)
        },
        text,
    }
}

fn attach_cues(nodes: &mut Vec<NodeDraft>, mut cues: Vec<(u64, String)>) -> Result<(), ZwoError> {
    match nodes.pop().ok_or(ZwoError::Malformed)? {
        NodeDraft::Step(mut step) => {
            step.cues = cues
                .into_iter()
                .map(|(offset, text)| workout_cue(offset, text))
                .collect();
            nodes.push(NodeDraft::Step(step));
        }
        NodeDraft::Repeat {
            count, children, ..
        } => {
            // IntervalsT offsets start at the beginning of the entire block. A cue in the
            // second repetition must not become an instruction in the first repetition.
            if !(1..=MAX_REPEAT_COUNT).contains(&count)
                || nodes.len() + count as usize * children.len() > MAX_AUTHORED_NODES
            {
                return Err(ZwoError::TooLarge);
            }
            cues.sort_by_key(|(offset, _)| *offset);
            let mut cues = cues.into_iter().peekable();
            let mut start = 0u64;
            for repetition in 1..=count {
                for child in &children {
                    let NodeDraft::Step(template) = child else {
                        return Err(ZwoError::Malformed);
                    };
                    let Prescription::Constant {
                        end: EndCondition::TimeMs(duration),
                        ..
                    } = template.prescription
                    else {
                        return Err(ZwoError::Malformed);
                    };
                    let end = start.checked_add(duration).ok_or(ZwoError::TooLarge)?;
                    let mut step = template.clone();
                    step.id = format!("{}-{repetition}", step.id);
                    while let Some((offset, text)) = cues.next_if(|(offset, _)| *offset < end) {
                        step.cues.push(workout_cue(offset - start, text));
                    }
                    nodes.push(NodeDraft::Step(step));
                    start = end;
                }
            }
            if cues.next().is_some() {
                return Err(unsupported("Workout cue outside IntervalsT duration"));
            }
        }
    }
    Ok(())
}
fn append_text(
    path: &[String],
    metadata: &mut BTreeMap<String, String>,
    text: &str,
) -> Result<(), ZwoError> {
    if !text_valid(text) {
        return Err(ZwoError::Malformed);
    }
    if path.len() == 2
        && matches!(
            path[1].as_str(),
            "name" | "author" | "description" | "sportType"
        )
    {
        metadata
            .get_mut(&path[1])
            .ok_or(ZwoError::Malformed)?
            .push_str(text);
        Ok(())
    } else if text.trim().is_empty() {
        Ok(())
    } else {
        Err(ZwoError::Malformed)
    }
}
pub fn decode(bytes: &[u8], revision_id: String) -> Result<ImportedZwo, ZwoError> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(ZwoError::TooLarge);
    }
    let xml = std::str::from_utf8(bytes).map_err(|_| ZwoError::Malformed)?;
    if !text_valid(xml) {
        return Err(ZwoError::Malformed);
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_comments = true;
    let mut path = Vec::<String>::new();
    let mut metadata = BTreeMap::<String, String>::new();
    let mut nodes = Vec::new();
    let mut cues = Vec::new();
    let mut cue_count = 0;
    let mut flattened_cues = false;
    let mut changed_cue_duration = false;
    let (mut root_seen, mut workout_seen, mut declaration_seen) = (false, false, false);
    loop {
        match reader.read_event().map_err(|_| ZwoError::Malformed)? {
            event @ (Event::Start(_) | Event::Empty(_)) => {
                let empty = matches!(event, Event::Empty(_));
                let start = match event {
                    Event::Start(start) | Event::Empty(start) => start,
                    _ => unreachable!(),
                };
                let name = start.name().as_ref().to_owned();
                let mut attributes = attributes(&start)?;
                match path.as_slice() {
                    [] if !root_seen && name == "workout_file" => {
                        root_seen = true;
                        if !attributes.is_empty() {
                            return Err(unsupported("workout_file attributes"));
                        }
                    }
                    [root] if root == "workout_file" => {
                        if !attributes.is_empty() {
                            return Err(unsupported(format!("{name} attributes")));
                        }
                        if name == "workout" && !workout_seen {
                            workout_seen = true;
                        } else if matches!(
                            name.as_str(),
                            "name" | "author" | "description" | "sportType"
                        ) && !metadata.contains_key(&name)
                        {
                            metadata.insert(name.clone(), String::new());
                        } else {
                            return Err(unsupported(name));
                        }
                    }
                    [root, workout] if root == "workout_file" && workout == "workout" => {
                        if nodes.len() >= MAX_AUTHORED_NODES {
                            return Err(ZwoError::TooLarge);
                        }
                        nodes.push(interval(&name, attributes, nodes.len())?);
                    }
                    [_, workout, _] if workout == "workout" && name == "textevent" => {
                        cue_count += 1;
                        if cue_count > MAX_AUTHORED_CUES {
                            return Err(ZwoError::TooLarge);
                        }
                        let offset = number(&mut attributes, "timeoffset", 3)?;
                        let text = attributes
                            .remove("message")
                            .ok_or_else(|| unsupported("Missing workout cue text"))?;
                        if !text_valid(&text) {
                            return Err(ZwoError::Malformed);
                        }
                        if let Some(duration) = attributes.remove("duration") {
                            changed_cue_duration |=
                                fixed(&duration, 3, "duration")? != WORKOUT_CUE_DISPLAY_MS;
                        }
                        if let Some(key) = attributes.keys().next() {
                            return Err(unsupported(format!("{name}.{key}")));
                        }
                        cues.push((offset, text));
                    }
                    _ => return Err(unsupported(name)),
                }
                if !empty {
                    path.push(name);
                }
            }
            Event::End(end) => {
                if path.len() == 3 && !cues.is_empty() {
                    flattened_cues |= path[2] == "IntervalsT";
                    attach_cues(&mut nodes, std::mem::take(&mut cues))?;
                }
                if path.pop().as_deref() != Some(end.name().as_ref()) {
                    return Err(ZwoError::Malformed);
                }
            }
            Event::Text(text) => append_text(
                &path,
                &mut metadata,
                &text.xml_content(quick_xml::XmlVersion::Explicit1_0),
            )?,
            Event::CData(text) => {
                if path.len() != 2 || !metadata.contains_key(&path[1]) {
                    return Err(ZwoError::Malformed);
                }
                append_text(
                    &path,
                    &mut metadata,
                    &text.xml_content(quick_xml::XmlVersion::Explicit1_0),
                )?;
            }
            Event::GeneralRef(reference) => {
                if path.len() != 2 || !metadata.contains_key(&path[1]) {
                    return Err(ZwoError::Malformed);
                }
                let escaped = format!(
                    "&{};",
                    reference.xml_content(quick_xml::XmlVersion::Explicit1_0)
                );
                let text =
                    quick_xml::escape::unescape(&escaped).map_err(|_| ZwoError::Malformed)?;
                append_text(&path, &mut metadata, &text)?;
            }
            Event::Decl(declaration) if !root_seen && !declaration_seen => {
                declaration_seen = true;
                if declaration
                    .version()
                    .map_err(|_| ZwoError::Malformed)?
                    .as_ref()
                    != "1.0"
                    || declaration
                        .encoding()
                        .transpose()
                        .map_err(|_| ZwoError::Malformed)?
                        .is_some_and(|encoding| !encoding.eq_ignore_ascii_case("utf-8"))
                {
                    return Err(unsupported("XML version or encoding"));
                }
            }
            Event::Comment(_) => {}
            Event::Eof => break,
            Event::DocType(_) => return Err(unsupported("XML DTD/entities")),
            _ => return Err(ZwoError::Malformed),
        }
    }
    if !root_seen || !workout_seen || !path.is_empty() {
        return Err(ZwoError::Malformed);
    }
    if metadata.remove("sportType").as_deref().map(str::trim) != Some("bike") {
        return Err(unsupported("sportType must explicitly be bike"));
    }
    let name = metadata
        .remove("name")
        .ok_or_else(|| unsupported("Missing name"))?;
    let workout = Workout::validate(WorkoutDraft {
        header: Header {
            version: DOCUMENT_VERSION,
            id: revision_id,
            name,
            sport: Sport::Cycling,
        },
        nodes,
    })
    .map_err(ZwoError::InvalidWorkout)?;
    let mut notices: Vec<_> = metadata
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(field, _)| {
            ConversionNotice::document(
                field,
                "This descriptive metadata is not stored in the internal workout.",
            )
        })
        .collect();
    if flattened_cues {
        notices.push(ConversionNotice::document("repeats", "Repeat blocks with workout cues are expanded into individual intervals to preserve each cue's position."));
    }
    if changed_cue_duration {
        notices.push(ConversionNotice::document("cue duration", "Workout cues are displayed for 10 seconds of active workout time. The file specifies a different display duration."));
    }
    Ok(ImportedZwo { workout, notices })
}
