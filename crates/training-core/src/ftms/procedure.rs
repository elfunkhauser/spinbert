//! Pure FTMS procedure policy. The native host owns subscriptions and actual I/O.
use super::control::{
    ControlResponse, Features, InclinationRange, MachineStatus, PowerRange, ProcedureResult,
};

use super::targets::{ResistanceLimits, SimulationLimits, SimulationParameters, Target};

/// Host deadline from effect issuance through write and indication, not a SIG timeout.
pub const PROCEDURE_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Acquire,
    Reset,
    Power(i16),
    Resistance(u8),
    Inclination(i16),
    Simulation(SimulationParameters),
    Start,
    Stop,
    Pause,
}

impl Command {
    pub fn bytes(self) -> Vec<u8> {
        match self {
            Self::Acquire => vec![0],
            Self::Reset => vec![1],
            Self::Resistance(tenths) => vec![4, tenths],
            Self::Power(watts) => {
                let [lo, hi] = watts.to_le_bytes();
                vec![5, lo, hi]
            }
            Self::Inclination(tenths) => {
                let [lo, hi] = tenths.to_le_bytes();
                vec![3, lo, hi]
            }
            Self::Simulation(parameters) => parameters.bytes(),
            Self::Start => vec![7],
            Self::Stop => vec![8, 1],
            Self::Pause => vec![8, 2],
        }
    }

    pub fn target(self) -> Option<Target> {
        match self {
            Self::Power(watts) => Some(Target::Power(watts)),
            Self::Resistance(tenths) => Some(Target::Resistance(tenths)),
            Self::Inclination(tenths) => Some(Target::Inclination(tenths)),
            Self::Simulation(parameters) => Some(Target::Simulation(parameters)),
            Self::Acquire | Self::Reset | Self::Start | Self::Stop | Self::Pause => None,
        }
    }

    pub fn stops(self) -> bool {
        matches!(self, Self::Stop | Self::Pause)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub features: Features,
    pub power_range: Option<PowerRange>,
    pub inclination_range: Option<InclinationRange>,
    pub simulation_limits: Option<SimulationLimits>,
    pub resistance_limits: Option<ResistanceLimits>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effect {
    pub generation: u64,
    pub operation: u64,
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteResult {
    Written,
    /// Proven not submitted to the OS, e.g. revoked at the native dispatch boundary.
    NotSubmitted,
    /// A definite ATT error response. No FTMS procedure started.
    AttRejected,
    /// The native adapter cannot prove whether the trainer received the write.
    Ambiguous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Timeout,
    AmbiguousWrite,
    InvalidResponse,
    ControlLost,
    Interrupted,
    ClockInvalid,
    CounterExhausted,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Disconnected,
    Unowned,
    Owned,
    Uncertain(Fault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlError {
    StopRequired,
    Unavailable,
    StaleGeneration,
    StaleTarget,
    OwnershipRequired,
    AlreadyOwned,
    Busy,
    Unsupported,
    InvalidTarget,
    Fault(Fault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ignored,
    Pending,
    Acknowledged(Command),
    Rejected {
        command: Command,
        result: ProcedureResult,
    },
    NotSubmitted(Command),
    AttRejected(Command),
    Invalidated(Fault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub generation: u64,
    pub state: State,
    pub queued: Option<Command>,
    pub pending: Option<Effect>,
    pub requested_target: Option<Target>,
    pub acknowledged_target: Option<Target>,
    /// A non-cleanup effect may have reached the trainer without a confirmed Stop.
    pub stop_required: bool,
    pub erg_stop_required: bool,
    pub capabilities: Option<Capabilities>,
}

#[derive(Debug)]
struct Pending {
    effect: Effect,
    deadline_ms: u64,
    progress: Progress,
    previous_stop_required: bool,
}

#[derive(Debug, Clone, Copy)]
enum Progress {
    Writing(Option<ControlResponse>),
    AwaitingResponse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InitialControl {
    Acquire,
    Reset,
    Reacquire,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Release {
    #[default]
    Inactive,
    Requested,
    Confirmed,
}

#[derive(Debug, Default)]
pub struct ControlSession {
    generation: u64,
    next_operation: u64,
    now_ms: u64,
    state: State,
    capabilities: Option<Capabilities>,
    queued: Option<Command>,
    pending: Option<Pending>,
    initial_control: Option<InitialControl>,
    release: Release,
    requested_target: Option<Target>,
    acknowledged_target: Option<Target>,
    stop_required: bool,
    // Ownership loss clears displayable settings, but cannot remove a trainer load.
    erg_load_active: bool,
}

impl ControlSession {
    /// Call only after native Write With Response, indication and status subscription setup.
    /// A telemetry connection alone is not a verified control connection. After an
    /// uncertain result, the host must retire the old transport, not just increment an ID.
    pub fn connected(
        &mut self,
        generation: u64,
        capabilities: Capabilities,
        now_ms: u64,
    ) -> Result<(), ControlError> {
        if generation <= self.generation {
            return Err(ControlError::StaleGeneration);
        }
        if now_ms < self.now_ms {
            self.invalidate(Fault::ClockInvalid);
            return Err(ControlError::Fault(Fault::ClockInvalid));
        }
        self.clear();
        self.initial_control = None;
        self.release = Release::Inactive;
        self.stop_required = false;
        self.erg_load_active = false;
        self.generation = generation;
        self.now_ms = now_ms;
        self.state = State::Unowned;
        self.capabilities = Some(capabilities);
        Ok(())
    }

    pub fn require_initial_control(&mut self) {
        self.initial_control = Some(InitialControl::Acquire);
    }

    pub fn initial_control_required(&self) -> bool {
        self.initial_control.is_some()
    }

    pub fn can_acquire(&self) -> bool {
        self.state == State::Unowned
            && !self.releasing_control()
            && matches!(self.initial_control, None | Some(InitialControl::Acquire))
    }

    pub fn releasing_control(&self) -> bool {
        self.release != Release::Inactive
    }

    /// Drop unsent work. A procedure already on the wire must settle before Reset.
    pub fn request_release(&mut self, now_ms: u64) -> Result<bool, ControlError> {
        self.advance(now_ms).map_err(ControlError::Fault)?;
        let command = match self.state {
            State::Owned => Command::Reset,
            State::Unowned => Command::Acquire,
            _ => return Err(ControlError::Unavailable),
        };
        if self.release == Release::Confirmed
            || (self.release == Release::Requested
                && (self.pending.is_some() || self.queued.is_some()))
        {
            return Ok(false);
        }
        self.initial_control = None;
        self.release = Release::Requested;
        self.requested_target = None;
        self.queued =
            (self.pending.as_ref().map(|p| p.effect.command) != Some(command)).then_some(command);
        Ok(true)
    }

    pub fn request(&mut self, command: Command, now_ms: u64) -> Result<(), ControlError> {
        self.advance(now_ms).map_err(ControlError::Fault)?;
        if self.releasing_control() {
            return Err(ControlError::Busy);
        }
        if command.stops() && self.state != State::Owned {
            if self.pending.is_some() {
                self.invalidate(Fault::Interrupted);
            } else {
                self.queued = None;
            }
            return Ok(());
        }
        if self.initial_control_required()
            && !command.stops()
            && !(command == Command::Acquire && self.can_acquire())
        {
            return Err(ControlError::Unavailable);
        }
        match self.state {
            State::Disconnected | State::Uncertain(_) => return Err(ControlError::Unavailable),
            State::Unowned if command != Command::Acquire => {
                return Err(ControlError::OwnershipRequired);
            }
            State::Owned if command == Command::Acquire => return Err(ControlError::AlreadyOwned),
            _ => {}
        }
        if command == Command::Acquire && (self.pending.is_some() || self.queued.is_some()) {
            return Err(ControlError::Busy);
        }
        let stopping = self.queued.is_some_and(Command::stops)
            || self
                .pending
                .as_ref()
                .is_some_and(|p| p.effect.command.stops());
        if stopping && !command.stops() {
            return Err(ControlError::Busy);
        }
        if let Some(target) = command.target() {
            if self.queued.is_some_and(|queued| queued.target().is_none()) {
                return Err(ControlError::Busy);
            }
            let capabilities = self.capabilities.ok_or(ControlError::Unavailable)?;
            let valid = match target {
                Target::Resistance(tenths) if capabilities.features.targets_resistance() => {
                    capabilities
                        .resistance_limits
                        .map(|limits| limits.contains(tenths))
                }
                Target::Power(watts) if capabilities.features.targets_power() => {
                    capabilities.power_range.map(|range| range.contains(watts))
                }
                Target::Inclination(tenths) if capabilities.features.targets_inclination() => {
                    capabilities
                        .inclination_range
                        .map(|range| range.contains(tenths))
                }
                Target::Simulation(parameters) if capabilities.features.simulates_indoor_bike() => {
                    capabilities
                        .simulation_limits
                        .map(|limits| limits.contains(parameters))
                }
                _ => None,
            }
            .ok_or(ControlError::Unsupported)?;
            if !valid {
                return Err(ControlError::InvalidTarget);
            }
            self.requested_target = Some(target);
        } else if command.stops() {
            self.requested_target = None;
            let pending_command = self.pending.as_ref().map(|p| p.effect.command);
            if self.queued == Some(Command::Stop) || pending_command == Some(Command::Stop) {
                return Ok(());
            }
            if pending_command == Some(command) {
                return Ok(());
            }
        } else if self.queued.is_some() {
            return Err(ControlError::Busy);
        }
        self.queued = Some(command);
        Ok(())
    }

    /// Discard an unsent target while retaining the in-flight and confirmed settings.
    pub fn cancel_queued_target(&mut self) {
        if self.queued.and_then(Command::target).is_some() {
            self.queued = None;
            self.requested_target = self
                .pending
                .as_ref()
                .and_then(|pending| pending.effect.command.target())
                .or(self.acknowledged_target);
        }
    }

    /// At most one outstanding effect. The native worker must atomically check its
    /// revocation fence when submitting; taking this effect is not that OS boundary.
    pub fn next_effect(&mut self, now_ms: u64) -> Result<Option<Effect>, ControlError> {
        self.advance(now_ms).map_err(ControlError::Fault)?;
        if self.pending.is_some() || self.queued.is_none() {
            return Ok(None);
        }
        let Some(operation) = self.next_operation.checked_add(1) else {
            self.invalidate(Fault::CounterExhausted);
            return Err(ControlError::Fault(Fault::CounterExhausted));
        };
        let Some(deadline_ms) = now_ms.checked_add(PROCEDURE_TIMEOUT_MS) else {
            self.invalidate(Fault::ClockInvalid);
            return Err(ControlError::Fault(Fault::ClockInvalid));
        };
        let effect = Effect {
            generation: self.generation,
            operation,
            command: self.queued.take().unwrap(),
        };
        self.next_operation = operation;
        let previous_stop_required = self.stop_required;
        if !effect.command.stops() {
            self.stop_required = true;
        }
        self.pending = Some(Pending {
            effect,
            deadline_ms,
            progress: Progress::Writing(None),
            previous_stop_required,
        });
        Ok(Some(effect))
    }

    pub fn write_result(&mut self, effect: Effect, result: WriteResult, now_ms: u64) -> Outcome {
        let Some(Pending {
            effect: current,
            progress: Progress::Writing(early),
            ..
        }) = self.pending.as_ref()
        else {
            return Outcome::Ignored;
        };
        if *current != effect {
            return Outcome::Ignored;
        }
        let early = *early;
        let previous_stop_required = self.pending.as_ref().unwrap().previous_stop_required;
        if let Err(fault) = self.advance(now_ms) {
            return Outcome::Invalidated(fault);
        }
        match (result, early) {
            (WriteResult::Written, Some(response)) => self.complete(response),
            (WriteResult::Written, None) => {
                self.pending.as_mut().unwrap().progress = Progress::AwaitingResponse;
                Outcome::Pending
            }
            (WriteResult::NotSubmitted, None) => {
                self.stop_required = previous_stop_required;
                self.pending = None;
                Outcome::NotSubmitted(effect.command)
            }
            (WriteResult::AttRejected, None) => {
                self.stop_required = previous_stop_required;
                self.pending = None;
                Outcome::AttRejected(effect.command)
            }
            _ => self.invalidate(Fault::AmbiguousWrite),
        }
    }

    pub fn receive_response(&mut self, generation: u64, bytes: &[u8], now_ms: u64) -> Outcome {
        if generation != self.generation || self.pending.is_none() {
            return Outcome::Ignored;
        }
        if let Err(fault) = self.advance(now_ms) {
            return Outcome::Invalidated(fault);
        }
        let Ok(response) = ControlResponse::decode(bytes) else {
            return self.invalidate(Fault::InvalidResponse);
        };
        let pending = self.pending.as_mut().unwrap();
        if response.request_opcode != pending.effect.command.bytes()[0] {
            return self.invalidate(Fault::InvalidResponse);
        }
        match pending.progress {
            Progress::AwaitingResponse => self.complete(response),
            Progress::Writing(None) => {
                pending.progress = Progress::Writing(Some(response));
                Outcome::Pending
            }
            Progress::Writing(Some(previous)) if previous == response => Outcome::Pending,
            _ => self.invalidate(Fault::InvalidResponse),
        }
    }

    pub fn receive_status(&mut self, generation: u64, status: MachineStatus) -> Outcome {
        if generation != self.generation || !matches!(self.state, State::Owned | State::Unowned) {
            return Outcome::Ignored;
        }
        match self.status_fault(status) {
            Some(fault) if self.pending.is_none() => self.release_control(fault),
            Some(fault) => self.invalidate(fault),
            None => Outcome::Ignored,
        }
    }

    /// Shared with the host's immediate dispatch gate. Reset status never confirms a write.
    pub fn status_fault(&self, status: MachineStatus) -> Option<Fault> {
        if status == MachineStatus::Reset
            && self.state == State::Unowned
            && (self.initial_control == Some(InitialControl::Reacquire)
                || (self.releasing_control() && self.pending.is_none() && self.queued.is_none()))
        {
            return None;
        }
        status_fault(status, self.pending.as_ref().map(|p| p.effect.command))
    }

    pub fn disconnected(&mut self, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.clear();
        self.state = State::Disconnected;
        true
    }

    /// Sleep and other lifecycle revocations must call this before any further dispatch.
    pub fn interrupt(&mut self) -> Outcome {
        self.invalidate(Fault::Interrupted)
    }

    pub fn tick(&mut self, now_ms: u64) -> Result<(), ControlError> {
        self.advance(now_ms).map_err(ControlError::Fault)
    }

    /// Local issue time of the outstanding effect, derived from its existing deadline.
    pub fn pending_since_ms(&self) -> Option<u64> {
        self.pending
            .as_ref()
            .map(|pending| pending.deadline_ms - PROCEDURE_TIMEOUT_MS)
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            generation: self.generation,
            state: self.state,
            queued: self.queued,
            pending: self.pending.as_ref().map(|p| p.effect),
            requested_target: self.requested_target,
            acknowledged_target: self.acknowledged_target,
            stop_required: self.stop_required,
            erg_stop_required: self.erg_load_active
                || matches!(self.queued, Some(Command::Power(_)))
                || self
                    .pending
                    .as_ref()
                    .is_some_and(|p| matches!(p.effect.command, Command::Power(_))),
            capabilities: self.capabilities,
        }
    }

    fn advance(&mut self, now_ms: u64) -> Result<(), Fault> {
        let fault = if now_ms < self.now_ms {
            Some(Fault::ClockInvalid)
        } else if self
            .pending
            .as_ref()
            .is_some_and(|p| now_ms >= p.deadline_ms)
        {
            Some(Fault::Timeout)
        } else {
            None
        };
        self.now_ms = self.now_ms.max(now_ms);
        if let Some(fault) = fault {
            self.invalidate(fault);
            return Err(fault);
        }
        Ok(())
    }

    fn complete(&mut self, response: ControlResponse) -> Outcome {
        let pending = self.pending.take().unwrap();
        let command = pending.effect.command;
        if response.result != ProcedureResult::Success {
            self.stop_required = pending.previous_stop_required;
            if response.result == ProcedureResult::ControlNotPermitted {
                self.release_control(Fault::ControlLost);
            }
            return Outcome::Rejected {
                command,
                result: response.result,
            };
        }
        match command {
            Command::Acquire => {
                self.state = State::Owned;
                match self.initial_control {
                    Some(InitialControl::Acquire) => {
                        self.initial_control = Some(InitialControl::Reset);
                        self.queued = Some(Command::Reset);
                    }
                    Some(InitialControl::Reacquire) => self.initial_control = None,
                    _ if self.releasing_control() => self.queued = Some(Command::Reset),
                    _ => {}
                }
            }
            Command::Reset => {
                if self.release == Release::Requested {
                    self.release = Release::Confirmed;
                }
                self.release_control(Fault::Interrupted);
                self.stop_required = false;
                self.erg_load_active = false;
                if self.initial_control == Some(InitialControl::Reset) {
                    self.initial_control = Some(InitialControl::Reacquire);
                    self.queued = Some(Command::Acquire);
                }
            }
            Command::Power(_)
            | Command::Resistance(_)
            | Command::Inclination(_)
            | Command::Simulation(_) => {
                self.erg_load_active = matches!(command, Command::Power(_));
                self.acknowledged_target = command.target();
            }
            Command::Stop | Command::Pause => {
                self.acknowledged_target = None;
                if command == Command::Stop {
                    self.erg_load_active = false;
                    self.stop_required = false;
                }
            }
            Command::Start => {}
        }
        Outcome::Acknowledged(command)
    }

    fn clear(&mut self) {
        self.pending = None;
        self.queued = None;
        self.requested_target = None;
        self.acknowledged_target = None;
        self.capabilities = None;
    }

    // A settled status or conclusive rejection leaves no response to misattribute.
    // Keep the subscribed connection, but require a new explicit Acquire.
    fn release_control(&mut self, fault: Fault) -> Outcome {
        let capabilities = self.capabilities;
        self.clear();
        self.capabilities = capabilities;
        self.state = State::Unowned;
        Outcome::Invalidated(fault)
    }

    fn invalidate(&mut self, fault: Fault) -> Outcome {
        self.clear();
        self.state = State::Uncertain(fault);
        Outcome::Invalidated(fault)
    }
}

/// Shared status policy for the ordered core and the host's immediate dispatch gate.
/// The host may revoke on this result, but cannot acknowledge a procedure with it.
pub fn status_fault(status: MachineStatus, pending: Option<Command>) -> Option<Fault> {
    match (status, pending) {
        (MachineStatus::ControlLost, _) => Some(Fault::ControlLost),
        (MachineStatus::Reset, Some(Command::Reset))
        | (MachineStatus::Stopped, Some(Command::Stop | Command::Acquire))
        | (MachineStatus::Paused, Some(Command::Pause | Command::Acquire)) => None,
        (
            MachineStatus::Reset
            | MachineStatus::SafetyStop
            | MachineStatus::Stopped
            | MachineStatus::Paused,
            _,
        ) => Some(Fault::Interrupted),
        _ => None,
    }
}
