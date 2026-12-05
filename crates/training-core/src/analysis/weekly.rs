use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeeklyRide {
    pub start_utc_ms: i64,
    pub active_ms: u64,
    pub distance_m: Option<f64>,
    pub distance_estimated: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WeekTotal {
    pub start_utc_ms: i64,
    pub ride_count: u32,
    pub active_ms: u64,
    pub distance_m: Option<f64>,
    pub distance_includes_estimated: bool,
    pub rides_without_distance: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeeklyTotalsError {
    InvalidBoundaries,
    Overflow,
}

/// Validate platform-provided week boundaries and return the half-open ride query range.
pub fn week_range(week_starts_utc_ms: &[i64]) -> Result<Range<i64>, WeeklyTotalsError> {
    let [first, .., last] = week_starts_utc_ms else {
        return Err(WeeklyTotalsError::InvalidBoundaries);
    };
    if week_starts_utc_ms.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(WeeklyTotalsError::InvalidBoundaries);
    }
    Ok(*first..*last)
}

/// Assign each ride to the week containing its start, including empty weeks.
pub fn weekly_totals(
    rides: &[WeeklyRide],
    week_starts_utc_ms: &[i64],
) -> Result<Vec<WeekTotal>, WeeklyTotalsError> {
    let range = week_range(week_starts_utc_ms)?;
    let mut totals: Vec<_> = week_starts_utc_ms[..week_starts_utc_ms.len() - 1]
        .iter()
        .map(|&start_utc_ms| WeekTotal {
            start_utc_ms,
            ..WeekTotal::default()
        })
        .collect();
    for ride in rides
        .iter()
        .filter(|ride| range.contains(&ride.start_utc_ms))
    {
        let index = week_starts_utc_ms.partition_point(|&start| start <= ride.start_utc_ms) - 1;
        let total = &mut totals[index];
        total.ride_count = total
            .ride_count
            .checked_add(1)
            .ok_or(WeeklyTotalsError::Overflow)?;
        total.active_ms = total
            .active_ms
            .checked_add(ride.active_ms)
            .ok_or(WeeklyTotalsError::Overflow)?;
        if let Some(distance) = ride.distance_m {
            let distance_m = total.distance_m.unwrap_or(0.0) + distance;
            if !distance_m.is_finite() {
                return Err(WeeklyTotalsError::Overflow);
            }
            total.distance_m = Some(distance_m);
            total.distance_includes_estimated |= ride.distance_estimated;
        } else {
            total.rides_without_distance += 1;
        }
    }
    Ok(totals)
}
