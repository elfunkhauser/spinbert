//! Recording-owner adapter; callbacks may retire native links but never grant control.
use super::{Actor, ErrorKind};
use crate::storage::control_history::{ProcedureOrigin, ReceiptKind};
use crate::{
    control_dispatch::{DispatchFence, Permit, Revision},
    control_io::{ControlEvent, ControlWriter, WriteObservation},
};
use futures::FutureExt;
pub(super) mod history;
use std::sync::atomic::Ordering;
use tokio::sync::oneshot;
use training_core::ftms::{
    FtmsError,
    control::MachineStatus,
    procedure::{Command, ControlError, ControlSession, Effect, Fault, Outcome, Snapshot, State},
};
use training_core::recording::RecordingState;
use training_core::workout::{ExecutionMode, ExecutionState};

const STARTING_POWER_SETTLE_MS: u64 = 1_000;

#[derive(Clone, Copy, Default)]
pub(crate) enum ConnectControl {
    #[default]
    AfterLoss,
    Automatic(Option<i16>),
}

#[derive(Clone, Copy)]
struct StartingPower {
    watts: i16,
    revision: Revision,
    idle_only: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ControlStatus {
    pub stop_unconfirmed: bool,
    pub edit_revision: Option<Revision>,
    pub snapshot: Snapshot,
    pub outcome: Option<Outcome>,
    pub ready: bool,
    pub transport_ready: bool,
    pub can_acquire: bool,
    pub confirmation_required: bool,
    /// Last observed/retired native write, keyed by effect; separate from FTMS outcome.
    pub write_observation: Option<(Effect, WriteObservation)>,
}
#[derive(Clone, Copy)]
pub(super) struct Intent {
    pub command: Command,
    pub generation: u64,
    pub revision: Revision,
}
pub(super) struct Request {
    pub expected_target: Option<training_core::ftms::targets::Target>,
    pub intent: Intent,
    pub at_ms: u64,
    pub reply: Option<oneshot::Sender<Result<ControlStatus, ControlError>>>,
}
struct ControlWrite {
    effect: Effect,
    task: tokio::task::JoinHandle<WriteObservation>,
}
impl ControlWrite {
    fn observation(self) -> WriteObservation {
        if self.task.is_finished() {
            self.task
                .now_or_never()
                .and_then(Result::ok)
                .unwrap_or(WriteObservation::Unknown)
        } else {
            self.task.abort();
            WriteObservation::Unknown
        }
    }
}

#[derive(Default)]
pub(super) struct TrainerControl {
    pub(super) session: ControlSession,
    writer: Option<ControlWriter>,
    connected_at_ms: u64,
    device_id: Option<String>,
    intent: Option<(Revision, Permit)>,
    flight: Option<ControlWrite>,
    outcome: Option<Outcome>,
    write_observation: Option<(Effect, WriteObservation)>,
    pub(super) history: history::History,
    queued_origin: Option<ProcedureOrigin>,
    stop_pending: bool,
    unconfirmed_stop_generation: Option<u64>,
    starting_power: Option<StartingPower>,
    acquire_confirmed_at_ms: u64,
    confirmation_required: bool,
}
impl TrainerControl {
    pub(super) fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }
    pub(super) fn capture_baseline(
        &self,
        capture: &mut training_core::capture::Capture,
    ) -> Result<(), training_core::capture::CaptureError> {
        let Some(device_id) = self.device_id() else {
            return Ok(());
        };
        let status = self.status();
        capture.trainer_baseline(device_id.into(), status.snapshot, status.ready)
    }
    pub(super) fn snapshot(&self) -> Snapshot {
        self.session.snapshot()
    }

    pub(super) fn status(&self) -> ControlStatus {
        let snapshot = self.snapshot();
        let transport_ready = self.transport_ready();
        ControlStatus {
            stop_unconfirmed: self.unconfirmed_stop_generation == Some(snapshot.generation),
            edit_revision: None,
            snapshot,
            outcome: self.outcome,
            write_observation: self.write_observation,
            ready: transport_ready
                && !self.session.initial_control_required()
                && !self.session.releasing_control(),
            transport_ready,
            confirmation_required: self.confirmation_required,
            can_acquire: transport_ready && self.session.can_acquire(),
        }
    }

    pub(super) fn transport_ready(&self) -> bool {
        self.writer.as_ref().is_some_and(ControlWriter::is_live)
            && matches!(self.snapshot().state, State::Unowned | State::Owned)
    }

    pub(super) fn unconfirmed_stop_generation(&self) -> Option<u64> {
        self.unconfirmed_stop_generation
    }

    pub(super) fn mark_stop_unconfirmed(&mut self, generation: u64) {
        self.unconfirmed_stop_generation = Some(generation);
    }

    pub(super) fn stop_pending(&self) -> bool {
        self.stop_pending
    }

    fn observe_stop(&mut self) {
        let snapshot = self.snapshot();
        if self.stop_pending
            && !snapshot.queued.is_some_and(Command::stops)
            && !snapshot
                .pending
                .is_some_and(|effect| effect.command.stops())
        {
            self.stop_pending = false;
            if matches!(self.outcome, Some(Outcome::Acknowledged(command)) if command.stops()) {
                self.unconfirmed_stop_generation = None;
            } else {
                self.mark_stop_unconfirmed(snapshot.generation);
            }
        }
    }

    fn stop_dispatch(&mut self) {
        self.retire();
        self.starting_power = None;
        self.intent = None;
        self.queued_origin = None;
        if let Some(flight) = self.flight.take() {
            let effect = flight.effect;
            let observation = flight.observation();
            self.history.write(effect, observation);
            self.write_observation = Some((effect, observation));
        }
    }

    pub(super) fn interrupt(&mut self) {
        self.outcome = Some(self.session.interrupt());
        self.stop_dispatch();
        self.observe_stop();
    }

    fn outcome(&mut self, outcome: Outcome, now_ms: u64) {
        self.history.conclude(outcome, now_ms);
        if outcome == Outcome::Acknowledged(Command::Acquire) {
            self.acquire_confirmed_at_ms = now_ms;
        }
        if outcome == Outcome::Acknowledged(Command::Reset) {
            self.unconfirmed_stop_generation = None;
        }
        if self.session.initial_control_required()
            && let Outcome::Rejected { command, .. }
            | Outcome::NotSubmitted(command)
            | Outcome::AttRejected(command) = outcome
        {
            if command == Command::Acquire {
                if let Some(power) = &mut self.starting_power {
                    power.idle_only = true;
                }
            } else {
                self.starting_power = None;
            }
        }
        if !matches!(outcome, Outcome::Ignored | Outcome::Pending) {
            self.outcome = Some(outcome);
        }
    }

    pub(super) fn request(
        &mut self,
        request: &Intent,
        fence: &DispatchFence,
        now_ms: u64,
        origin: ProcedureOrigin,
    ) -> Result<ControlStatus, ControlError> {
        self.ensure_generation(request.generation)?;
        if fence.revision() != Some(request.revision) || !self.transport_ready() {
            return Err(ControlError::Unavailable);
        }
        if request.command == Command::Reset {
            let permit = fence
                .release_permit(request.revision)
                .ok_or(ControlError::Unavailable)?;
            if self.session.request_release(now_ms)? {
                self.starting_power = None;
                self.outcome = None;
                self.queued_origin = None;
                self.history.stage(now_ms);
                self.intent = Some((request.revision, permit));
            }
            return Ok(self.status());
        }
        if !request.command.stops() && fence.cleanup_pending() {
            return Err(ControlError::Busy);
        }
        let snapshot = self.snapshot();
        if matches!(
            request.command,
            Command::Resistance(_) | Command::Inclination(_) | Command::Simulation(_)
        ) && (self.unconfirmed_stop_generation == Some(request.generation)
            || snapshot.erg_stop_required)
        {
            return Err(ControlError::StopRequired);
        }
        if self.history.blocked(now_ms) {
            if !request.command.stops() {
                return Err(ControlError::Busy);
            }
            if self.quiescent() {
                fence.finish_cleanup(request.revision);
                return Ok(self.status());
            }
        }
        let duplicate_cleanup =
            request.command.stops() && self.snapshot().queued == Some(request.command);
        self.session.request(request.command, now_ms)?;
        if request.command.stops()
            && (self.snapshot().queued.is_some_and(Command::stops)
                || self
                    .snapshot()
                    .pending
                    .is_some_and(|effect| effect.command.stops()))
        {
            self.stop_pending = true;
        }
        if !duplicate_cleanup && self.snapshot().queued == Some(request.command) {
            self.queued_origin = Some(origin);
            self.history.stage(now_ms);
        }
        if request.command.stops()
            && self.snapshot().state == State::Unowned
            && self.snapshot().pending.is_none()
            && self.snapshot().queued.is_none()
        {
            fence.finish_cleanup(request.revision);
            self.intent = None;
            self.outcome = None;
            return Ok(self.status());
        }
        let revision = if request.command.stops() {
            fence.begin_cleanup()
        } else {
            Some(request.revision)
        };
        let permit = revision.and_then(|revision| {
            let permit = if request.command.stops() {
                fence.stop_permit(revision)
            } else {
                fence.arm(revision)
            };
            permit.map(|permit| (revision, permit))
        });
        let Some(permit) = permit else {
            self.interrupt();
            return Err(ControlError::Unavailable);
        };
        if request.command == Command::Acquire {
            self.confirmation_required = false;
        }
        self.intent = Some(permit);
        self.outcome = None;
        self.observe(now_ms, |_| true);
        Ok(self.status())
    }

    /// Record cleanup admission failures even when the lifecycle action can proceed.
    pub(super) fn lifecycle_stop(
        &mut self,
        intent: &Intent,
        fence: &DispatchFence,
        now_ms: u64,
    ) -> Result<(), ControlError> {
        let result = (|| {
            self.ensure_generation(intent.generation)?;
            if fence.revision() != Some(intent.revision) {
                return Err(ControlError::Unavailable);
            }
            if self.quiescent() {
                fence.finish_cleanup(intent.revision);
                self.intent = None;
                return Ok(());
            }
            self.request(
                intent,
                fence,
                now_ms,
                ProcedureOrigin::Cleanup { execution_id: None },
            )?;
            Ok(())
        })();
        if result.is_err() || (!self.stop_pending && self.snapshot().stop_required) {
            self.mark_stop_unconfirmed(intent.generation);
        }
        result
    }

    pub(super) fn quiescent(&self) -> bool {
        let snapshot = self.snapshot();
        snapshot.pending.is_none() && snapshot.queued.is_none() && !snapshot.stop_required
    }

    pub(super) fn cancel_workout_target(&mut self) {
        if matches!(self.queued_origin, Some(ProcedureOrigin::Workout { .. })) {
            self.session.cancel_queued_target();
            self.queued_origin = None;
        }
    }

    pub(super) fn complete_write(&mut self, now_ms: u64, fence: &DispatchFence) {
        if self
            .flight
            .as_ref()
            .is_some_and(|flight| flight.task.is_finished())
        {
            let flight = self.flight.take().unwrap();
            let effect = flight.effect;
            let observation = flight.observation();
            self.write_observation = Some((effect, observation));
            self.history.write(effect, observation);
            let outcome = self
                .session
                .write_result(effect, observation.result(), now_ms);
            self.outcome(outcome, now_ms);
            self.observe_stop();
        }
        if matches!(
            self.snapshot().state,
            State::Uncertain(_) | State::Disconnected
        ) {
            self.stop_dispatch();
            return;
        }
        if let Some((revision, _)) = self.intent
            && !self.session.releasing_control()
            && (matches!(self.outcome, Some(Outcome::Acknowledged(command)) if command.stops())
                || (self.snapshot().state == State::Unowned
                    && self.snapshot().pending.is_none()
                    && self.snapshot().queued.is_none()))
            && !self.snapshot().queued.is_some_and(Command::stops)
            && !self
                .snapshot()
                .pending
                .is_some_and(|effect| effect.command.stops())
        {
            // Unowned permits a fresh Acquire, without claiming the old Stop succeeded.
            // The core retains stop_required until an actual Stop acknowledgement.
            fence.finish_cleanup(revision);
        }
    }

    pub(super) fn poll(&mut self, now_ms: u64, fence: &DispatchFence) {
        self.complete_write(now_ms, fence);
        if self.flight.is_some()
            || matches!(
                self.snapshot().state,
                State::Uncertain(_) | State::Disconnected
            )
        {
            return;
        }
        let Some((revision, permit)) = self.intent else {
            return;
        };
        if fence.revision() != Some(revision) {
            return;
        }
        let Some(writer) = self.writer.clone().filter(ControlWriter::is_live) else {
            self.interrupt();
            return;
        };
        let releasing = self.session.releasing_control();
        if !releasing
            && self.history.blocked(now_ms)
            && !self.snapshot().queued.is_some_and(Command::stops)
        {
            return;
        }
        match self.session.next_effect(now_ms) {
            Ok(Some(effect)) => {
                let origin = self.queued_origin.take().unwrap_or(if releasing {
                    ProcedureOrigin::Cleanup { execution_id: None }
                } else {
                    ProcedureOrigin::Manual
                });
                if !self.history.issued(
                    effect,
                    self.device_id.as_deref().unwrap_or(""),
                    origin,
                    now_ms,
                ) && !releasing
                {
                    self.interrupt();
                    return;
                }
                self.flight = Some(ControlWrite {
                    effect,
                    task: tokio::spawn(async move {
                        writer.write_observed(effect, now_ms, permit).await
                    }),
                });
            }
            Ok(None) => {}
            Err(_) => self.observe(now_ms, |_| true),
        }
    }

    pub(super) fn ensure_generation(&self, generation: u64) -> Result<(), ControlError> {
        if generation != self.snapshot().generation {
            return Err(ControlError::StaleGeneration);
        }
        Ok(())
    }
    fn current(&self, generation: u64) -> bool {
        let snapshot = self.snapshot();
        snapshot.generation == generation && matches!(snapshot.state, State::Unowned | State::Owned)
    }

    pub(super) fn retire(&self) {
        if let Some(writer) = &self.writer {
            writer.retire();
        }
    }

    pub(super) fn observe(&mut self, now_ms: u64, accepts: impl Fn(u64) -> bool) {
        if !accepts(self.connected_at_ms)
            && matches!(self.snapshot().state, State::Unowned | State::Owned)
        {
            self.interrupt();
        }
        if let Err(ControlError::Fault(fault)) = self.session.tick(now_ms) {
            self.outcome(Outcome::Invalidated(fault), now_ms);
        }
        match self.snapshot().state {
            State::Uncertain(fault) => {
                self.outcome(Outcome::Invalidated(fault), now_ms);
                self.stop_dispatch();
            }
            State::Disconnected => self.stop_dispatch(),
            _ => {}
        }
        self.observe_stop();
    }

    pub(super) fn ingest(
        &mut self,
        event: ControlEvent,
        now_ms: u64,
        accepts: impl Fn(u64) -> bool,
    ) {
        match event {
            ControlEvent::Ready {
                device_id,
                generation,
                requested_at_ms,
                capabilities,
                writer,
            } => {
                if training_core::workout::check_id(&device_id).is_err()
                    || !writer.is_live()
                    || generation != writer.generation()
                    || !accepts(requested_at_ms)
                    || requested_at_ms > now_ms
                    || generation <= self.snapshot().generation
                {
                    writer.retire();
                    return;
                }
                self.history
                    .conclude(Outcome::Invalidated(Fault::ControlLost), now_ms);
                if self.stop_pending {
                    self.mark_stop_unconfirmed(self.snapshot().generation);
                    self.stop_pending = false;
                }
                self.stop_dispatch();
                self.outcome = None;
                self.write_observation = None;
                if self
                    .session
                    .connected(generation, capabilities, now_ms)
                    .is_ok()
                {
                    self.device_id = Some(device_id);
                    self.connected_at_ms = requested_at_ms;
                    self.writer = Some(writer);
                } else {
                    writer.retire();
                }
            }
            ControlEvent::Indication {
                generation,
                received_at_ms,
                bytes,
            } => {
                if !self.current(generation) || !accepts(received_at_ms) {
                    return;
                }
                if received_at_ms > now_ms {
                    self.interrupt();
                } else {
                    self.history.receipt(
                        self.snapshot().pending,
                        ReceiptKind::Indication,
                        received_at_ms,
                        now_ms,
                        &bytes,
                    );
                    if self
                        .session
                        .pending_since_ms()
                        .is_none_or(|issued| received_at_ms >= issued)
                    {
                        let outcome = self.session.receive_response(generation, &bytes, now_ms);
                        self.outcome(outcome, now_ms);
                    }
                }
            }
            ControlEvent::Status {
                generation,
                received_at_ms,
                bytes,
            } => {
                if !self.current(generation) || !accepts(received_at_ms) {
                    return;
                }
                if received_at_ms > now_ms {
                    self.interrupt();
                } else {
                    self.history.receipt(
                        self.snapshot().pending,
                        ReceiptKind::Status,
                        received_at_ms,
                        now_ms,
                        &bytes,
                    );
                    match MachineStatus::decode(&bytes) {
                        Ok(status) => {
                            let outcome = self.session.receive_status(generation, status);
                            self.outcome(outcome, now_ms);
                        }
                        Err(FtmsError::UnsupportedStatus(_)) => {}
                        Err(_) => {
                            self.interrupt();
                        }
                    }
                }
            }
            ControlEvent::Disconnected { generation } => {
                if self.session.disconnected(generation) {
                    self.history
                        .conclude(Outcome::Invalidated(Fault::ControlLost), now_ms);
                    self.stop_dispatch();
                    self.writer = None;
                    self.device_id = None;
                    self.outcome = None;
                }
            }
        }
        self.observe(now_ms, accepts);
    }
}

impl Actor {
    pub(super) fn handle_control_request(&mut self, request: Request, now: u64, replacing: bool) {
        let cancelled_ride_resume = self.workout.cancel_preparation();
        let cleanup = request.intent.command.stops() || request.intent.command == Command::Reset;
        let result = if !self.wake.accepts(request.at_ms)
            || request.at_ms > now
            || (self.restoring.is_some() && !cleanup)
            || (request
                .reply
                .as_ref()
                .is_some_and(oneshot::Sender::is_closed)
                && !cleanup)
        {
            Err(ControlError::Unavailable)
        } else if self.input.exiting.load(Ordering::SeqCst) && !cleanup {
            Err(ControlError::Busy)
        } else if let Some(result) =
            self.workout
                .manual(&request, &mut self.capture, &self.input, now)
        {
            result
        } else if let Ok(mut control) = self.input.control.lock() {
            control.observe(now, |at| self.wake.accepts(at) && !replacing);
            if request.intent.command == Command::Start
                && (request.expected_target.is_none()
                    || request.expected_target != control.snapshot().acknowledged_target
                    || control.snapshot().pending.is_some()
                    || control.snapshot().queued.is_some())
            {
                Err(ControlError::InvalidTarget)
            } else if !cleanup && self.capture.recording().state() == RecordingState::Finishing {
                Err(ControlError::Busy)
            } else {
                control.request(
                    &request.intent,
                    &self.input.fence,
                    now,
                    ProcedureOrigin::Manual,
                )
            }
        } else {
            Err(ControlError::Unavailable)
        };
        let result = result.and_then(|accepted| {
            let mut control = self.input.control.lock().map_err(|_| ControlError::Unavailable)?;
            let device_id = control.device_id().ok_or(ControlError::Unavailable)?;
            if self.capture.trainer_request(device_id.into(), request.intent.generation, request.intent.command, now).is_err() {
                let _ = self.capture.interrupt(now);
                if cleanup {
                    self.error = Some((ErrorKind::TrainerControl, "Recording could not retain the cleanup request. Trainer cleanup remains queued; finish saving the interrupted ride.".into()));
                } else {
                    self.input.fence.revoke();
                    control.interrupt();
                    self.error = Some((ErrorKind::TrainerControl, "Recording could not retain the trainer request. Control was interrupted before further dispatch.".into()));
                    return Err(ControlError::Busy);
                }
            }
            Ok(ControlStatus {
                edit_revision: (control.unconfirmed_stop_generation() != Some(accepted.snapshot.generation))
                    .then(|| self.input.fence.edit_revision()).flatten(),
                ..accepted
            })
        });
        if cancelled_ride_resume && self.workout.ride_paused_snapshot().is_some() {
            self.update_workout_for_recording(
                now,
                training_core::workout::WorkoutIntent::Pause(
                    training_core::workout::PauseReason::ControlLoss,
                ),
            );
        }
        if let Some(reply) = request.reply {
            let _ = reply.send(result);
        }
    }

    pub(super) fn handle_control_event(
        &mut self,
        event: ControlEvent,
        connect: Option<ConnectControl>,
        now: u64,
        replacing: bool,
    ) {
        if (self.input.exiting.load(Ordering::SeqCst) || self.restoring.is_some())
            && let ControlEvent::Ready { writer, .. } = &event
        {
            if self.restoring.is_some() {
                self.input.fence.revoke();
            }
            writer.retire();
        } else if let Ok(mut control) = self.input.control.lock() {
            let previous_generation = control.snapshot().generation;
            control.ingest(event, now, |at| self.wake.accepts(at) && !replacing);
            if control.snapshot().generation <= previous_generation {
                return;
            }
            control.confirmation_required = matches!(connect, Some(ConnectControl::AfterLoss));
            if control.snapshot().state == State::Unowned
                && control.quiescent()
                && let Some(revision) = self.input.fence.revision()
            {
                // A fresh unowned link has no old procedure to finish. This does not arm it.
                self.input.fence.finish_cleanup(revision);
                if let Some(connect) = connect {
                    control.session.require_initial_control();
                    if let ConnectControl::Automatic(starting_power_watts) = connect {
                        control.starting_power = starting_power_watts.map(|watts| StartingPower {
                            watts,
                            revision,
                            idle_only: false,
                        });
                    }
                }
            }
        }
    }

    fn can_set_starting_power(&self) -> bool {
        self.starting.is_none()
            && self.capture.recording().state() != RecordingState::Finishing
            && !self.workout.preparing()
            && !self.workout.snapshot().is_some_and(|workout| {
                workout.mode == ExecutionMode::Erg
                    && matches!(
                        workout.state,
                        ExecutionState::Running | ExecutionState::Paused(_)
                    )
            })
    }

    pub(super) fn apply_starting_power(&mut self, now: u64, replacing: bool) {
        let intent = (|| {
            let mut control = self.input.control.lock().ok()?;
            let StartingPower {
                watts,
                revision,
                idle_only,
            } = control.starting_power?;
            if !self.can_set_starting_power()
                || self.input.fence.edit_revision() != Some(revision)
                || (idle_only
                    && matches!(
                        self.capture.recording().state(),
                        RecordingState::Recording | RecordingState::Paused
                    ))
            {
                control.starting_power = None;
                return None;
            }
            let status = control.status();
            let snapshot = status.snapshot;
            if control.session.initial_control_required() {
                return None;
            }
            if status.outcome? != Outcome::Acknowledged(Command::Acquire)
                || !status.ready
                || snapshot.state != State::Owned
                || snapshot.pending.is_some()
                || snapshot.queued.is_some()
                || snapshot.requested_target.is_some()
                || snapshot.acknowledged_target.is_some()
                || status.stop_unconfirmed
            {
                control.starting_power = None;
                return None;
            }
            // Startup status notifications can arrive after the Acquire acknowledgement.
            if now.saturating_sub(control.acquire_confirmed_at_ms) < STARTING_POWER_SETTLE_MS {
                return None;
            }
            control.starting_power = None;
            let capabilities = snapshot.capabilities?;
            let range = capabilities.power_range?;
            if !capabilities.features.targets_power() || range.minimum_watts > range.maximum_watts {
                return None;
            }
            let watts =
                u32::try_from(watts.clamp(range.minimum_watts, range.maximum_watts)).ok()?;
            let power = range.preview_milliwatts(watts * 1000).ok()?;
            Some(Intent {
                command: Command::Power(power.command_watts),
                generation: snapshot.generation,
                revision,
            })
        })();
        if let Some(intent) = intent {
            self.handle_control_request(
                Request {
                    expected_target: None,
                    intent,
                    at_ms: now,
                    reply: None,
                },
                now,
                replacing,
            );
        }
    }
}

impl Drop for TrainerControl {
    fn drop(&mut self) {
        self.stop_dispatch();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod native_status_tests;

#[cfg(test)]
pub(super) mod dispatch_tests;

#[cfg(test)]
mod lifecycle_tests;

#[cfg(test)]
mod simulator_tests;

#[cfg(test)]
mod observation_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod receipt_tests;

#[cfg(test)]
mod request_tests;
