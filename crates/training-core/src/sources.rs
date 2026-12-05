//! Deterministic source selection and valid-segment distance. No clocks or device I/O.
use crate::{
    activity::Quality,
    csc::CscMeasurement,
    cycling_power::CyclingPowerMeasurement,
    ftms::{IndoorBikeRecord, MetricSample},
    heart_rate::{HeartRateMeasurement, SensorContact},
    revolutions::{CounterKind, CounterReading, CounterTracker, WheelCircumference},
    workout::check_id,
};
use std::collections::{BTreeMap, BTreeSet};

mod coverage;
mod power_window;
pub use coverage::DistanceCoverage;

const MAX_SOURCES: usize = 128;
const RECOVERY_MS: u64 = 2_000;
const MAX_DISTANCE_SPEED_MPS: f64 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Ftms,
    HeartRate,
    CyclingPower,
    Csc,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceId {
    pub device_id: String,
    pub channel: Channel,
}
#[derive(Debug, Clone)]
pub enum Measurement {
    Ftms(IndoorBikeRecord),
    HeartRate(HeartRateMeasurement),
    CyclingPower(CyclingPowerMeasurement),
    Csc(CscMeasurement),
}
impl Measurement {
    fn channel(&self) -> Channel {
        match self {
            Self::Ftms(_) => Channel::Ftms,
            Self::HeartRate(_) => Channel::HeartRate,
            Self::CyclingPower(_) => Channel::CyclingPower,
            Self::Csc(_) => Channel::Csc,
        }
    }
}
pub use crate::activity::Metric;
pub const METRICS: [Metric; 5] = [
    Metric::Power,
    Metric::HeartRate,
    Metric::Cadence,
    Metric::Speed,
    Metric::Distance,
];
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceKey {
    pub id: SourceId,
    pub generation: u64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedMetric {
    pub source: SourceKey,
    pub sample: MetricSample,
    /// Recording must stop sample coverage here even if the next tick is delayed.
    pub valid_until_ms: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeReason {
    Availability,
    Preference,
    DistanceDiscontinuity,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceChange {
    pub metric: Metric,
    pub at_ms: u64,
    pub previous: Option<SourceKey>,
    pub next: Option<SourceKey>,
    pub reason: ChangeReason,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistanceMethod {
    Device,
    SpeedTime,
    Mixed,
    VirtualSpeed,
    MixedVirtual,
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DistanceTotal {
    pub meters: f64,
    pub coverage_ms: u64,
    pub calculated_coverage_ms: u64,
    pub virtual_coverage_ms: u64,
}
impl DistanceTotal {
    /// A covered interval can establish a known total of zero meters.
    pub fn available(self) -> bool {
        self.coverage_ms > 0
    }

    pub fn method(self) -> Option<DistanceMethod> {
        self.available()
            .then_some(if self.virtual_coverage_ms == self.coverage_ms {
                DistanceMethod::VirtualSpeed
            } else if self.virtual_coverage_ms > 0 {
                DistanceMethod::MixedVirtual
            } else if self.calculated_coverage_ms == 0 {
                DistanceMethod::Device
            } else if self.calculated_coverage_ms == self.coverage_ms {
                DistanceMethod::SpeedTime
            } else {
                DistanceMethod::Mixed
            })
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct SelectionUpdate {
    pub trainer_speed: Option<SelectedMetric>,
    /// Fixed order: power, HR, cadence, speed, distance. Distance sample is source cumulative meters, not session total.
    pub metrics: [Option<SelectedMetric>; 5],
    pub changes: Vec<SourceChange>,
    pub distance: DistanceTotal,
    /// Newly accepted disjoint spans for this operation, never reconstructed by rendering.
    pub distance_coverage: Vec<DistanceCoverage>,
    /// Source of the last covered distance contribution, retained with the known total.
    pub distance_source: Option<SelectedMetric>,
}
impl SelectionUpdate {
    /// Current usable input interval, distinct from the retained ride total.
    pub fn distance_input_window(&self, now_ms: u64) -> Option<std::ops::Range<u64>> {
        let mut window: Option<std::ops::Range<u64>> = None;
        for metric in [Metric::Distance, Metric::Speed] {
            let Some(selected) = self.metrics[metric as usize].as_ref() else {
                continue;
            };
            if selected.sample.received_at_ms > now_ms
                || now_ms >= selected.valid_until_ms
                || (metric == Metric::Speed && selected.sample.value > MAX_DISTANCE_SPEED_MPS)
            {
                continue;
            }
            window = Some(match window {
                Some(prior) => {
                    prior.start.min(selected.sample.received_at_ms)
                        ..prior.end.max(selected.valid_until_ms)
                }
                None => selected.sample.received_at_ms..selected.valid_until_ms,
            });
        }
        window
    }
    pub(crate) fn distance_input_available(&self, now_ms: u64) -> bool {
        self.distance_input_window(now_ms).is_some()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceError {
    InvalidSource,
    Capacity,
    InvalidGeneration,
    ClockWentBackwards,
    InvalidMeasurement,
}
#[derive(Debug, Clone, Default)]
struct Field {
    sample: Option<MetricSample>,
    last_at_ms: Option<u64>,
    valid_since_ms: u64,
}
impl Field {
    fn update(&mut self, metric: Metric, sample: Option<MetricSample>, at_ms: u64) {
        let received = sample.map_or(at_ms, |s| s.received_at_ms);
        if self.last_at_ms.is_some_and(|t| received <= t) {
            return;
        }
        if self
            .sample
            .is_none_or(|s| received.saturating_sub(s.received_at_ms) >= metric.freshness_ms())
        {
            self.valid_since_ms = received;
        }
        self.last_at_ms = Some(received);
        self.sample = sample.filter(|s| {
            s.value.is_finite()
                && (metric == Metric::Power || s.value >= 0.0)
                && (metric != Metric::HeartRate || s.value > 0.0)
                && (!matches!(metric, Metric::Power | Metric::HeartRate)
                    || s.quality == Quality::Measured)
        });
    }
    fn eligible(&self, metric: Metric, now_ms: u64) -> bool {
        self.sample.is_some_and(|s| {
            now_ms
                .checked_sub(s.received_at_ms)
                .is_some_and(|age| age < metric.freshness_ms())
        })
    }
}
#[derive(Debug, Clone)]
struct Stream {
    generation: u64,
    connected: bool,
    fields: [Field; 5],
    wheel: CounterTracker,
    crank: CounterTracker,
    wheel_meters: f64,
    wheel_observed: bool,
    wheel_boundary_ms: Option<u64>,
}
impl Stream {
    fn new(channel: Channel, generation: u64) -> Self {
        Self {
            generation,
            connected: true,
            fields: std::array::from_fn(|_| Field::default()),
            wheel: CounterTracker::new(if channel == Channel::CyclingPower {
                CounterKind::CyclingPowerWheel
            } else {
                CounterKind::CscWheel
            }),
            crank: CounterTracker::new(CounterKind::Crank),
            wheel_meters: 0.0,
            wheel_observed: false,
            wheel_boundary_ms: None,
        }
    }
    fn fresh_after(&mut self, channel: Channel, after_ms: u64) {
        let mut next = Self::new(channel, self.generation);
        next.connected = self.connected;
        next.wheel_meters = self.wheel_meters;
        next.wheel_observed = self.wheel_observed;
        next.wheel
            .set_circumference(self.wheel.circumference())
            .expect("existing typed wheel circumference");
        next.wheel_boundary_ms = Some(after_ms);
        next.fields = std::array::from_fn(|_| Field {
            last_at_ms: Some(after_ms),
            ..Field::default()
        });
        *self = next;
    }
    fn counters(
        &mut self,
        wheel: Option<CounterReading>,
        crank: Option<CounterReading>,
        now_ms: u64,
    ) -> Result<(), SourceError> {
        self.wheel_observed |= wheel.is_some();
        if let Some(reading) = wheel.filter(|_| self.wheel_boundary_ms.is_none_or(|at| now_ms > at))
        {
            let values = self
                .wheel
                .update(now_ms, reading)
                .map_err(|_| SourceError::InvalidMeasurement)?;
            if let Some(delta) = values.distance_delta_m {
                self.wheel_meters += delta;
            }
            self.fields[Metric::Speed as usize].update(
                Metric::Speed,
                values.speed_mps.map(|value| MetricSample {
                    value,
                    received_at_ms: now_ms,
                    quality: Quality::Estimated,
                }),
                now_ms,
            );
            self.fields[Metric::Distance as usize].update(
                Metric::Distance,
                (values.speed_mps.is_some() || values.distance_delta_m.is_some()).then_some(
                    MetricSample {
                        value: self.wheel_meters,
                        received_at_ms: now_ms,
                        quality: Quality::Estimated,
                    },
                ),
                now_ms,
            );
        }
        if let Some(reading) = crank {
            let values = self
                .crank
                .update(now_ms, reading)
                .map_err(|_| SourceError::InvalidMeasurement)?;
            self.fields[Metric::Cadence as usize].update(
                Metric::Cadence,
                values.cadence_rpm.map(|value| MetricSample {
                    value,
                    received_at_ms: now_ms,
                    quality: if values.status == crate::revolutions::CounterStatus::Stopped {
                        Quality::Estimated
                    } else {
                        Quality::Measured
                    },
                }),
                now_ms,
            );
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Default)]
pub struct SourceSelector {
    virtual_speed: Option<(f64, f64)>,
    effective_speed: Option<SelectedMetric>,
    streams: BTreeMap<SourceId, Stream>,
    preferences: [Vec<SourceId>; 5],
    exclusive: [bool; 5],
    selected: [Option<SourceKey>; 5],
    display_power: power_window::PowerWindow,
    now_ms: u64,
    active: bool,
    segment_start_ms: u64,
    distance_baseline: Option<SelectedMetric>,
    distance: DistanceTotal,
    distance_source: Option<SelectedMetric>,
    coverage_sequence: u64,
    covered_until_ms: u64,
    millimeter_remainder: f64,
    pending_coverage: Vec<DistanceCoverage>,
    received_after_ms: Option<u64>,
    fresh_resume: bool,
}
impl SourceSelector {
    pub fn virtual_speed(&self) -> Option<(f64, f64)> {
        self.virtual_speed
    }
    /// None selects trainer speed; otherwise weight (kg) and fractional grade.
    pub fn set_virtual_speed(
        &mut self,
        model: Option<(f64, f64)>,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        if model.is_some_and(|(weight, grade)| {
            !weight.is_finite() || weight <= 0.0 || !grade.is_finite()
        }) {
            return Err(SourceError::InvalidMeasurement);
        }
        self.advance(now_ms, true)?;
        if self.virtual_speed != model {
            self.virtual_speed = model;
            self.distance_baseline = None;
            self.segment_start_ms = now_ms;
        }
        Ok(self.evaluate(None))
    }

    fn advance(&mut self, now_ms: u64, count_distance: bool) -> Result<(), SourceError> {
        if now_ms < self.now_ms {
            return Err(SourceError::ClockWentBackwards);
        }
        self.pending_coverage.clear();
        if count_distance {
            self.integrate_speed(now_ms);
        }
        self.now_ms = now_ms;
        Ok(())
    }
    pub fn generation(&self, id: &SourceId) -> Option<u64> {
        self.streams.get(id).map(|s| s.generation)
    }

    /// Time-weighted live readout for the current source, independent of recording and control.
    pub fn three_second_power(&self) -> Option<f64> {
        self.display_power.average(self.now_ms)
    }
    pub fn connect(
        &mut self,
        id: SourceId,
        generation: u64,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        if check_id(&id.device_id).is_err() {
            return Err(SourceError::InvalidSource);
        }
        if generation == 0
            || self
                .streams
                .get(&id)
                .is_some_and(|s| generation <= s.generation)
        {
            return Err(SourceError::InvalidGeneration);
        }
        if !self.streams.contains_key(&id) && self.streams.len() >= MAX_SOURCES {
            return Err(SourceError::Capacity);
        }
        self.advance(now_ms, true)?;
        let circumference = self.streams.get(&id).map(|s| s.wheel.circumference());
        let mut stream = Stream::new(id.channel, generation);
        if let Some(circumference) = circumference {
            stream
                .wheel
                .set_circumference(circumference)
                .expect("existing typed wheel circumference");
        }
        if let Some(after_ms) = self.received_after_ms {
            stream.fresh_after(id.channel, after_ms);
        }
        self.streams.insert(id, stream);
        Ok(self.evaluate(None))
    }
    pub fn disconnect(
        &mut self,
        id: &SourceId,
        generation: u64,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        self.advance(now_ms, true)?;
        if let Some(s) = self.streams.get_mut(id)
            && s.generation == generation
        {
            s.connected = false;
        }
        Ok(self.evaluate(None))
    }
    pub fn preferences(&self, metric: Metric) -> &[SourceId] {
        &self.preferences[metric as usize]
    }
    /// Previously observed metric channels remain selectable through temporary loss.
    pub fn candidates(&self, metric: Metric) -> Vec<(SourceId, bool)> {
        self.streams
            .iter()
            .filter(|(_, stream)| stream.fields[metric as usize].sample.is_some())
            .map(|(id, stream)| {
                (
                    id.clone(),
                    stream.connected
                        && stream.fields[metric as usize].eligible(metric, self.now_ms),
                )
            })
            .collect()
    }
    pub fn set_preferences(
        &mut self,
        metric: Metric,
        ids: Vec<SourceId>,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        self.change_preferences(metric, ids, false, now_ms)
    }

    pub(crate) fn change_preferences(
        &mut self,
        metric: Metric,
        ids: Vec<SourceId>,
        exclusive: bool,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        if ids.len() > MAX_SOURCES
            || ids.iter().any(|id| check_id(&id.device_id).is_err())
            || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        {
            return Err(SourceError::InvalidSource);
        }
        self.advance(now_ms, true)?;
        self.exclusive[metric as usize] = exclusive && !ids.is_empty();
        self.preferences[metric as usize] = ids;
        Ok(self.evaluate(Some(metric)))
    }
    pub fn wheel_settings(
        &self,
    ) -> impl Iterator<Item = (&SourceId, Option<WheelCircumference>, bool)> {
        self.streams
            .iter()
            .filter(|(id, s)| {
                s.connected && matches!(id.channel, Channel::Csc | Channel::CyclingPower)
            })
            .map(|(id, s)| (id, s.wheel.circumference(), s.wheel_observed))
    }
    pub fn set_circumference(
        &mut self,
        id: &SourceId,
        circumference: Option<WheelCircumference>,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        if !matches!(id.channel, Channel::Csc | Channel::CyclingPower) {
            return Err(SourceError::InvalidSource);
        }
        self.advance(now_ms, true)?;
        let s = self.streams.get_mut(id).ok_or(SourceError::InvalidSource)?;
        if s.wheel.circumference() != circumference {
            s.wheel_boundary_ms = Some(now_ms);
            s.wheel
                .set_circumference(circumference)
                .map_err(|_| SourceError::InvalidMeasurement)?;
            s.fields[Metric::Speed as usize] = Field::default();
            s.fields[Metric::Distance as usize] = Field::default();
        }
        Ok(self.evaluate(None))
    }
    pub fn receive(
        &mut self,
        id: &SourceId,
        generation: u64,
        now_ms: u64,
        measurement: &Measurement,
    ) -> Result<SelectionUpdate, SourceError> {
        self.receive_at(id, generation, now_ms, now_ms, measurement)
    }
    /// Preserve receipt time when a serialized native queue processes a sample later.
    pub fn receive_at(
        &mut self,
        id: &SourceId,
        generation: u64,
        received_at_ms: u64,
        now_ms: u64,
        measurement: &Measurement,
    ) -> Result<SelectionUpdate, SourceError> {
        if received_at_ms > now_ms {
            return Err(SourceError::InvalidMeasurement);
        }
        if measurement.channel() != id.channel {
            return Err(SourceError::InvalidMeasurement);
        }
        if let Measurement::Ftms(v) = measurement
            && (v.power.is_some_and(|s| s.received_at_ms > now_ms)
                || [v.speed, v.cadence, v.distance]
                    .into_iter()
                    .flatten()
                    .any(|s| s.received_at_ms > now_ms))
        {
            return Err(SourceError::InvalidMeasurement);
        }
        if let Measurement::Csc(v) = measurement
            && v.crank.is_some_and(|reading| !reading.fits_crank())
        {
            return Err(SourceError::InvalidMeasurement);
        }
        if !self.accepts_receipt(received_at_ms) {
            return Ok(self.evaluate(None));
        }
        self.advance(now_ms, true)?;
        let Some(s) = self
            .streams
            .get_mut(id)
            .filter(|s| s.connected && s.generation == generation)
        else {
            return Ok(self.evaluate(None));
        };
        match measurement {
            Measurement::Ftms(v) => {
                if let Some(power) = v.power {
                    s.fields[Metric::Power as usize].update(
                        Metric::Power,
                        Some(MetricSample {
                            value: f64::from(power.watts),
                            received_at_ms: power.received_at_ms,
                            quality: Quality::Measured,
                        }),
                        now_ms,
                    );
                }
                for (metric, value) in [
                    (Metric::Cadence, v.cadence),
                    (Metric::Speed, v.speed),
                    (Metric::Distance, v.distance),
                ] {
                    if value.is_some() {
                        s.fields[metric as usize].update(metric, value, now_ms);
                    }
                }
            }
            Measurement::HeartRate(v) => s.fields[Metric::HeartRate as usize].update(
                Metric::HeartRate,
                (v.sensor_contact != SensorContact::NotDetected).then_some(MetricSample {
                    value: f64::from(v.beats_per_minute),
                    received_at_ms,
                    quality: Quality::Measured,
                }),
                received_at_ms,
            ),
            Measurement::CyclingPower(v) => {
                s.fields[Metric::Power as usize].update(
                    Metric::Power,
                    (!v.offset_compensation_required).then_some(MetricSample {
                        value: f64::from(v.watts),
                        received_at_ms,
                        quality: Quality::Measured,
                    }),
                    received_at_ms,
                );
                s.counters(
                    v.wheel.map(Into::into),
                    v.crank.map(Into::into),
                    received_at_ms,
                )?;
            }
            Measurement::Csc(v) => s.counters(v.wheel, v.crank, received_at_ms)?,
        }
        Ok(self.evaluate(None))
    }
    pub(crate) fn accepts_receipt(&self, received_at_ms: u64) -> bool {
        self.received_after_ms
            .is_none_or(|after| received_at_ms > after)
    }
    pub fn tick(&mut self, now_ms: u64) -> Result<SelectionUpdate, SourceError> {
        self.advance(now_ms, true)?;
        Ok(self.evaluate(None))
    }
    /// Sleep invalidates transport generations and all measurement baselines, not ride totals.
    pub fn invalidate(&mut self, now_ms: u64) -> Result<SelectionUpdate, SourceError> {
        self.advance(now_ms, false)?;
        self.received_after_ms = Some(now_ms);
        self.fresh_resume = true;
        self.distance_baseline = None;
        self.segment_start_ms = now_ms;
        for (id, stream) in &mut self.streams {
            stream.fresh_after(id.channel, now_ms);
            stream.connected = false;
        }
        Ok(self.evaluate(None))
    }
    pub fn set_active(
        &mut self,
        active: bool,
        now_ms: u64,
    ) -> Result<SelectionUpdate, SourceError> {
        self.advance(now_ms, true)?;
        if active && self.fresh_resume {
            self.received_after_ms = Some(now_ms);
            for (id, stream) in &mut self.streams {
                stream.fresh_after(id.channel, now_ms);
            }
            self.fresh_resume = false;
        }
        if self.active != active {
            self.active = active;
            self.display_power.restart(now_ms);
            self.distance_baseline = None;
            self.segment_start_ms = now_ms;
        }
        Ok(self.evaluate(None))
    }
    /// New recording only; live device connections/preferences stay intact.
    pub fn reset_distance(&mut self, now_ms: u64) -> Result<SelectionUpdate, SourceError> {
        self.advance(now_ms, false)?;
        self.distance = DistanceTotal::default();
        self.covered_until_ms = now_ms;
        self.millimeter_remainder = 0.0;
        self.distance_source = None;
        self.distance_baseline = None;
        self.segment_start_ms = now_ms;
        Ok(self.evaluate(None))
    }
    fn evaluate(&mut self, preference: Option<Metric>) -> SelectionUpdate {
        let mut changes = Vec::new();
        let mut metrics: [Option<SelectedMetric>; 5] = std::array::from_fn(|index| {
            let metric = METRICS[index];
            let candidates: Vec<_> = self
                .streams
                .iter()
                .filter(|(id, s)| {
                    s.connected
                        && s.fields[index].eligible(metric, self.now_ms)
                        && (!self.exclusive[index] || self.preferences[index].contains(id))
                })
                .collect();
            let rank = |id: &SourceId| {
                self.preferences[index]
                    .iter()
                    .position(|v| v == id)
                    .unwrap_or(MAX_SOURCES)
            };
            let best = candidates
                .iter()
                .min_by_key(|(id, _)| (rank(id), *id))
                .copied();
            let current = self.selected[index].as_ref().and_then(|key| {
                candidates
                    .iter()
                    .find(|(id, s)| **id == key.id && s.generation == key.generation)
                    .copied()
            });
            let choice = match (best, current) {
                (Some((id, s)), Some((old, prior)))
                    if id != old
                        && preference != Some(metric)
                        && self.now_ms - s.fields[index].valid_since_ms < RECOVERY_MS =>
                {
                    Some((old, prior))
                }
                _ => best,
            };
            let next = choice.map(|(id, s)| {
                let sample = s.fields[index].sample.expect("eligible field");
                SelectedMetric {
                    source: SourceKey {
                        id: id.clone(),
                        generation: s.generation,
                    },
                    sample,
                    valid_until_ms: sample.received_at_ms.saturating_add(metric.freshness_ms()),
                }
            });
            let key = next.as_ref().map(|v| v.source.clone());
            if self.selected[index] != key {
                changes.push(SourceChange {
                    metric,
                    at_ms: self.now_ms,
                    previous: self.selected[index].clone(),
                    next: key.clone(),
                    reason: if preference == Some(metric) {
                        ChangeReason::Preference
                    } else {
                        ChangeReason::Availability
                    },
                });
                if metric == Metric::Distance {
                    self.distance_baseline = None;
                    self.segment_start_ms = self.now_ms;
                }
                self.selected[index] = key;
            }
            next
        });
        let trainer_speed = self
            .virtual_speed
            .and(metrics[Metric::Speed as usize].clone());
        if let Some((weight, grade)) = self.virtual_speed {
            metrics[Metric::Speed as usize] =
                metrics[Metric::Power as usize].clone().map(|mut power| {
                    power.sample.value =
                        crate::virtual_speed::speed_mps(power.sample.value, weight, grade);
                    power.sample.quality = Quality::Estimated;
                    power
                });
            metrics[Metric::Distance as usize] = None;
            changes.retain(|change| change.metric != Metric::Distance);
        }
        // Canonical speed follows power in virtual mode; raw trainer selection is retained separately.
        changes.retain(|change| change.metric != Metric::Speed);
        let previous = self.effective_speed.as_ref().map(|s| s.source.clone());
        let next = metrics[Metric::Speed as usize]
            .as_ref()
            .map(|s| s.source.clone());
        if previous != next {
            changes.push(SourceChange {
                metric: Metric::Speed,
                at_ms: self.now_ms,
                previous,
                next,
                reason: if preference
                    == Some(if self.virtual_speed.is_some() {
                        Metric::Power
                    } else {
                        Metric::Speed
                    }) {
                    ChangeReason::Preference
                } else {
                    ChangeReason::Availability
                },
            });
        }
        self.effective_speed = metrics[Metric::Speed as usize].clone();
        self.accumulate_distance(metrics[Metric::Distance as usize].as_ref(), &mut changes);
        self.display_power.update(
            metrics[Metric::Power as usize].as_ref().map(|s| s.sample),
            changes.iter().any(|change| change.metric == Metric::Power),
            self.now_ms,
        );
        SelectionUpdate {
            trainer_speed,
            metrics,
            changes,
            distance: self.distance,
            distance_coverage: std::mem::take(&mut self.pending_coverage),
            distance_source: self.distance_source.clone(),
        }
    }
    fn cover_distance(
        &mut self,
        start_ms: u64,
        end_ms: u64,
        delta_m: f64,
        method: DistanceMethod,
    ) -> bool {
        if end_ms <= start_ms || start_ms < self.covered_until_ms {
            return false;
        }
        // Positive disjoint spans cannot outnumber elapsed monotonic milliseconds.
        self.coverage_sequence += 1;
        let scaled = delta_m * 1000.0 + self.millimeter_remainder;
        let millimeters = (scaled + 0.5).floor() as u64;
        self.millimeter_remainder = scaled - millimeters as f64;
        self.covered_until_ms = end_ms;
        self.pending_coverage.push(DistanceCoverage {
            sequence: self.coverage_sequence,
            start_ms,
            end_ms,
            millimeters,
            method,
        });
        true
    }
    fn integrate_speed(&mut self, now_ms: u64) {
        if !self.active
            || (self.virtual_speed.is_none() && self.exclusive[Metric::Distance as usize])
        {
            return;
        }
        let sample_for = |metric: Metric| {
            let key = self.selected[metric as usize].as_ref()?;
            let stream = self.streams.get(&key.id)?;
            (stream.connected && stream.generation == key.generation)
                .then_some(stream.fields[metric as usize].sample)
                .flatten()
                .map(|sample| (key.clone(), sample))
        };
        let Some(selected_speed) = self.effective_speed.clone() else {
            return;
        };
        let source = selected_speed.source;
        let speed = selected_speed.sample;
        let mut start = self
            .now_ms
            .max(self.segment_start_ms)
            .max(self.covered_until_ms)
            .max(speed.received_at_ms);
        let end = now_ms.min(
            speed
                .received_at_ms
                .saturating_add(Metric::Speed.freshness_ms()),
        );
        if self.virtual_speed.is_none()
            && let Some((_, reported)) = sample_for(Metric::Distance)
        {
            start = start.max(
                reported
                    .received_at_ms
                    .saturating_add(Metric::Distance.freshness_ms()),
            );
        }
        let Some(span) = end.checked_sub(start).filter(|span| *span > 0) else {
            return;
        };
        // The same conservative 100 m/s distance guard applies to either method.
        let delta = speed.value * (span as f64 / 1_000.0);
        let meters = self.distance.meters + delta;
        if !meters.is_finite() || speed.value > MAX_DISTANCE_SPEED_MPS {
            return;
        }
        let method = if self.virtual_speed.is_some() {
            DistanceMethod::VirtualSpeed
        } else {
            DistanceMethod::SpeedTime
        };
        if !self.cover_distance(start, end, delta, method) {
            return;
        }
        self.distance.meters = meters;
        self.distance.coverage_ms += span;
        self.distance.calculated_coverage_ms += span;
        if self.virtual_speed.is_some() {
            self.distance.virtual_coverage_ms += span;
        }
        self.distance_source = Some(SelectedMetric {
            source,
            sample: MetricSample {
                quality: Quality::Estimated,
                ..speed
            },
            valid_until_ms: speed
                .received_at_ms
                .saturating_add(Metric::Speed.freshness_ms()),
        });
        // A later counter cannot include time already covered by speed integration.
        self.distance_baseline = None;
    }
    fn accumulate_distance(
        &mut self,
        next: Option<&SelectedMetric>,
        changes: &mut Vec<SourceChange>,
    ) {
        let Some(next) =
            next.filter(|s| self.active && s.sample.received_at_ms >= self.segment_start_ms)
        else {
            self.distance_baseline = None;
            return;
        };
        let previous = self.distance_baseline.replace(next.clone());
        let Some(previous) = previous.filter(|p| p.source == next.source) else {
            return;
        };
        let span = next
            .sample
            .received_at_ms
            .saturating_sub(previous.sample.received_at_ms);
        if span == 0 {
            return;
        } // A snapshot or duplicate notification cannot replay distance.
        // A late counter cannot replay a preceding calculated or reported span.
        // The next receipt establishes a fresh sparse-counter baseline.
        if previous.sample.received_at_ms < self.covered_until_ms {
            return;
        }
        let delta = next.sample.value - previous.sample.value;
        // Conservative application plausibility guard: 100 m/s, not a physiology claim.
        if span >= Metric::Distance.freshness_ms()
            || delta < 0.0
            || delta > span as f64 / 1_000.0 * MAX_DISTANCE_SPEED_MPS
        {
            changes.push(SourceChange {
                metric: Metric::Distance,
                at_ms: self.now_ms,
                previous: Some(previous.source),
                next: Some(next.source.clone()),
                reason: ChangeReason::DistanceDiscontinuity,
            });
            return;
        }
        if !self.cover_distance(
            previous.sample.received_at_ms,
            next.sample.received_at_ms,
            delta,
            DistanceMethod::Device,
        ) {
            return;
        }
        self.distance.meters += delta;
        self.distance.coverage_ms += span;
        self.distance_source = Some(next.clone());
    }
}

#[cfg(test)]
mod tests;
