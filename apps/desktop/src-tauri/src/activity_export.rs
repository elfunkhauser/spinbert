//! Shared inputs for desktop saved-ride format adapters.
use std::ops::Range;
use time::{OffsetDateTime, macros::format_description};
use training_core::activity::ActivitySample;

#[derive(Clone, Copy, Debug, Default, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ActivityExportFormat {
    #[default]
    Fit,
    Tcx,
    Csv,
}

pub struct TimerMark {
    pub elapsed_ms: u64,
    pub running: bool,
}
pub struct ExportInput {
    pub start_utc_ms: i64,
    pub elapsed_ms: u64,
    pub active_ms: u64,
    pub samples: Vec<ActivitySample>,
    pub timers: Vec<TimerMark>,
    pub sources: Vec<String>,
    pub interrupted: bool,
}
pub struct EncodedActivity {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

pub(crate) fn timestamp_utc(start_ms: i64, elapsed_ms: u64) -> Result<String, &'static str> {
    let time = i64::try_from(elapsed_ms)
        .ok()
        .and_then(|offset| start_ms.checked_add(offset))
        .and_then(|millis| {
            OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000).ok()
        })
        .filter(|time| (1..=9999).contains(&time.year()))
        .ok_or("Activity date is outside the supported range.")?;
    time.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    ))
    .map_err(|_| "Activity date is outside the supported range.")
}

pub(crate) fn timer_spans(input: &ExportInput) -> Result<Vec<Range<u64>>, &'static str> {
    if !input
        .timers
        .first()
        .is_some_and(|t| t.running && t.elapsed_ms == 0)
    {
        return Err("Stored activity is missing its initial timer event.");
    }
    if input.active_ms > input.elapsed_ms
        || input
            .samples
            .last()
            .is_some_and(|s| s.end_ms > input.elapsed_ms)
    {
        return Err("Stored activity durations are inconsistent.");
    }
    let mut spans = Vec::new();
    let mut timer_active = 0_u64;
    let mut running_since = None;
    let mut previous = 0;
    for mark in &input.timers {
        if mark.elapsed_ms < previous || mark.elapsed_ms > input.elapsed_ms {
            return Err("Stored timer order is invalid.");
        }
        previous = mark.elapsed_ms;
        if mark.running {
            if running_since.replace(mark.elapsed_ms).is_some() {
                return Err("Stored timer transitions are invalid.");
            }
        } else if let Some(since) = running_since.take() {
            timer_active += mark.elapsed_ms - since;
            spans.push(since..mark.elapsed_ms);
        }
    }
    if running_since.is_some() || timer_active != input.active_ms {
        return Err("Stored timer transitions do not match active time.");
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::timestamp_utc;

    #[test]
    fn formats_utc_with_exactly_three_fractional_digits() {
        for (start, elapsed, expected) in [
            (-62_135_596_800_000, 0, "0001-01-01T00:00:00.000Z"),
            (-1, 0, "1969-12-31T23:59:59.999Z"),
            (-1, 1, "1970-01-01T00:00:00.000Z"),
            (0, 7, "1970-01-01T00:00:00.007Z"),
            (253_402_300_799_999, 0, "9999-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(timestamp_utc(start, elapsed).unwrap(), expected);
        }
        for (start, elapsed) in [
            (-62_135_596_800_001, 0),
            (253_402_300_799_999, 1),
            (i64::MAX, 1),
            (0, u64::MAX),
        ] {
            assert_eq!(
                timestamp_utc(start, elapsed),
                Err("Activity date is outside the supported range.")
            );
        }
    }
}
