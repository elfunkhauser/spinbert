//! Portable FIT adapter. Canonical samples and averages remain owned by training-core.
use embedded_io_adapters::std::FromStd;
use rustyfit::{
    Encoder,
    profile::{mesgdef, typedef},
    proto::{FIT, Message},
};
use std::io::Cursor;
use training_core::activity::summarize;

use crate::activity_export::timer_spans;
pub use crate::activity_export::{EncodedActivity as EncodedFit, ExportInput, TimerMark};
#[cfg(test)]
use training_core::activity::ActivitySample;

fn timestamp(start: i64, elapsed: u64) -> Result<typedef::DateTime, &'static str> {
    let offset = i64::try_from(elapsed).map_err(|_| "Activity timestamp is too large.")?;
    let utc = start
        .checked_add(offset)
        .ok_or("Activity timestamp is too large.")?;
    let t = typedef::DateTime::from_unix_timestamp(utc.div_euclid(1000));
    if t.0 < typedef::DateTime::MIN.0 || t.0 == u32::MAX {
        return Err("Activity date is outside the supported FIT range.");
    }
    Ok(t)
}
fn quantize(value: Option<f64>, scale: f64, invalid: u64, warnings: &mut Vec<String>) -> u64 {
    let Some(value) = value else {
        return invalid;
    };
    let rounded = (value * scale).round();
    if !rounded.is_finite() || rounded < 0.0 || rounded >= invalid as f64 {
        let warning = "Some values cannot be represented in FIT and were omitted, including negative power if present.";
        if !warnings.iter().any(|existing| existing == warning) {
            warnings.push(warning.into());
        }
        return invalid;
    }
    rounded as u64
}
pub fn encode(input: &ExportInput) -> Result<EncodedFit, &'static str> {
    let spans = timer_spans(input)?;
    let elapsed = u32::try_from(input.elapsed_ms)
        .ok()
        .filter(|v| *v != u32::MAX)
        .ok_or("Activity duration exceeds FIT limits.")?;
    let active =
        u32::try_from(input.active_ms).map_err(|_| "Activity duration exceeds FIT limits.")?;
    let start = timestamp(input.start_utc_ms, 0)?;
    let end = timestamp(input.start_utc_ms, input.elapsed_ms)?;
    let summary = summarize(&input.samples).map_err(|_| "Stored activity samples are invalid.")?;
    if summary
        .iter()
        .flatten()
        .any(|s| s.coverage_ms > input.active_ms)
    {
        return Err("Stored metric coverage exceeds active time.");
    }
    let mut warnings = vec!["FIT rounds timestamps to whole seconds and measurements to supported precision. Exact timing and measurement coverage remain saved locally.".into()];
    if input.samples.iter().any(|s| {
        s.speed
            .as_ref()
            .is_some_and(|v| v.quality == training_core::activity::Quality::Estimated)
            || s.distance
                .as_ref()
                .is_some_and(|v| v.quality == training_core::activity::Quality::Estimated)
    }) {
        warnings.push("Indoor speed and distance are estimates.".into());
    }
    if input.interrupted {
        warnings.push("This interrupted activity exports only its confirmed saved portion.".into());
    }
    if summary
        .iter()
        .any(|s| s.map_or(0, |s| s.coverage_ms) < input.active_ms)
    {
        warnings.push("Some metrics contain gaps. Averages use valid measurement time; other apps may calculate different averages.".into());
    }
    let mut fit = FIT::default();
    let mut id = mesgdef::FileId::new();
    id.r#type = typedef::File::ACTIVITY;
    id.manufacturer = typedef::Manufacturer::DEVELOPMENT;
    id.product = 0;
    id.time_created = start;
    id.product_name = "Spinbert".into();
    fit.messages.push(Message::from(id));
    if input.sources.len() > 254 {
        return Err("Too many recorded sources for this FIT export.");
    }
    for (index, source) in std::iter::once("Training application")
        .chain(input.sources.iter().map(String::as_str))
        .enumerate()
    {
        let mut device = mesgdef::DeviceInfo::new();
        device.timestamp = start;
        device.device_index =
            typedef::DeviceIndex(u8::try_from(index).map_err(|_| "Too many sources.")?);
        device.descriptor = source.into();
        if index == 0 {
            device.manufacturer = typedef::Manufacturer::DEVELOPMENT;
            device.product = 0;
        }
        fit.messages.push(Message::from(device));
    }
    // Split fragments already follow canonical session-second boundaries. Combine each
    // second using the same core coverage-weighted summary, never notification averages.
    let mut timeline: Vec<(u64, u8, Message)> = Vec::new();
    for span in spans {
        for (elapsed_ms, running) in [(span.start, true), (span.end, false)] {
            let mut event = mesgdef::Event::new();
            event.timestamp = timestamp(input.start_utc_ms, elapsed_ms)?;
            event.event = typedef::Event::TIMER;
            event.event_type = if running {
                typedef::EventType::START
            } else {
                typedef::EventType::STOP_ALL
            };
            timeline.push((elapsed_ms, 0, Message::from(event)));
        }
    }
    let mut index = 0;
    while index < input.samples.len() {
        let bin = input.samples[index].start_ms / 1000;
        let begin = index;
        while index < input.samples.len() && input.samples[index].start_ms / 1000 == bin {
            if input.samples[index].end_ms > (bin + 1) * 1000 {
                return Err("Stored sample crosses a canonical second boundary.");
            }
            index += 1;
        }
        let samples = &input.samples[begin..index];
        let metrics = summarize(samples).map_err(|_| "Stored activity samples are invalid.")?;
        let mut record = mesgdef::Record::new();
        record.timestamp = timestamp(
            input.start_utc_ms,
            samples.last().ok_or("Missing sample.")?.end_ms,
        )?;
        record.power = quantize(
            metrics[0].map(|s| s.mean),
            1.0,
            u16::MAX.into(),
            &mut warnings,
        ) as u16;
        record.heart_rate = quantize(
            metrics[1].map(|s| s.mean),
            1.0,
            u8::MAX.into(),
            &mut warnings,
        ) as u8;
        record.cadence = quantize(
            metrics[2].map(|s| s.mean),
            1.0,
            u8::MAX.into(),
            &mut warnings,
        ) as u8;
        record.enhanced_speed = quantize(
            metrics[3].map(|s| s.mean),
            1000.0,
            u32::MAX.into(),
            &mut warnings,
        ) as u32;
        record.distance = quantize(
            samples
                .iter()
                .rev()
                .find_map(|s| s.distance.as_ref().map(|d| d.value)),
            100.0,
            u32::MAX.into(),
            &mut warnings,
        ) as u32;
        timeline.push((
            samples.last().ok_or("Missing sample.")?.end_ms,
            1,
            Message::from(record),
        ));
    }
    timeline.sort_by_key(|(time, rank, _)| (*time, *rank));
    fit.messages
        .extend(timeline.into_iter().map(|(_, _, message)| message));
    let distance = input
        .samples
        .iter()
        .rev()
        .find_map(|s| s.distance.as_ref().map(|d| d.value));
    let mut lap = mesgdef::Lap::new();
    lap.message_index = typedef::MessageIndex(0);
    lap.lap_trigger = typedef::LapTrigger::SESSION_END;
    lap.timestamp = end;
    lap.start_time = start;
    lap.event = typedef::Event::LAP;
    lap.event_type = typedef::EventType::STOP;
    lap.sport = typedef::Sport::CYCLING;
    lap.sub_sport = typedef::SubSport::INDOOR_CYCLING;
    lap.total_elapsed_time = elapsed;
    lap.total_timer_time = active;
    lap.total_distance = quantize(distance, 100.0, u32::MAX.into(), &mut warnings) as u32;
    let mut session = mesgdef::Session::new();
    session.message_index = typedef::MessageIndex(0);
    session.trigger = typedef::SessionTrigger::ACTIVITY_END;
    session.timestamp = end;
    session.start_time = start;
    session.event = typedef::Event::SESSION;
    session.event_type = typedef::EventType::STOP;
    session.sport = typedef::Sport::CYCLING;
    session.sub_sport = typedef::SubSport::INDOOR_CYCLING;
    session.total_elapsed_time = elapsed;
    session.total_timer_time = active;
    session.total_distance = lap.total_distance;
    session.avg_power = quantize(
        summary[0].map(|s| s.mean),
        1.0,
        u16::MAX.into(),
        &mut warnings,
    ) as u16;
    session.avg_heart_rate = quantize(
        summary[1].map(|s| s.mean),
        1.0,
        u8::MAX.into(),
        &mut warnings,
    ) as u8;
    session.avg_cadence = quantize(
        summary[2].map(|s| s.mean),
        1.0,
        u8::MAX.into(),
        &mut warnings,
    ) as u8;
    session.enhanced_avg_speed = quantize(
        summary[3].map(|s| s.mean),
        1000.0,
        u32::MAX.into(),
        &mut warnings,
    ) as u32;
    session.first_lap_index = 0;
    session.num_laps = 1;
    lap.avg_power = session.avg_power;
    lap.avg_heart_rate = session.avg_heart_rate;
    lap.avg_cadence = session.avg_cadence;
    lap.enhanced_avg_speed = session.enhanced_avg_speed;
    fit.messages.push(Message::from(lap));
    fit.messages.push(Message::from(session));
    let mut activity = mesgdef::Activity::new();
    activity.timestamp = end;
    activity.total_timer_time = active;
    activity.num_sessions = 1;
    activity.r#type = typedef::Activity::MANUAL;
    activity.event = typedef::Event::ACTIVITY;
    activity.event_type = typedef::EventType::STOP;
    fit.messages.push(Message::from(activity));
    let mut writer = Cursor::new(Vec::new());
    Encoder::new()
        .encode(&mut FromStd::new(&mut writer), &mut fit)
        .map_err(|_| "FIT encoding failed.")?;
    warnings.sort();
    warnings.dedup();
    Ok(EncodedFit {
        bytes: writer.into_inner(),
        warnings,
    })
}

#[cfg(test)]
pub(crate) mod tests;
