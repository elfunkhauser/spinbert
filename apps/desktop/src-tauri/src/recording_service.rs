//! Bounded recording actor; database work never runs in the BLE/session lock.
use crate::sensors::MeasurementProtocol;
use crate::storage::device_settings::MetricSources;
use crate::storage::{
    ActivityStore, CommittedPosition, SampleBatch, StoreError, StoredEvent, state_name,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use training_core::sources::METRICS;
use training_core::{
    capture::{Capture, CaptureEvent},
    recording::RecordingState,
    sources::{Channel, Measurement, Metric, SourceId, SourceKey},
};
use ts_rs::TS;
mod commands;
mod commit;
mod control;
mod flights;
mod input;
use commit::CommitTask;
#[cfg(test)]
use commit::{launch, prepared};
pub(crate) use control::ConnectControl;
pub use control::ControlStatus;
mod restore;
mod status;
mod wake;
mod workout;
#[cfg(test)]
use status::project;
use status::publish_status;
use wake::WakeBoundary;
pub use workout::WorkoutAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    SystemSleep,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MetricSource {
    pub device_id: String,
    pub protocol: MeasurementProtocol,
    pub available: bool,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LiveMetric {
    pub virtual_speed: bool,
    pub metric: String,
    pub value: Option<f64>,
    pub estimated: bool,
    pub distance_method: Option<crate::storage::history::DistanceMethod>,
    pub source: Option<MetricSource>,
    pub preferred: Option<MetricSource>,
    pub candidates: Vec<MetricSource>,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WheelSetting {
    pub device_id: String,
    pub circumference_mm: Option<u16>,
    pub wheel_observed: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingErrorKind {
    Storage,
    TrainerControl,
    Internal,
}

use RecordingErrorKind as ErrorKind;
type WorkerError = (ErrorKind, String);

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RideTotals {
    pub avg_power: Option<f64>,
    pub avg_heart_rate: Option<f64>,
    pub avg_cadence: Option<f64>,
    pub work_kj: Option<f64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub virtual_speed: bool,
    pub virtual_speed_needs_weight: bool,
    pub pause_reason: Option<PauseReason>,
    pub suspend_observation_available: bool,
    pub wheel_settings: Vec<WheelSetting>,
    pub sleep_prevention: String,
    pub activity_id: Option<String>,
    pub state: String,
    pub elapsed_ms: String,
    pub active_ms: String,
    pub confirm_short_ride: bool,
    pub persisted_through_ms: String,
    pub pending_fragments: usize,
    pub pending_events: usize,
    pub storage: String,
    pub error: Option<String>,
    #[serde(skip)]
    #[ts(skip)]
    pub error_kind: Option<RecordingErrorKind>,
    pub recovered_activities: usize,
    pub ride_totals: RideTotals,
    pub three_second_power: Option<f64>,
    pub metrics: Vec<LiveMetric>,
}
impl Default for RecordingStatus {
    fn default() -> Self {
        Self {
            virtual_speed: true,
            virtual_speed_needs_weight: true,
            pause_reason: None,
            suspend_observation_available: false,
            wheel_settings: Vec::new(),
            sleep_prevention: "inactive".into(),
            activity_id: None,
            state: "idle".into(),
            elapsed_ms: "0".into(),
            active_ms: "0".into(),
            confirm_short_ride: false,
            persisted_through_ms: "0".into(),
            pending_fragments: 0,
            pending_events: 0,
            storage: "healthy".into(),
            error: None,
            error_kind: None,
            recovered_activities: 0,
            ride_totals: RideTotals::default(),
            three_second_power: None,
            metrics: Vec::new(),
        }
    }
}
pub enum SourceInput {
    Connected {
        source: SourceId,
        generation: u64,
        at_ms: u64,
    },
    Data {
        source: SourceId,
        generation: u64,
        at_ms: u64,
        measurement: Measurement,
    },
    Disconnected {
        device_id: String,
        generation: u64,
        at_ms: u64,
    },
}
pub enum Action {
    SpeedPreference(bool),
    BodyWeight(Option<u32>),
    Circumference {
        device_id: String,
        value: Option<training_core::revolutions::WheelCircumference>,
    },
    Delete {
        activity_id: String,
    },
    ForgetSourceDevice(String),
    Preference {
        metric: Metric,
        source: Option<SourceId>,
    },
    Start {
        activity_id: String,
        start_utc_ms: i64,
    },
    Pause,
    Resume,
    Finish {
        end_utc_ms: i64,
    },
    Discard {
        activity_id: String,
    },
}
type Reply = oneshot::Sender<Result<RecordingStatus, String>>;
enum Command {
    Restore(restore::Request),
    Workout(workout::Request),
    Source(SourceInput),
    Control(
        crate::control_io::ControlEvent,
        Option<control::ConnectControl>,
    ),
    ControlRequest(control::Request),
    ExitStop(control::Intent),
    Action(
        Action,
        u64,
        Option<crate::control_dispatch::Revision>,
        Option<String>,
        Reply,
    ),
    Nudge(input::NudgeRequest),
}
#[derive(Default)]
struct Shared {
    #[cfg(test)]
    test_suspend: std::sync::OnceLock<crate::lifecycle::TestSuspendMonitor>,
    #[cfg(test)]
    test_stall_ms: std::sync::atomic::AtomicU64,
    overflow: AtomicBool,
    exiting: AtomicBool,
    fence: Arc<crate::control_dispatch::DispatchFence>,
    control: Mutex<control::TrainerControl>,
    workout: Mutex<
        Option<(
            training_core::workout::ExecutionSnapshot,
            crate::workout_status::WorkoutStatus,
        )>,
    >,
}
pub const STOP_UNCONFIRMED: &str = "Stop unconfirmed. Stop pedalling and check the trainer.";

#[derive(Clone, Default)]
pub struct RecordingStorage {
    path: PathBuf,
    opened: Arc<OnceLock<Arc<ActivityStore>>>,
}
impl RecordingStorage {
    pub fn as_ref(&self) -> Option<&Arc<ActivityStore>> {
        self.opened.get()
    }

    fn prepare_start(
        &self,
        activity_id: &str,
        start_utc_ms: i64,
    ) -> tokio::task::JoinHandle<Result<StartPreparation, StoreError>> {
        if let Some(store) = self.as_ref().cloned() {
            let id = activity_id.to_owned();
            tokio::spawn(async move {
                store.create(id, start_utc_ms).await?;
                Ok(StartPreparation::Created)
            })
        } else {
            let path = self.path.clone();
            tokio::spawn(async move {
                let (store, initial) = RecordingService::open_store(&path).await?;
                Ok(StartPreparation::Opened(store, initial))
            })
        }
    }
}

pub struct RecordingService {
    pub store: RecordingStorage,
    tx: mpsc::Sender<Command>,
    status: Arc<Mutex<RecordingStatus>>,
    input: Arc<Shared>,
    pub origin: crate::ElapsedClock,
}
impl Drop for RecordingService {
    fn drop(&mut self) {
        self.input.fence.revoke();
        if let Ok(control) = self.input.control.lock() {
            control.retire();
        }
    }
}
#[derive(Default)]
struct InitialSettings {
    body_weight_kg: Option<u32>,
    recovered: usize,
    sources: MetricSources,
}
enum StartPreparation {
    Opened(Arc<ActivityStore>, InitialSettings),
    Created,
}
struct StartFlight {
    task: tokio::task::JoinHandle<Result<StartPreparation, StoreError>>,
    activity_id: String,
    start_utc_ms: i64,
    requested_at_ms: u64,
    reply: Reply,
    cancelled: bool,
}
impl StartFlight {
    fn cancellation_reason(&self, wake: &WakeBoundary) -> Option<&'static str> {
        if self.cancelled || self.reply.is_closed() {
            Some("Recording start was cancelled before storage confirmed it.")
        } else if !wake.accepts(self.requested_at_ms) {
            Some("Recording start was cancelled by system sleep. Start again when ready.")
        } else {
            None
        }
    }
}
/// Abort pending wheel-setting reads for a device, optionally only for one connection generation.
fn abort_wheel_reads(
    reads: &mut BTreeMap<SourceId, WheelRead>,
    device_id: &str,
    generation: Option<u64>,
) {
    reads.retain(|source, read| {
        if source.device_id == device_id && generation.is_none_or(|g| read.generation == g) {
            read.task.abort();
            false
        } else {
            true
        }
    });
}
struct WheelRead {
    task: tokio::task::JoinHandle<
        Result<Option<training_core::revolutions::WheelCircumference>, StoreError>,
    >,
    generation: u64,
    connected_at_ms: u64,
}
impl WheelRead {
    fn load(
        store: Arc<ActivityStore>,
        source: &SourceId,
        generation: u64,
        connected_at_ms: u64,
    ) -> Self {
        let device_id = source.device_id.clone();
        Self {
            task: tokio::spawn(async move { store.circumference(device_id).await }),
            generation,
            connected_at_ms,
        }
    }
}
struct SourceWrite {
    task: tokio::task::JoinHandle<Result<(), StoreError>>,
    sources: MetricSources,
    reply: Reply,
}

fn apply_sources(
    capture: &mut Capture,
    sources: MetricSources,
    now: u64,
) -> Result<(), training_core::capture::CaptureError> {
    for (metric, source) in METRICS.into_iter().zip(sources) {
        if capture.sources().preferences(metric).first() != source.as_ref() {
            capture.advance(now)?;
            capture.set_metric_source(metric, source, now)?;
        }
    }
    Ok(())
}

struct WheelWrite {
    task: tokio::task::JoinHandle<Result<(), StoreError>>,
    device_id: String,
    value: Option<training_core::revolutions::WheelCircumference>,
    requested_at_ms: u64,
    reply: Reply,
}
struct DeleteFlight {
    task: tokio::task::JoinHandle<Result<(), StoreError>>,
    activity_id: String,
    discarding: bool,
    reply: Reply,
}
#[cfg(test)]
impl Shared {
    fn test_suspend(&self) -> &crate::lifecycle::TestSuspendMonitor {
        self.test_suspend
            .get_or_init(|| crate::lifecycle::TestSuspendMonitor::new(self.fence.clone()))
    }
}
impl RecordingService {
    #[cfg(test)]
    pub(crate) fn set_suspended(&self, suspended: bool) {
        self.input
            .test_suspend()
            .set_suspended(suspended, self.origin);
    }

    pub async fn open(path: PathBuf, origin: crate::ElapsedClock) -> Result<Arc<Self>, StoreError> {
        let (store, initial) = Self::open_store(&path).await?;
        Ok(Self::spawn(path, Some(store), origin, initial, None))
    }
    async fn open_store(
        path: &std::path::Path,
    ) -> Result<(Arc<ActivityStore>, InitialSettings), StoreError> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|_| StoreError::Database)?;
            // Health data and its -wal/-shm/recovery files stay private to this user.
            // Mobile app sandboxes already isolate this directory.
            #[cfg(all(unix, desktop))]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                    .map_err(|_| StoreError::Database)?;
            }
        }
        let store = Arc::new(ActivityStore::open(path.to_owned()).await?);
        // The directory also holds data that stays in backups, so flag the files. SQLite
        // recreates a deleted -wal/-shm on the next open, so this runs on every open.
        #[cfg(target_os = "ios")]
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            let file = std::path::PathBuf::from(file);
            if file.exists() {
                crate::phone_remote::mobile::exclude_from_backup(&file, false)
                    .map_err(|_| StoreError::Database)?;
            }
        }
        let recovered = store.recover().await?.len();
        let sources = store.metric_sources().await?;
        let utc_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .ok_or(StoreError::InvalidData)?;
        let body_weight_kg = store
            .athlete_settings_at(utc_ms)
            .await?
            .and_then(|s| s.snapshot().body_weight_kg);
        Ok((
            store,
            InitialSettings {
                recovered,
                sources,
                body_weight_kg,
            },
        ))
    }
    pub fn without_storage(path: PathBuf, origin: crate::ElapsedClock, error: String) -> Arc<Self> {
        Self::spawn(path, None, origin, InitialSettings::default(), Some(error))
    }
    fn spawn(
        storage_path: PathBuf,
        store: Option<Arc<ActivityStore>>,
        origin: crate::ElapsedClock,
        initial: InitialSettings,
        error: Option<String>,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::channel(128);
        let status = Arc::new(Mutex::new(RecordingStatus {
            recovered_activities: initial.recovered,
            storage: if store.is_some() {
                "healthy"
            } else {
                "unavailable"
            }
            .into(),
            error: error.clone(),
            error_kind: error.as_ref().map(|_| ErrorKind::Storage),
            ..Default::default()
        }));
        let input = Arc::new(Shared::default());
        let store = RecordingStorage {
            path: storage_path,
            opened: Arc::new(store.map(OnceLock::from).unwrap_or_default()),
        };
        let service = Arc::new(Self {
            store: store.clone(),
            tx,
            status: status.clone(),
            input: input.clone(),
            origin,
        });
        tokio::spawn(run(rx, store, status, input, origin, initial, error));
        service
    }
    pub fn control_fence(&self) -> Arc<crate::control_dispatch::DispatchFence> {
        self.input.fence.clone()
    }
    fn send(&self, command: Command) -> Result<(), ()> {
        self.tx.try_send(command).map_err(|failure| {
            self.input.fence.revoke();
            if let Command::Control(crate::control_io::ControlEvent::Ready { writer, .. }, _) =
                failure.into_inner()
            {
                writer.retire();
            }
            self.input.overflow.store(true, Ordering::SeqCst);
        })
    }
    /// Explicit primary-link cancellation is admitted atomically with intent capture.
    pub fn revoke_control(&self, generation: u64) {
        let Ok(control) = self.input.control.lock() else {
            self.input.fence.revoke();
            return;
        };
        self.input.fence.revoke();
        control.retire();
        self.note_control(crate::control_io::ControlEvent::Disconnected { generation });
    }
    pub fn note_control(&self, event: crate::control_io::ControlEvent) {
        let _ = self.send(Command::Control(event, None));
    }
    pub(crate) fn note_control_connection(
        &self,
        event: crate::control_io::ControlEvent,
        connect: ConnectControl,
    ) {
        let _ = self.send(Command::Control(event, Some(connect)));
    }

    pub(crate) fn equipment_epoch(&self) -> Option<u64> {
        if self.input.exiting.load(Ordering::SeqCst) {
            return None;
        }
        self.input.fence.awake_epoch()
    }
    /// Called before a native Status frame is queued. Only revoke here; the actor
    /// remains the sole writer of the pure procedure state. Return false only
    /// for a consumed device-profile status or a status already queued here.
    pub fn observe_control_status(
        &self,
        writer: &crate::control_io::ControlWriter,
        bytes: &[u8],
        d100_profile: bool,
    ) -> bool {
        use training_core::ftms::{
            FtmsError,
            control::MachineStatus,
            procedure::{Command as ProcedureCommand, Outcome, State, status_fault},
        };
        // The verified firmware sends only one operand byte in this advisory status.
        if d100_profile && matches!(bytes, [0x07, _]) {
            return false;
        }
        let Ok(control) = self.input.control.lock() else {
            writer.retire();
            self.input.fence.revoke();
            return true;
        };
        let status = MachineStatus::decode(bytes);
        let snapshot = control.snapshot();
        let current = snapshot.generation == writer.generation();
        let pending = current
            .then_some(snapshot.pending)
            .flatten()
            .map(|effect| effect.command);
        // This device's startup reset burst must not grant control or hide a reset
        // after target admission. Check and consume it under the dispatch owner lock.
        let acquiring = snapshot.state == State::Unowned
            && ((pending == Some(ProcedureCommand::Acquire) && snapshot.queued.is_none())
                || (pending.is_none() && snapshot.queued == Some(ProcedureCommand::Acquire)));
        let acquired = snapshot.state == State::Owned
            && pending.is_none()
            && matches!(snapshot.queued, None | Some(ProcedureCommand::Reset))
            && matches!(
                control.status().outcome,
                Some(Outcome::Acknowledged(ProcedureCommand::Acquire))
            );
        if d100_profile
            && current
            && writer.is_live()
            && (acquiring || acquired)
            && snapshot.requested_target.is_none()
            && snapshot.acknowledged_target.is_none()
            && status == Ok(MachineStatus::Reset)
        {
            return false;
        }
        let revoke = match status {
            Ok(status) if current => control.session.status_fault(status).is_some(),
            Ok(status) => status_fault(status, None).is_some(),
            Err(FtmsError::UnsupportedStatus(_)) => false,
            Err(_) => true,
        };
        if revoke
            && current
            && pending.is_none()
            && matches!(snapshot.state, State::Owned | State::Unowned)
            && status.is_ok()
            && writer.is_live()
        {
            self.input.fence.revoke();
            // Queue under the intent-admission lock: old intents lose their permit,
            // and new intents cannot overtake this status in the recording actor.
            if self
                .send(Command::Control(
                    crate::control_io::ControlEvent::Status {
                        generation: writer.generation(),
                        received_at_ms: self.origin.elapsed_ms(),
                        bytes: bytes.to_vec(),
                    },
                    None,
                ))
                .is_err()
            {
                writer.retire();
            }
            return false;
        }
        if revoke {
            // Hold the owner lock through retirement so Ready/request processing
            // cannot overtake this native observation before the link is fenced.
            writer.retire();
            if current {
                self.input.fence.revoke();
            }
        }
        true
    }
    pub fn begin_exit(&self) -> Result<u64, training_core::ftms::procedure::ControlError> {
        use training_core::ftms::procedure::{Command as ProcedureCommand, ControlError};
        self.input.exiting.store(true, Ordering::SeqCst);
        let control = self.input.control.lock().map_err(|_| {
            self.input.fence.revoke();
            ControlError::Unavailable
        })?;
        let generation = control.snapshot().generation;
        let revision = self
            .input
            .fence
            .begin_cleanup()
            .ok_or(ControlError::Unavailable)?;
        self.send(Command::ExitStop(control::Intent {
            command: ProcedureCommand::Stop,
            generation,
            revision,
        }))
        .map_err(|_| ControlError::Unavailable)?;
        Ok(generation)
    }

    /// Cancel only exit admission. Never resume capture or rearm trainer targets.
    pub fn cancel_exit(&self) {
        if let Ok(control) = self.input.control.lock() {
            self.input.exiting.store(false, Ordering::SeqCst);
            if control.quiescent()
                && let Some(revision) = self.input.fence.revision()
            {
                self.input.fence.finish_cleanup(revision);
            }
        }
    }

    pub fn mark_stop_unconfirmed(&self, generation: u64) {
        if let Ok(mut control) = self.input.control.lock() {
            control.mark_stop_unconfirmed(generation);
        }
    }

    pub fn unconfirmed_stop_generation(&self) -> Option<u64> {
        self.input
            .control
            .lock()
            .ok()
            .and_then(|control| control.unconfirmed_stop_generation())
    }

    pub async fn await_control_stop(
        &self,
        generation: u64,
    ) -> Result<(), training_core::ftms::procedure::ControlError> {
        self.await_control_cleanup(generation, false).await
    }

    pub async fn reset_before_disconnect(
        &self,
        generation: u64,
    ) -> Result<(), training_core::ftms::procedure::ControlError> {
        use training_core::ftms::procedure::{ControlError, State};
        let Some(status) = self
            .control_state()
            .filter(|s| s.snapshot.generation == generation)
        else {
            return Ok(());
        };
        if status.confirmation_required {
            return Ok(());
        }
        let snapshot = status.snapshot;
        match snapshot.state {
            State::Owned | State::Unowned => self.await_control_cleanup(generation, true).await,
            State::Uncertain(fault) => Err(ControlError::Fault(fault)),
            State::Disconnected if snapshot.stop_required => Err(ControlError::StopRequired),
            State::Disconnected => Ok(()),
        }
    }

    async fn await_control_cleanup(
        &self,
        generation: u64,
        reset: bool,
    ) -> Result<(), training_core::ftms::procedure::ControlError> {
        use training_core::ftms::procedure::{
            Command, ControlError, Fault, Outcome, PROCEDURE_TIMEOUT_MS, State,
        };
        // Allow at most two procedure budgets, including an earlier write or Acquire.
        tokio::time::timeout(Duration::from_millis(PROCEDURE_TIMEOUT_MS * 2), async {
            if reset {
                self.trainer_command(generation, Command::Reset).await?;
            }
            loop {
                {
                    let control = self
                        .input
                        .control
                        .lock()
                        .map_err(|_| ControlError::Unavailable)?;
                    let status = control.status();
                    let snapshot = status.snapshot;
                    if snapshot.generation != generation {
                        return Err(ControlError::StaleGeneration);
                    }
                    if let State::Uncertain(fault) = snapshot.state
                        && (reset || snapshot.stop_required || control.stop_pending())
                    {
                        return Err(ControlError::Fault(fault));
                    }
                    if reset {
                        if snapshot.pending.is_none() && snapshot.queued.is_none() {
                            return if status.outcome == Some(Outcome::Acknowledged(Command::Reset))
                            {
                                Ok(())
                            } else {
                                Err(ControlError::Unavailable)
                            };
                        }
                    } else if !control.stop_pending() {
                        return if snapshot.stop_required || status.stop_unconfirmed {
                            Err(ControlError::Unavailable)
                        } else {
                            Ok(())
                        };
                    }
                    if !status.transport_ready {
                        return Err(ControlError::Unavailable);
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or(Err(ControlError::Fault(Fault::Timeout)))
    }

    /// Saving control metadata is separate from confirming trainer Stop and ride samples.
    pub async fn await_control_history(&self) -> Result<(), StoreError> {
        tokio::time::timeout(
            Duration::from_millis(training_core::ftms::procedure::PROCEDURE_TIMEOUT_MS),
            async {
                loop {
                    {
                        let control = self.input.control.lock().map_err(|_| StoreError::Closed)?;
                        if control.history.idle() {
                            return Ok(());
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            },
        )
        .await
        .unwrap_or(Err(StoreError::Busy))
    }

    /// Queue acceptance only. Applied targets/FTMS rejection are reported in control_state.
    pub async fn trainer_command(
        &self,
        generation: u64,
        command: training_core::ftms::procedure::Command,
    ) -> Result<ControlStatus, training_core::ftms::procedure::ControlError> {
        self.trainer_command_at(generation, command, None, None)
            .await
    }

    pub async fn trainer_command_at(
        &self,
        generation: u64,
        command: training_core::ftms::procedure::Command,
        edit_revision: Option<crate::control_dispatch::Revision>,
        expected_target: Option<training_core::ftms::targets::Target>,
    ) -> Result<ControlStatus, training_core::ftms::procedure::ControlError> {
        use training_core::ftms::procedure::{Command as ProcedureCommand, ControlError};
        let cleanup = command.stops() || command == ProcedureCommand::Reset;
        let result = {
            let control = self
                .input
                .control
                .lock()
                .map_err(|_| ControlError::Unavailable)?;
            control.ensure_generation(generation)?;
            if self.input.exiting.load(Ordering::SeqCst) && !cleanup {
                return Err(ControlError::Busy);
            }
            let revision = if cleanup {
                self.input.fence.begin_cleanup()
            } else if let Some(expected) = edit_revision {
                if self.input.fence.edit_revision() != Some(expected)
                    || control.unconfirmed_stop_generation() == Some(generation)
                {
                    return Err(ControlError::Busy);
                }
                Some(expected)
            } else {
                self.input.fence.revision()
            }
            .ok_or(ControlError::Unavailable)?;
            let (reply, result) = oneshot::channel();
            self.send(Command::ControlRequest(control::Request {
                expected_target,
                intent: control::Intent {
                    command,
                    generation,
                    revision,
                },
                at_ms: self.origin.elapsed_ms(),
                reply: Some(reply),
            }))
            .map_err(|_| ControlError::Unavailable)?;
            result
        };
        result.await.map_err(|_| ControlError::Unavailable)?
    }
    pub fn control_state(&self) -> Option<ControlStatus> {
        self.input.control.lock().ok().map(|control| {
            let mut status = control.status();
            if !status.stop_unconfirmed {
                status.edit_revision = self.input.fence.edit_revision();
            }
            status
        })
    }
    pub fn reacquire_generation(&self) -> Option<u64> {
        use training_core::ftms::procedure::{Command, Outcome};
        let control = self.input.control.lock().ok()?;
        let status = control.status();
        // Reacquire ownership only. Never replay a target or Start, or retry a rejection.
        (status.can_acquire
            && !status.confirmation_required
            && status.snapshot.pending.is_none()
            && status.snapshot.queued.is_none()
            && !self.input.fence.cleanup_pending()
            && !matches!(
                status.outcome,
                Some(
                    Outcome::Rejected {
                        command: Command::Acquire,
                        ..
                    } | Outcome::NotSubmitted(Command::Acquire)
                        | Outcome::AttRejected(Command::Acquire)
                )
            ))
        .then_some(status.snapshot.generation)
    }
    pub fn control_snapshot(&self) -> Option<training_core::ftms::procedure::Snapshot> {
        self.control_state().map(|status| status.snapshot)
    }
    pub fn note(&self, input: SourceInput) {
        let _ = self.send(Command::Source(input));
    }
    pub fn status(&self) -> RecordingStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| RecordingStatus {
                storage: "unavailable".into(),
                error: Some("Recording status unavailable.".into()),
                error_kind: Some(ErrorKind::Internal),
                ..Default::default()
            })
    }
    pub async fn restore(
        &self,
        candidate: crate::storage::backup::RestoreCandidate,
    ) -> Result<PathBuf, String> {
        let result = {
            let admission = self
                .input
                .control
                .lock()
                .map_err(|_| "Trainer control unavailable.".to_string())?;
            let revision =
                self.input.fence.begin_cleanup().ok_or_else(|| {
                    "Trainer cleanup is unavailable. Retry after waking.".to_string()
                })?;
            let (reply, result) = oneshot::channel();
            self.send(Command::Restore(restore::Request {
                candidate,
                reply,
                intent: control::Intent {
                    command: training_core::ftms::procedure::Command::Stop,
                    generation: admission.snapshot().generation,
                    revision,
                },
                requested_at_ms: self.origin.elapsed_ms(),
            }))
            .map_err(|_| "Recording command queue unavailable.".to_string())?;
            result
        };
        result.await.map_err(|_| "Recording worker stopped during restore. Restart the app and inspect the saved history.".to_string())?
    }
    pub async fn action(&self, action: Action) -> Result<RecordingStatus, String> {
        self.action_for_ride(action, None).await
    }
    pub(crate) async fn action_for_ride(
        &self,
        action: Action,
        seen_ride: Option<String>,
    ) -> Result<RecordingStatus, String> {
        let result = {
            let _admission = self
                .input
                .control
                .lock()
                .map_err(|_| "Trainer control unavailable.".to_string())?;
            if self.input.exiting.load(Ordering::SeqCst)
                && !matches!(&action, Action::Pause | Action::Finish { .. })
            {
                return Err("The app is closing. Cancel closing before changing training.".into());
            }
            let (reply, result) = oneshot::channel();
            let resume_revision = if matches!(action, Action::Resume) {
                self.input.fence.revision()
            } else {
                None
            };
            self.send(Command::Action(
                action,
                self.origin.elapsed_ms(),
                resume_revision,
                seen_ride,
                reply,
            ))
            .map_err(|_| "Recording command queue unavailable.".to_string())?;
            result
        };
        result
            .await
            .map_err(|_| "Recording worker stopped.".to_string())?
    }
}
/// Owns capture, workout state and the lifetime of asynchronous storage operations.
/// Tasks run storage I/O off the actor, which applies their completions in order.
struct Actor {
    virtual_speed: bool,
    body_weight_kg: Option<u32>,
    starting: Option<StartFlight>,
    restoring: Option<restore::RestoreTask>,
    deleting: Option<DeleteFlight>,
    wheel_reads: BTreeMap<SourceId, WheelRead>,
    wheel_write: Option<WheelWrite>,
    source_write: Option<SourceWrite>,
    finish_replies: Vec<Reply>,
    start_utc_patch: Option<i64>,
    last_commit: u64,
    blocked: bool,
    error: Option<WorkerError>,
    finish_utc: Option<i64>,
    flight: Option<CommitTask>,
    wake: WakeBoundary,
    sleep: crate::lifecycle::SleepPrevention,
    display_sleep: Option<crate::lifecycle::SleepPrevention>,
    workout: workout::Owner,
    capture: Capture,
    recovered: usize,
    origin: crate::ElapsedClock,
    input: Arc<Shared>,
    status: Arc<Mutex<RecordingStatus>>,
    store: RecordingStorage,
}

impl Actor {
    fn update_speed(&mut self, now: u64) -> Result<(), training_core::capture::CaptureError> {
        let grade = self
            .input
            .control
            .lock()
            .ok()
            .and_then(|control| control.snapshot().acknowledged_target)
            .map_or(0.0, |target| match target {
                training_core::ftms::targets::Target::Simulation(parameters) => {
                    f64::from(parameters.grade_hundredths_percent) / 10_000.0
                }
                _ => 0.0,
            });
        let model = self
            .body_weight_kg
            .filter(|_| self.virtual_speed)
            .map(|kg| (f64::from(kg), grade));
        if self.capture.sources().virtual_speed() != model {
            self.capture.set_virtual_speed(model, now)?;
        }
        Ok(())
    }
    fn has_unsaved(&self) -> bool {
        self.flight.is_some()
            || !self.capture.samples().is_empty()
            || !self.capture.events().is_empty()
    }

    fn observe_wake(&mut self, now: &mut u64) -> Result<(), training_core::capture::CaptureError> {
        let result = self
            .wake
            .observe(self.origin, now, &mut self.capture, &mut self.error);
        #[cfg(test)]
        {
            *now += self.input.test_stall_ms.load(Ordering::Relaxed);
        }
        if result.is_err() && self.capture.recording().state() == RecordingState::Interrupted {
            self.workout.end_interrupted(&mut self.capture, &self.input);
        }
        result
    }

    fn reject_while_asleep(&self, command: Option<Command>) -> Option<Command> {
        if !self.wake.sleeping() {
            return command;
        }
        let command = command?;
        let reason = "System sleep is in progress. Retry after waking.".to_string();
        match command {
            Command::ControlRequest(request) => {
                if let Some(reply) = request.reply {
                    let _ = reply.send(Err(
                        training_core::ftms::procedure::ControlError::Unavailable,
                    ));
                }
            }
            Command::Action(_, _, _, _, reply) => {
                let _ = reply.send(Err(reason));
            }
            Command::Workout(request) => request.reject(&reason),
            Command::Restore(request) => {
                let _ = request.reply.send(Err(reason));
            }
            Command::Control(crate::control_io::ControlEvent::Ready { writer, .. }, _) => {
                writer.retire()
            }
            Command::Control(..) | Command::Source(_) | Command::ExitStop(_) => {}
            Command::Nudge(_) => {
                unreachable!("nudge is resolved before command handling")
            }
        }
        None
    }

    fn shutdown(self) {
        self.input.fence.revoke();
        if let Ok(control) = self.input.control.lock() {
            control.retire();
        }
        if let Some(restore) = self.restoring {
            restore.shutdown();
        }
        for read in self.wheel_reads.into_values() {
            read.task.abort();
        }
        if let Some(write) = self.wheel_write {
            write.task.abort();
            let _ = write.reply.send(Err("Recording worker stopped while saving a wheel setting. Reconnect after restarting to load the saved value.".into()));
        }
        if let Some(pending) = self.deleting {
            pending.task.abort();
            let _ = pending.reply.send(Err("Recording worker stopped during deletion. Inspect saved history after restarting before retrying.".into()));
        }
        if let Some(start) = self.starting {
            start.task.abort();
            let _ = start.reply.send(Err(
                "Recording worker stopped during start preparation. Restart to inspect recovered data."
                    .into(),
            ));
        }
        for reply in self.finish_replies {
            let _ = reply.send(Err(
                "Recording worker stopped before finish acknowledgement.".into(),
            ));
        }
    }
}

async fn run(
    mut rx: mpsc::Receiver<Command>,
    store: RecordingStorage,
    status: Arc<Mutex<RecordingStatus>>,
    input: Arc<Shared>,
    origin: crate::ElapsedClock,
    initial: InitialSettings,
    initial_error: Option<String>,
) {
    let mut capture = Capture::default();
    apply_sources(&mut capture, initial.sources, 0).expect("validated stored metric sources");
    let workout = workout::Owner::default();
    let mut sleep = crate::lifecycle::SleepPrevention::default();
    sleep.update("-i");
    let wake = WakeBoundary::new(&input);
    // Poll task completions, deadlines and input freshness even when no commands arrive.
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    let mut actor = Actor {
        virtual_speed: true,
        body_weight_kg: initial.body_weight_kg,
        starting: None,
        restoring: None,
        deleting: None,
        wheel_reads: BTreeMap::new(),
        wheel_write: None,
        source_write: None,
        finish_replies: Vec::new(),
        start_utc_patch: None,
        last_commit: 0,
        blocked: false,
        error: initial_error.map(|message| (ErrorKind::Storage, message)),
        finish_utc: None,
        flight: None,
        wake,
        sleep,
        display_sleep: None,
        workout,
        capture,
        recovered: initial.recovered,
        origin,
        input,
        status,
        store,
    };
    let _ = actor.update_speed(0);
    loop {
        // Give queued commands precedence over a ready timer so input boundaries stay ordered.
        let command = tokio::select! {biased; c=rx.recv()=>match c {Some(c)=>Some(c),None=>break},_ = ticker.tick()=>None};
        let mut now = 0;
        let _ = actor.observe_wake(&mut now);
        let command = command.and_then(|command| match command {
            Command::Nudge(request) => request.resolve(&actor.input).map(Command::ControlRequest),
            command => Some(command),
        });
        let replacing = actor
            .restoring
            .as_ref()
            .is_some_and(restore::RestoreTask::replacing);
        // Apply completed history saves before the next command checks the queue budget.
        if let Ok(mut control) = actor.input.control.lock() {
            control
                .history
                .associate(&actor.capture, actor.start_utc_patch);
            control.history.flush(actor.store.as_ref(), now);
        }
        let command = actor.reject_while_asleep(command);
        let overflowed = actor.input.overflow.swap(false, Ordering::SeqCst);
        if overflowed {
            actor.workout.cancel_preparation();
            if let Some(start) = &mut actor.starting {
                start.cancelled = true;
            }
            if !actor.wake.sleeping()
                && matches!(
                    actor.capture.recording().state(),
                    RecordingState::Recording | RecordingState::Paused
                )
            {
                let _ = actor.capture.interrupt(now);
                actor.error = Some((
                    ErrorKind::Internal,
                    "Recording interrupted: input queue overflow. Live data may continue.".into(),
                ));
            }
        }
        if let Some(command) = command {
            now = actor.handle_command(command, now, replacing);
        }
        now = actor.poll_flights(now, replacing).await;
        if !actor.wake.sleeping()
            && actor.capture.advance(now).is_err()
            && matches!(
                actor.capture.recording().state(),
                RecordingState::Recording | RecordingState::Paused
            )
        {
            let _ = actor.capture.interrupt(now);
            actor.error = Some((
                ErrorKind::Internal,
                "Recording interrupted at its ten-second/fragment/event buffer limit.".into(),
            ));
        }
        let (updated_now, storage_failed) = actor.poll_commit(now).await;
        now = updated_now;
        // Settle native outcomes before the workout uses control readiness.
        if let Ok(mut control) = actor.input.control.lock() {
            control.observe(now, |at| actor.wake.accepts(at) && !replacing);
            control.complete_write(now, &actor.input.fence);
        }
        actor.apply_starting_power(now, replacing);
        if !actor.wake.sleeping() && actor.update_speed(now).is_err() {
            let _ = actor.capture.interrupt(now);
            actor.error = Some((
                ErrorKind::Internal,
                "Recording interrupted while updating virtual speed.".into(),
            ));
        }
        // A command handled after overflow detection may have started a new preparation.
        if storage_failed || actor.blocked || overflowed {
            actor.workout.cancel_preparation();
        }
        let _ = actor.observe_wake(&mut now);
        if let Some(started) = actor.workout.poll_start(
            &mut actor.capture,
            &actor.input,
            &actor.wake,
            now,
            &mut actor.start_utc_patch,
        ) {
            if let Err(reason) = &started.result {
                let kind = if started.storage_failed {
                    ErrorKind::Storage
                } else {
                    ErrorKind::Internal
                };
                actor.error = Some((kind, reason.clone()));
            }
            if started.created {
                actor.blocked = false;
                actor.last_commit = now;
                actor.finish_utc = None;
            } else if matches!(
                actor.capture.recording().state(),
                RecordingState::Idle | RecordingState::Completed
            ) && !actor.has_unsaved()
            {
                let snapshot = actor.projected();
                for reply in actor.finish_replies.drain(..) {
                    let _ = reply.send(Ok(snapshot.clone()));
                }
            }
            let snapshot = actor.projected();
            publish_status(&actor.status, snapshot);
            actor
                .workout
                .publish(&actor.input, actor.capture.recording().state());
            if started.reply.send(started.result).is_err() && actor.workout.busy() {
                let _ = actor.workout.update(
                    &mut actor.capture,
                    &actor.input,
                    now,
                    training_core::workout::WorkoutIntent::Pause(
                        training_core::workout::PauseReason::InputFailure,
                    ),
                );
                if started.created {
                    let _ = actor.capture.interrupt(now);
                }
                actor.error = Some((
                    ErrorKind::Internal,
                    "Workout start caller disconnected before acknowledgement.".into(),
                ));
            }
        }
        if let Err(reason) =
            actor
                .workout
                .poll_resume(&mut actor.capture, &actor.input, &actor.wake, now)
        {
            actor.error = Some((ErrorKind::TrainerControl, reason));
        }
        // Seal samples first so a checkpoint failure feeds the same workout update.
        let commit = actor.checkpoint_for_commit(now);
        let workout_intent = if actor.wake.sleeping()
            || actor.wake.pause_reason(&actor.capture).is_some()
        {
            training_core::workout::WorkoutIntent::Pause(training_core::workout::PauseReason::Sleep)
        } else if storage_failed
            || actor.blocked
            || actor
                .input
                .control
                .lock()
                .is_ok_and(|control| control.history.blocked(now))
        {
            training_core::workout::WorkoutIntent::Pause(
                training_core::workout::PauseReason::StorageFailure,
            )
        } else if overflowed {
            training_core::workout::WorkoutIntent::Pause(
                training_core::workout::PauseReason::InputFailure,
            )
        } else {
            training_core::workout::WorkoutIntent::Observe
        };
        if let Err(reason) =
            actor
                .workout
                .update(&mut actor.capture, &actor.input, now, workout_intent)
        {
            actor.error = Some((ErrorKind::TrainerControl, reason));
        }
        if let Some(id) = commit {
            actor.launch_commit(id);
        }
        // Dispatch demands from this workout update after applying any overflow to the current link.
        if let Ok(mut control) = actor.input.control.lock() {
            if overflowed
                && control.snapshot().state != training_core::ftms::procedure::State::Disconnected
            {
                control.interrupt();
            }
            control
                .history
                .associate(&actor.capture, actor.start_utc_patch);
            control.observe(now, |at| actor.wake.accepts(at) && !replacing);
            control.poll(now, &actor.input.fence);
            control.history.flush(actor.store.as_ref(), now);
            if control.history.blocked(now) {
                actor.error = Some((ErrorKind::Storage, "Trainer command history could not be saved. New targets are blocked; Stop remains available.".into()));
            }
        }
        actor
            .workout
            .publish(&actor.input, actor.capture.recording().state());
        actor.sleep.update("-i");
        let snapshot = actor.projected();
        publish_status(&actor.status, snapshot);
    }
    actor.shutdown();
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod suspend_tests;

#[cfg(test)]
mod start_tests;

#[cfg(test)]
mod delete_tests;

#[cfg(test)]
mod wheel_read_tests;

#[cfg(test)]
mod wheel_write_tests;

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod workout_event_tests;
