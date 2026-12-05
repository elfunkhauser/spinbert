//! Shared counter derivation after protocol-specific normalization.
use crate::cycling_power::{CrankRevolutions, WheelRevolutions};
const TIMEOUT_MS: u64 = crate::activity::Metric::Cadence.freshness_ms();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterKind {
    CscWheel,
    CyclingPowerWheel,
    Crank,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterReading {
    pub revolutions: u32,
    pub event_time: u16,
}
impl CounterReading {
    pub(crate) fn fits_crank(self) -> bool {
        self.revolutions <= u32::from(u16::MAX)
    }
}
impl From<WheelRevolutions> for CounterReading {
    fn from(v: WheelRevolutions) -> Self {
        Self {
            revolutions: v.cumulative,
            event_time: v.last_event_2048ths,
        }
    }
}
impl From<CrankRevolutions> for CounterReading {
    fn from(v: CrankRevolutions) -> Self {
        Self {
            revolutions: u32::from(v.cumulative),
            event_time: v.last_event_1024ths,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterError {
    InvalidCircumference,
    InvalidCounter,
    ClockWentBackwards,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WheelCircumference(u16);
impl WheelCircumference {
    /// Explicit millimeters. 10 m is an application safety limit, not a guessed default.
    pub fn from_mm(mm: u16) -> Result<Self, CounterError> {
        if mm == 0 || mm > 10_000 {
            return Err(CounterError::InvalidCircumference);
        }
        Ok(Self(mm))
    }
    pub fn mm(self) -> u16 {
        self.0
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterStatus {
    Baseline,
    Moving,
    Stopped,
    Missing,
    Gap,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CounterValues {
    pub status: CounterStatus,
    pub cadence_rpm: Option<f64>,
    pub speed_mps: Option<f64>,
    /// A delta only on accepted movement; never replay it from snapshots/repeated packets.
    pub distance_delta_m: Option<f64>,
}
#[derive(Debug, Clone)]
pub struct CounterTracker {
    kind: CounterKind,
    circumference: Option<WheelCircumference>,
    previous: Option<CounterReading>,
    now_ms: u64,
    received_at_ms: Option<u64>,
    changed_at_ms: u64,
    rate: Option<f64>,
    status: CounterStatus,
}
impl CounterTracker {
    pub fn new(kind: CounterKind) -> Self {
        Self {
            kind,
            circumference: None,
            previous: None,
            now_ms: 0,
            received_at_ms: None,
            changed_at_ms: 0,
            rate: None,
            status: CounterStatus::Missing,
        }
    }
    pub fn circumference(&self) -> Option<WheelCircumference> {
        self.circumference
    }
    pub fn set_circumference(
        &mut self,
        circumference: Option<WheelCircumference>,
    ) -> Result<(), CounterError> {
        if self.kind == CounterKind::Crank && circumference.is_some() {
            return Err(CounterError::InvalidCircumference);
        }
        if circumference != self.circumference {
            self.circumference = circumference;
            self.previous = None;
            self.rate = None;
            self.received_at_ms = None;
            self.status = CounterStatus::Missing;
        }
        Ok(())
    }
    pub fn snapshot(&self, now_ms: u64) -> Result<CounterValues, CounterError> {
        if now_ms < self.now_ms {
            return Err(CounterError::ClockWentBackwards);
        }
        let (status, rate) = match self.received_at_ms {
            None => (CounterStatus::Missing, None),
            Some(received) if now_ms - received >= TIMEOUT_MS => (CounterStatus::Missing, None),
            Some(_)
                if self.status != CounterStatus::Gap
                    && now_ms - self.changed_at_ms >= TIMEOUT_MS =>
            {
                (CounterStatus::Stopped, Some(0.0))
            }
            Some(_) => (self.status, self.rate),
        };
        Ok(self.values(status, rate, None))
    }
    pub fn update(
        &mut self,
        now_ms: u64,
        reading: CounterReading,
    ) -> Result<CounterValues, CounterError> {
        if now_ms < self.now_ms {
            return Err(CounterError::ClockWentBackwards);
        }
        if self.kind == CounterKind::Crank && !reading.fits_crank() {
            return Err(CounterError::InvalidCounter);
        }
        let old_received = self.received_at_ms;
        self.now_ms = now_ms;
        self.received_at_ms = Some(now_ms);
        let Some(previous) = self.previous else {
            self.previous = Some(reading);
            self.changed_at_ms = now_ms;
            self.status = CounterStatus::Baseline;
            return Ok(self.values(self.status, None, None));
        };
        // Silence/disconnect gaps cannot be bridged, even if counters advanced.
        if old_received.is_some_and(|t| now_ms - t >= TIMEOUT_MS) {
            self.previous = Some(reading);
            self.changed_at_ms = now_ms;
            self.rate = None;
            self.status = CounterStatus::Gap;
            return Ok(self.values(self.status, None, None));
        }
        if reading == previous {
            return self.snapshot(now_ms);
        }
        let ticks_per_second = if self.kind == CounterKind::CyclingPowerWheel {
            2048.0
        } else {
            1024.0
        };
        let counter_delta = if self.kind == CounterKind::Crank {
            Some(u32::from(
                (reading.revolutions as u16).wrapping_sub(previous.revolutions as u16),
            ))
        } else {
            reading.revolutions.checked_sub(previous.revolutions)
        };
        let event_delta = reading.event_time.wrapping_sub(previous.event_time);
        let seconds = f64::from(event_delta) / ticks_per_second;
        let rate = counter_delta.map(|delta| f64::from(delta) / seconds);
        let limit = if self.kind == CounterKind::Crank {
            5.0
        } else {
            50.0
        };
        let elapsed_ms = now_ms - self.changed_at_ms;
        let ambiguous_time = elapsed_ms >= (65_536.0 / ticks_per_second * 1_000.0) as u64;
        self.previous = Some(reading);
        self.changed_at_ms = now_ms;
        if ambiguous_time
            || event_delta == 0
            || counter_delta == Some(0)
            || rate.is_none_or(|r| !r.is_finite() || r > limit)
        {
            self.rate = None;
            self.status = CounterStatus::Gap;
            return Ok(self.values(self.status, None, None));
        }
        // Keep valid wheel movement, but do not publish a rate averaged across the stop.
        self.rate = rate.filter(|_| elapsed_ms < TIMEOUT_MS);
        self.status = if self.rate.is_some() {
            CounterStatus::Moving
        } else {
            CounterStatus::Baseline
        };
        let distance = if self.kind == CounterKind::Crank {
            None
        } else {
            self.circumference
                .map(|c| f64::from(counter_delta.unwrap_or(0)) * f64::from(c.mm()) / 1_000.0)
        };
        Ok(self.values(self.status, self.rate, distance))
    }
    fn values(
        &self,
        status: CounterStatus,
        rate: Option<f64>,
        distance_delta_m: Option<f64>,
    ) -> CounterValues {
        CounterValues {
            status,
            cadence_rpm: if self.kind == CounterKind::Crank {
                rate.map(|r| r * 60.0)
            } else {
                None
            },
            speed_mps: if self.kind == CounterKind::Crank {
                None
            } else {
                rate.zip(self.circumference)
                    .map(|(r, c)| r * f64::from(c.mm()) / 1_000.0)
            },
            distance_delta_m,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reading(revolutions: u32, event_time: u16) -> CounterReading {
        CounterReading {
            revolutions,
            event_time,
        }
    }
    #[test]
    fn both_wheel_protocols_share_units_and_do_not_replay_distance() {
        assert_eq!(
            CounterReading::from(WheelRevolutions {
                cumulative: 42,
                last_event_2048ths: 2048
            }),
            reading(42, 2048)
        );
        assert_eq!(
            CounterReading::from(CrankRevolutions {
                cumulative: 42,
                last_event_1024ths: 1024
            }),
            reading(42, 1024)
        );

        for (kind, ticks) in [
            (CounterKind::CscWheel, 1024),
            (CounterKind::CyclingPowerWheel, 2048),
        ] {
            let mut tracker = CounterTracker::new(kind);
            tracker
                .set_circumference(Some(WheelCircumference::from_mm(2100).unwrap()))
                .unwrap();
            assert_eq!(
                tracker.update(0, reading(100, 0)).unwrap().status,
                CounterStatus::Baseline
            );
            let v = tracker.update(1000, reading(102, ticks)).unwrap();
            assert_eq!(v.speed_mps, Some(4.2));
            assert_eq!(v.distance_delta_m, Some(4.2));
            assert_eq!(v.cadence_rpm, None);
            let mut wrapping = CounterTracker::new(kind);
            wrapping
                .set_circumference(Some(WheelCircumference::from_mm(2100).unwrap()))
                .unwrap();
            wrapping.update(0, reading(100, 65000)).unwrap();
            assert_eq!(
                wrapping
                    .update(1000, reading(102, 65000_u16.wrapping_add(ticks)))
                    .unwrap()
                    .speed_mps,
                Some(4.2)
            );

            assert_eq!(tracker.snapshot(1100).unwrap().distance_delta_m, None);
            assert_eq!(
                tracker
                    .update(1200, reading(102, ticks))
                    .unwrap()
                    .distance_delta_m,
                None
            );
        }
    }
    #[test]
    fn crank_and_event_wrap_are_allowed_wheel_decreases_are_not() {
        let mut crank = CounterTracker::new(CounterKind::Crank);
        crank.update(0, reading(65534, 65000)).unwrap();
        assert_eq!(
            crank.update(2000, reading(1, 2536)).unwrap().cadence_rpm,
            Some(60.0)
        );
        for kind in [CounterKind::CscWheel, CounterKind::CyclingPowerWheel] {
            let mut tracker = CounterTracker::new(kind);
            tracker.update(0, reading(u32::MAX, 65000)).unwrap();
            assert_eq!(
                tracker.update(1000, reading(0, 488)).unwrap().status,
                CounterStatus::Gap
            );
            assert_eq!(
                tracker.update(2000, reading(1, 1512)).unwrap().status,
                CounterStatus::Moving
            );
        }
    }
    #[test]
    fn fresh_repeated_counters_stop_but_silence_is_missing() {
        let mut tracker = CounterTracker::new(CounterKind::Crank);
        tracker.update(0, reading(1, 0)).unwrap();
        assert_eq!(
            tracker.update(1000, reading(2, 1024)).unwrap().cadence_rpm,
            Some(60.0)
        );
        for now in [2000, 3000] {
            assert_eq!(
                tracker.update(now, reading(2, 1024)).unwrap().cadence_rpm,
                Some(60.0)
            );
        }
        assert_eq!(
            tracker.update(4000, reading(2, 1024)).unwrap().cadence_rpm,
            Some(0.0)
        );
        assert_eq!(
            tracker.snapshot(7000).unwrap().status,
            CounterStatus::Missing
        );
        assert_eq!(
            tracker.update(8000, reading(12, 11264)).unwrap().status,
            CounterStatus::Gap
        );
        assert_eq!(
            tracker
                .update(9000, reading(13, 12288))
                .unwrap()
                .cadence_rpm,
            Some(60.0)
        );
    }
    #[test]
    fn invalid_deltas_reset_the_baseline() {
        let mut tracker = CounterTracker::new(CounterKind::Crank);
        tracker.update(0, reading(100, 0)).unwrap();
        for (now, count, time) in [(1000, 101, 0), (2000, 102, 1), (2500, 0, 1024)] {
            let v = tracker.update(now, reading(count, time)).unwrap();
            assert_eq!(v.status, CounterStatus::Gap);
            assert_eq!(v.cadence_rpm, None);
        }
        assert_eq!(
            tracker.update(2499, reading(1, 2048)),
            Err(CounterError::ClockWentBackwards)
        );
        assert_eq!(
            tracker.update(2600, reading(65536, 2048)),
            Err(CounterError::InvalidCounter)
        );
    }
    #[test]
    fn circumference_is_explicit_and_changes_require_a_new_baseline() {
        assert_eq!(
            WheelCircumference::from_mm(0),
            Err(CounterError::InvalidCircumference)
        );
        assert_eq!(
            WheelCircumference::from_mm(10001),
            Err(CounterError::InvalidCircumference)
        );
        let mut tracker = CounterTracker::new(CounterKind::CscWheel);
        tracker.update(0, reading(1, 0)).unwrap();
        let v = tracker.update(1000, reading(2, 1024)).unwrap();
        assert_eq!(v.speed_mps, None);
        assert_eq!(v.distance_delta_m, None);
        tracker
            .set_circumference(Some(WheelCircumference::from_mm(2000).unwrap()))
            .unwrap();
        assert_eq!(
            tracker.update(2000, reading(3, 2048)).unwrap().status,
            CounterStatus::Baseline
        );
        let old = tracker.update(3000, reading(4, 3072)).unwrap();
        tracker
            .set_circumference(Some(WheelCircumference::from_mm(2100).unwrap()))
            .unwrap();
        assert_eq!(
            tracker
                .update(4000, reading(5, 4096))
                .unwrap()
                .distance_delta_m,
            None
        );
        assert_eq!(
            tracker
                .update(5000, reading(6, 5120))
                .unwrap()
                .distance_delta_m,
            Some(2.1)
        );
        assert_eq!(old.distance_delta_m, Some(2.0));
    }
    #[test]
    fn full_event_timer_wrap_after_stationary_period_is_ambiguous() {
        let mut tracker = CounterTracker::new(CounterKind::CyclingPowerWheel);
        tracker.update(0, reading(1, 0)).unwrap();
        for now in 1..32 {
            tracker.update(now * 1000, reading(1, 0)).unwrap();
        }
        assert_eq!(
            tracker.update(32000, reading(2, 2048)).unwrap().status,
            CounterStatus::Gap
        );
    }
}
