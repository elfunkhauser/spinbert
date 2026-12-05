//! One canonical recording stream. Storage acknowledgements are explicit inputs.
use crate::{
    activity::{ActivitySample, ActivitySummary, MetricValue, add_weighted},
    recording::{Recording, RecordingError, RecordingEvent, RecordingEventKind, RecordingState},
    revolutions::WheelCircumference,
    sources::{
        Measurement, Metric, SelectionUpdate, SourceChange, SourceError, SourceId, SourceKey,
        SourceSelector,
    },
};
use std::collections::{BTreeMap, VecDeque};

mod workout_binding;
pub use workout_binding::WorkoutDeviceBinding;

pub const LOSS_BUDGET_MS: u64 = 10_000;
pub const MAX_FRAGMENTS: usize = 1_024;
pub const MAX_EVENTS: usize = 256;
const MAX_SOURCE_REGISTRATIONS: usize = 4096;
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEvent {
    Timer(RecordingEvent),
    Source(SourceChange),
    TrainerBaseline {
        at_ms: u64,
        device_id: String,
        snapshot: crate::ftms::procedure::Snapshot,
        ready: bool,
    },
    TrainerRequest {
        at_ms: u64,
        device_id: String,
        generation: u64,
        command: crate::ftms::procedure::Command,
    },
    WorkoutBinding {
        at_ms: u64,
        binding: WorkoutDeviceBinding,
    },
    Workout {
        at_ms: u64,
        execution_id: String,
        fact: crate::workout::ExecutionFact,
    },
    DistanceMethod {
        at_ms: u64,
        method: crate::sources::DistanceMethod,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    Lifecycle,
    Source,
    BufferFull,
    InvalidAcknowledgement,
}
impl From<SourceError> for CaptureError {
    fn from(_: SourceError) -> Self {
        Self::Source
    }
}

impl From<RecordingError> for CaptureError {
    fn from(_: RecordingError) -> Self {
        Self::Lifecycle
    }
}

#[derive(Debug, Clone, Default)]
pub struct Capture {
    sources: SourceSelector,
    recording: Recording,
    samples: VecDeque<ActivitySample>,
    summary: ActivitySummary,
    events: VecDeque<(u64, CaptureEvent)>,
    source_ids: BTreeMap<SourceKey, String>,
    selection: Option<SelectionUpdate>,
    workout_coverage: Option<Vec<crate::sources::DistanceCoverage>>,
    start_ms: u64,
    last_ms: u64,
    last_sleep_ms: Option<u64>,
    bin_start_ms: u64,
    means: [f64; 5],
    coverage: [u64; 5],
    sequence: u64,
    event_sequence: u64,
    frozen_through_sequence: u64,
    persisted_elapsed_ms: u64,
    budget_elapsed_ms: u64,
    persisted_budget_ms: u64,
    persisted_sample: u64,
    persisted_event: u64,
}
impl Capture {
    pub fn set_virtual_speed(
        &mut self,
        model: Option<(f64, f64)>,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        self.advance(now_ms)?;
        self.flush()?;
        let next = self.sources.set_virtual_speed(model, now_ms)?;
        self.select(next)
    }
    pub fn sources(&self) -> &SourceSelector {
        &self.sources
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    pub fn samples(&self) -> &VecDeque<ActivitySample> {
        &self.samples
    }

    pub fn summary(&self) -> &ActivitySummary {
        &self.summary
    }

    pub fn events(&self) -> &VecDeque<(u64, CaptureEvent)> {
        &self.events
    }

    pub fn source_ids(&self) -> &BTreeMap<SourceKey, String> {
        &self.source_ids
    }

    pub fn reset_recording(&mut self) {
        *self = Self {
            sources: std::mem::take(&mut self.sources),
            ..Self::default()
        };
    }

    pub fn connect_source(
        &mut self,
        id: SourceId,
        generation: u64,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        let next = self.sources.connect(id, generation, now_ms)?;
        self.select(next)
    }

    pub fn disconnect_source(
        &mut self,
        id: &SourceId,
        generation: u64,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        let next = self.sources.disconnect(id, generation, now_ms)?;
        self.select(next)
    }

    pub fn set_circumference(
        &mut self,
        id: &SourceId,
        circumference: Option<WheelCircumference>,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        let next = self.sources.set_circumference(id, circumference, now_ms)?;
        self.select(next)
    }

    /// A rider-selected channel is exclusive until the rider chooses Automatic.
    pub fn set_metric_source(
        &mut self,
        metric: Metric,
        source: Option<SourceId>,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        let next =
            self.sources
                .change_preferences(metric, source.into_iter().collect(), true, now_ms)?;
        self.select(next)
    }

    pub fn set_preferences(
        &mut self,
        metric: Metric,
        ids: Vec<SourceId>,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        let next = self.sources.set_preferences(metric, ids, now_ms)?;
        self.select(next)
    }

    fn event(&mut self, event: CaptureEvent) -> Result<(), CaptureError> {
        let terminal = matches!(&event, CaptureEvent::Timer(timer) if matches!(
            timer.kind, RecordingEventKind::FinishRequested | RecordingEventKind::Interrupted
        ));
        let limit = if terminal { MAX_EVENTS } else { MAX_EVENTS - 1 };
        if self.events.len() >= limit {
            return Err(CaptureError::BufferFull);
        }
        self.event_sequence += 1;
        self.events.push_back((self.event_sequence, event));
        Ok(())
    }
    /// Append one accepted workout change to the recorder's event sequence atomically.
    /// The owner advances capture first; nominal boundaries remain inside each fact.
    pub fn workout_change(
        &mut self,
        change: &crate::workout::ExecutionChange,
    ) -> Result<(), CaptureError> {
        if !self.recording.capturing() {
            return Err(CaptureError::Lifecycle);
        }
        if change.facts.len() > (MAX_EVENTS - 1).saturating_sub(self.events.len()) {
            return Err(CaptureError::BufferFull);
        }
        for fact in &change.facts {
            self.event(CaptureEvent::Workout {
                at_ms: self.last_ms,
                execution_id: change.snapshot.cursor.execution_id().into(),
                fact: fact.clone(),
            })?;
        }
        Ok(())
    }
    /// Observe the existing control state once, immediately after Start. This emits no command or sample.
    pub fn trainer_baseline(
        &mut self,
        device_id: String,
        snapshot: crate::ftms::procedure::Snapshot,
        ready: bool,
    ) -> Result<(), CaptureError> {
        let only_start_event = self.event_sequence == 1;
        if self.recording.state() != RecordingState::Recording
            || self.last_ms != self.start_ms
            || !only_start_event
        {
            return Err(CaptureError::Lifecycle);
        }
        crate::workout::check_id(&device_id).map_err(|_| CaptureError::Source)?;
        if snapshot.generation == 0
            || snapshot
                .pending
                .is_some_and(|effect| effect.generation != snapshot.generation)
        {
            return Err(CaptureError::Source);
        }
        self.event(CaptureEvent::TrainerBaseline {
            at_ms: self.last_ms,
            device_id,
            snapshot,
            ready,
        })
    }

    /// Record an accepted explicit request, including one later coalesced before I/O.
    /// Idle/finished control does not fabricate an activity or extend its duration.
    pub fn trainer_request(
        &mut self,
        device_id: String,
        generation: u64,
        command: crate::ftms::procedure::Command,
        now_ms: u64,
    ) -> Result<(), CaptureError> {
        if !self.recording.capturing() {
            return Ok(());
        }
        crate::workout::check_id(&device_id).map_err(|_| CaptureError::Source)?;
        if generation == 0 {
            return Err(CaptureError::Source);
        }
        self.advance(now_ms)?;
        self.event(CaptureEvent::TrainerRequest {
            at_ms: self.last_ms,
            device_id,
            generation,
            command,
        })
    }

    /// Enable a bounded handoff of the recorder's canonical distance spans.
    pub fn track_workout_distance(&mut self, enabled: bool) {
        self.workout_coverage = enabled.then(Vec::new);
    }
    /// Drain only new spans while preserving the latest source freshness/provenance.
    pub fn workout_progress(&mut self) -> Option<SelectionUpdate> {
        let coverage = self.workout_coverage.as_mut()?;
        let mut selection = self.selection.clone()?;
        selection.distance_coverage = std::mem::take(coverage);
        Some(selection)
    }
    fn select(&mut self, next: SelectionUpdate) -> Result<(), CaptureError> {
        if let Some(coverage) = &mut self.workout_coverage {
            if next.distance_coverage.len() > MAX_FRAGMENTS.saturating_sub(coverage.len()) {
                return Err(CaptureError::BufferFull);
            }
            coverage.extend_from_slice(&next.distance_coverage);
        }
        let changed = self.selection.as_ref().is_some_and(|old| {
            old.metrics
                .iter()
                .chain(std::iter::once(&old.trainer_speed))
                .zip(
                    next.metrics
                        .iter()
                        .chain(std::iter::once(&next.trainer_speed)),
                )
                .any(|(a, b)| {
                    a.as_ref().map(|s| (&s.source, s.sample.quality))
                        != b.as_ref().map(|s| (&s.source, s.sample.quality))
                })
        });
        if changed {
            self.flush()?;
        }
        if self.recording.capturing() {
            if let Some(method) = next.distance.method()
                && self
                    .selection
                    .as_ref()
                    .and_then(|old| old.distance.method())
                    != Some(method)
            {
                self.event(CaptureEvent::DistanceMethod {
                    at_ms: self.last_ms,
                    method,
                })?;
            }
            for change in &next.changes {
                self.event(CaptureEvent::Source(change.clone()))?;
            }
        }
        // Counter cumulative values belong to the endpoint, scalar means to the preceding span.
        // Never change a fragment already handed to the writer.
        if self.recording.state() == RecordingState::Recording
            && next.distance.available()
            && let Some(distance) = &next.distance_source
            && let Some(sample) = self.samples.back_mut().filter(|sample| {
                sample.end_ms == self.last_ms - self.start_ms
                    && sample.sequence > self.frozen_through_sequence
            })
        {
            sample.distance = Some(MetricValue {
                value: next.distance.meters,
                coverage_ms: next.distance.coverage_ms,
                source_id: Self::source_id(&mut self.source_ids, &distance.source)?,
                quality: distance.sample.quality,
            });
        }
        self.selection = Some(next);
        Ok(())
    }
    pub fn start(&mut self, id: String, now_ms: u64) -> Result<(), CaptureError> {
        let event = self.recording.start(id, now_ms)?;
        *self = Self {
            sources: std::mem::take(&mut self.sources),
            recording: std::mem::take(&mut self.recording),
            start_ms: now_ms,
            last_ms: now_ms,
            bin_start_ms: now_ms,
            ..Self::default()
        };
        self.sources.reset_distance(now_ms)?;
        let selected = self.sources.set_active(true, now_ms)?;
        self.selection = Some(selected);
        self.event(CaptureEvent::Timer(event))
    }
    pub fn receive(
        &mut self,
        id: &SourceId,
        generation: u64,
        now_ms: u64,
        measurement: &Measurement,
    ) -> Result<(), CaptureError> {
        self.receive_at(id, generation, now_ms, now_ms, measurement)
    }
    pub fn receive_at(
        &mut self,
        id: &SourceId,
        generation: u64,
        received_at_ms: u64,
        now_ms: u64,
        measurement: &Measurement,
    ) -> Result<(), CaptureError> {
        if !self.sources.accepts_receipt(received_at_ms) {
            return Ok(());
        }
        self.advance(now_ms)?;
        let next = self
            .sources
            .receive_at(id, generation, received_at_ms, now_ms, measurement)?;
        self.select(next)
    }
    pub fn advance(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        if now_ms < self.last_ms {
            return Err(CaptureError::Lifecycle);
        }
        if !self.recording.capturing() {
            self.last_ms = now_ms;
            let next = self.sources.tick(now_ms)?;
            self.selection = Some(next);
            return Ok(());
        }
        let recording = self.recording.state() == RecordingState::Recording;
        while self.last_ms < now_ms {
            let remaining = self.budget_left();
            if recording && remaining == 0 {
                return Err(CaptureError::BufferFull);
            }
            let mut end = now_ms.min(self.last_ms.saturating_add(remaining));
            let grid_end = self
                .start_ms
                .saturating_add(((self.last_ms - self.start_ms) / 1000 + 1).saturating_mul(1000));
            if recording {
                end = self
                    .selection
                    .as_ref()
                    .into_iter()
                    .flat_map(|s| {
                        s.metrics
                            .iter()
                            .chain(std::iter::once(&s.trainer_speed))
                            .flatten()
                    })
                    .filter(|s| s.valid_until_ms > self.last_ms)
                    .map(|s| s.valid_until_ms)
                    .fold(end.min(grid_end), u64::min);
            }
            let span = end - self.last_ms;
            if recording && let Some(selection) = &self.selection {
                for (index, field) in selection.metrics[..4]
                    .iter()
                    .chain(std::iter::once(&selection.trainer_speed))
                    .enumerate()
                {
                    if let Some(s) = field
                        && s.valid_until_ms > self.last_ms
                    {
                        add_weighted(
                            &mut self.means[index],
                            &mut self.coverage[index],
                            s.sample.value,
                            span,
                        )
                        .map_err(|_| CaptureError::BufferFull)?;
                    }
                }
            }
            self.recording.tick(end)?;
            self.budget_elapsed_ms += span;
            self.last_ms = end;
            if !recording {
                self.bin_start_ms = end;
            } else if end == grid_end {
                self.flush()?;
            }
            let next = self.sources.tick(end)?;
            self.select(next)?;
            if self.budget_left() == 0 {
                return Err(CaptureError::BufferFull);
            }
        }
        Ok(())
    }
    fn budget_left(&self) -> u64 {
        LOSS_BUDGET_MS.saturating_sub(self.budget_elapsed_ms - self.persisted_budget_ms)
    }

    fn source_id(
        source_ids: &mut BTreeMap<SourceKey, String>,
        source: &SourceKey,
    ) -> Result<String, CaptureError> {
        if let Some(id) = source_ids.get(source) {
            return Ok(id.clone());
        }
        if source_ids.len() >= MAX_SOURCE_REGISTRATIONS {
            return Err(CaptureError::BufferFull);
        }
        let id = format!("source-{}", source_ids.len() + 1);
        source_ids.insert(source.clone(), id.clone());
        Ok(id)
    }
    fn flush(&mut self) -> Result<(), CaptureError> {
        if self.last_ms == self.bin_start_ms {
            return Ok(());
        }
        if self.recording.state() == RecordingState::Recording {
            if self.samples.len() >= MAX_FRAGMENTS {
                return Err(CaptureError::BufferFull);
            }
            let mut fields: [Option<MetricValue>; 5] = std::array::from_fn(|_| None);
            if let Some(selection) = &self.selection {
                for (index, field) in fields.iter_mut().enumerate() {
                    if let Some(s) = if index == 4 {
                        &selection.trainer_speed
                    } else {
                        &selection.metrics[index]
                    } && self.coverage[index] > 0
                    {
                        *field = Some(MetricValue {
                            value: self.means[index],
                            coverage_ms: self.coverage[index],
                            source_id: Self::source_id(&mut self.source_ids, &s.source)?,
                            quality: s.sample.quality,
                        });
                    }
                }
            }
            self.sequence += 1;
            let distance = if let Some(selection) = &self.selection
                && selection.distance.available()
                && let Some(s) = &selection.distance_source
            {
                Some(MetricValue {
                    value: selection.distance.meters,
                    coverage_ms: selection.distance.coverage_ms,
                    source_id: Self::source_id(&mut self.source_ids, &s.source)?,
                    quality: s.sample.quality,
                })
            } else {
                None
            };
            let [power, heart_rate, cadence, speed, trainer_speed] = fields;
            let sample = ActivitySample {
                sequence: self.sequence,
                start_ms: self.bin_start_ms - self.start_ms,
                end_ms: self.last_ms - self.start_ms,
                power,
                heart_rate,
                cadence,
                speed,
                trainer_speed,
                distance,
            };
            self.summary
                .add_sample(&sample)
                .map_err(|_| CaptureError::BufferFull)?;
            self.samples.push_back(sample);
        }
        self.bin_start_ms = self.last_ms;
        self.means = [0.0; 5];
        self.coverage = [0; 5];
        Ok(())
    }
    pub fn checkpoint(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        self.advance(now_ms)?;
        self.flush()?;
        self.frozen_through_sequence = self.sequence;
        Ok(())
    }
    pub fn pause(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        self.transition(|capture| {
            capture.advance(now_ms)?;
            capture.flush()?;
            let e = capture.recording.pause(now_ms)?;
            let next = capture.sources.set_active(false, now_ms)?;
            capture.select(next)?;
            capture.event(CaptureEvent::Timer(e))
        })
    }

    // Lifecycle commands can fail after advancing clocks, fragments or source selection.
    // Stage only these infrequent commands; telemetry continues to update in place.
    fn transition(
        &mut self,
        apply: impl FnOnce(&mut Self) -> Result<(), CaptureError>,
    ) -> Result<(), CaptureError> {
        let mut pending = self.clone();
        apply(&mut pending)?;
        *self = pending;
        Ok(())
    }
    /// Seal known data and represent system sleep as paused elapsed time, without catch-up samples.
    pub fn system_sleep(&mut self, wake_ms: u64, slept_ms: u64) -> Result<(), CaptureError> {
        if wake_ms < self.last_ms {
            return Err(CaptureError::Lifecycle);
        }
        if self.last_sleep_ms == Some(wake_ms) {
            return Ok(());
        }
        let state = self.recording.state();
        if self.recording.capturing() {
            let removals = self
                .selection
                .as_ref()
                .map_or(0, |selection| selection.metrics.iter().flatten().count());
            let required = removals + 1 + usize::from(state == RecordingState::Recording);
            if required > (MAX_EVENTS - 1).saturating_sub(self.events.len()) {
                return Err(CaptureError::BufferFull);
            }
        }
        if state == RecordingState::Recording {
            self.pause(self.last_ms)?;
        }
        if self.recording.capturing() {
            self.budget_elapsed_ms = self
                .budget_elapsed_ms
                .checked_add((wake_ms - self.last_ms).saturating_sub(slept_ms))
                .ok_or(CaptureError::BufferFull)?;
            let gap = self.recording.gap(wake_ms)?;
            self.event(CaptureEvent::Timer(gap))?;
        }
        self.last_ms = wake_ms;
        self.bin_start_ms = wake_ms;
        let next = self.sources.invalidate(wake_ms)?;
        self.select(next)?;
        self.last_sleep_ms = Some(wake_ms);
        if self.recording.capturing() && self.budget_left() == 0 {
            return Err(CaptureError::BufferFull);
        }
        Ok(())
    }
    pub fn resume(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        if self.recording.state() == RecordingState::Recording {
            return Ok(());
        }
        self.transition(|capture| {
            capture.advance(now_ms)?;
            let e = capture.recording.resume(now_ms)?;
            let next = capture.sources.set_active(true, now_ms)?;
            capture.select(next)?;
            capture.event(CaptureEvent::Timer(e))
        })
    }
    pub fn finish(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        self.finish_with(now_ms, |_| {})
    }

    /// Append any final workout facts at the accepted boundary, before the Finish event.
    pub fn finish_with(
        &mut self,
        now_ms: u64,
        before_finish: impl FnOnce(&mut Self),
    ) -> Result<(), CaptureError> {
        if matches!(
            self.recording.state(),
            RecordingState::Finishing | RecordingState::Completed
        ) {
            return Ok(());
        }
        let mut pending = self.clone();
        if let Err(error) = pending.advance(now_ms) {
            if error != CaptureError::BufferFull
                || pending.events.len() < MAX_EVENTS - 1
                || pending.budget_left() == 0
            {
                return Err(error);
            }
            // No room for the source changes required to extend the ride. Seal the
            // last accepted boundary, keeping the terminal slot for Finish.
            pending = self.clone();
        }
        pending.flush()?;
        before_finish(&mut pending);
        if let Some(e) = pending.recording.finish(pending.last_ms)? {
            pending.event(CaptureEvent::Timer(e))?;
        }
        let next = pending.sources.set_active(false, pending.last_ms)?;
        pending.select(next)?;
        *self = pending;
        Ok(())
    }
    pub fn interrupt(&mut self, now_ms: u64) -> Result<(), CaptureError> {
        // Do not accept/aggregate unknown time after an input/buffer failure.
        if now_ms < self.last_ms {
            return Err(CaptureError::Lifecycle);
        }
        let event = self.recording.interrupt(self.last_ms)?;
        let next = self.sources.set_active(false, self.last_ms)?;
        if self.events.len() < MAX_EVENTS {
            self.event(CaptureEvent::Timer(event))?;
        }
        self.means = [0.0; 5];
        self.coverage = [0; 5];
        self.bin_start_ms = now_ms;
        self.last_ms = now_ms;
        self.select(next)
    }
    pub fn acknowledge(
        &mut self,
        id: &str,
        sample: u64,
        event: u64,
        elapsed: u64,
        budget_through_ms: u64,
        completed: bool,
    ) -> Result<(), CaptureError> {
        let snapshot = self.recording.snapshot();
        if (completed && snapshot.state != RecordingState::Finishing)
            || self
                .samples
                .iter()
                .any(|s| s.sequence <= sample && s.end_ms > elapsed)
            || snapshot.activity_id.as_deref() != Some(id)
            || sample < self.persisted_sample
            || sample > self.sequence
            || event < self.persisted_event
            || event > self.event_sequence
            || elapsed < self.persisted_elapsed_ms
            || elapsed > snapshot.elapsed_ms
            || budget_through_ms < self.persisted_budget_ms
            || budget_through_ms > self.budget_elapsed_ms
            || budget_through_ms - self.persisted_budget_ms > elapsed - self.persisted_elapsed_ms
        {
            return Err(CaptureError::InvalidAcknowledgement);
        }
        self.persisted_sample = sample;
        self.persisted_event = event;
        self.persisted_elapsed_ms = elapsed;
        self.persisted_budget_ms = budget_through_ms;
        self.samples.retain(|s| s.sequence > sample);
        self.events.retain(|(seq, _)| *seq > event);
        if completed && self.recording.committed(id).is_none() {
            return Err(CaptureError::InvalidAcknowledgement);
        }
        Ok(())
    }
    pub fn selection(&self) -> Option<&SelectionUpdate> {
        self.selection.as_ref()
    }
    pub fn now_ms(&self) -> u64 {
        self.last_ms
    }
    pub fn start_ms(&self) -> u64 {
        self.start_ms
    }
    pub fn budget_elapsed_ms(&self) -> u64 {
        self.budget_elapsed_ms
    }
    pub fn persisted_elapsed_ms(&self) -> u64 {
        self.persisted_elapsed_ms
    }
}
