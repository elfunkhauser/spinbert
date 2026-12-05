use crate::recording_service::{
    Action, ConnectControl, RecordingService, RecordingStatus, SourceInput,
};
use crate::sensors::SensorHub;
use crate::{
    ble::{BleTransport, ConnectionInfo, DeviceSummary, TransportEvent},
    dto::{AppError, ErrorCode, SnapshotDto},
};
use export_picker::{save_export, write_export};
use foreground::{ForegroundRecovery, RecoveryLink};
use history::history_error;
use picked_file::{PickedFile, picked_file, picked_filename};
use std::{
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};
use tauri::ipc::Channel;
#[cfg(test)]
use tests::connect_test_sensor;
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use training_core::session::Session;
use training_core::sources::{Channel as SourceChannel, Measurement, SourceId};
use training_desktop::ElapsedClock;

#[derive(Debug, PartialEq, Eq)]
pub enum ExitError {
    Recording,
    Control,
    Reset,
    Disconnect,
    Both,
}

impl ExitError {
    pub fn warning(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Recording => (
                "Recording is still unsaved",
                "Your latest recording could not be saved. Stay in Spinbert to retry, or quit and keep only the last confirmed saved data.",
                "Quit without saving",
            ),
            Self::Control => (
                "Trainer stop not confirmed",
                "Your recording is saved, but the trainer has not confirmed Stop and may retain its resistance setting. Stay in Spinbert to check the trainer, or quit anyway.",
                "Quit anyway",
            ),
            Self::Reset => (
                "Trainer reset not confirmed",
                "The trainer may still be holding resistance. Retry the reset or quit anyway.",
                "Quit anyway",
            ),
            Self::Disconnect => (
                "Device disconnection failed",
                "A device could not be disconnected. Stay in Spinbert to check your devices, or quit anyway.",
                "Quit anyway",
            ),
            Self::Both => (
                "Recording unsaved and trainer stop unconfirmed",
                "Your latest recording could not be saved, and the trainer has not confirmed Stop. It may retain its resistance setting. Stay in Spinbert to retry, or quit and keep only the last confirmed saved data.",
                "Quit without saving",
            ),
        }
    }
}

struct Watcher {
    id: String,
    channel: Channel<SnapshotDto>,
    pending: Option<String>,
}

pub(crate) mod foreground;

#[derive(Default)]
pub struct SessionState {
    diagnostic_preview: Option<String>,
    warned_disconnect_generation: Option<u64>,
    workout_file: Option<workout_files::Pending>,
    prepared_workout: Option<workout_execution::Preparation>,
    pub core: Session,
    pub sensors: SensorHub,
    pub(crate) recording: Option<Arc<RecordingService>>,
    recording_error: Option<AppError>,
    pub(crate) primary_device: Option<String>,
    connect_control: ConnectControl,
    foreground: ForegroundRecovery,
    info: Option<ConnectionInfo>,
    error: Option<AppError>,
    watcher: Option<Watcher>,
    sequence: u64,
    latency: Option<crate::latency::LatencyProbe>,
}

impl SessionState {
    pub fn ingest(&mut self, event: TransportEvent) {
        match event {
            TransportEvent::Connected {
                generation,
                requested_at_ms,
                connected_at_ms,
                info,
            } => {
                if !self.accepts_events(&info.device.id, generation)
                    || !self.sensors.connected(generation, &info, connected_at_ms)
                {
                    return;
                }
                if let Some(recording) = &self.recording {
                    for protocol in &info.measurement_protocols {
                        recording.note(SourceInput::Connected {
                            source: SourceId {
                                device_id: info.device.id.clone(),
                                channel: protocol.channel(),
                            },
                            generation,
                            at_ms: requested_at_ms,
                        });
                    }
                }
                if self.primary_device.as_deref() == Some(&info.device.id) {
                    let core_generation = self.core.snapshot().generation;
                    if self
                        .core
                        .connected(core_generation, crate::compatibility::layout(&info))
                    {
                        self.info = Some(*info);
                        self.error = None;
                    }
                }
            }
            TransportEvent::Notification {
                device_id,
                generation,
                received_at_ms,
                bytes,
            } => {
                if !self.accepts_events(&device_id, generation)
                    || self.primary_device.as_deref() != Some(&device_id)
                    || !self.sensors.matches(&device_id, generation)
                {
                    return;
                }
                if let training_core::ftms::RecordOutcome::Complete(record) =
                    self.core
                        .receive(self.core.snapshot().generation, received_at_ms, &bytes)
                {
                    self.sensors
                        .ftms_record(&device_id, generation, received_at_ms, record);
                    if let Some(recording) = &self.recording {
                        recording.note(SourceInput::Data {
                            source: SourceId {
                                device_id: device_id.clone(),
                                channel: SourceChannel::Ftms,
                            },
                            generation,
                            at_ms: received_at_ms,
                            measurement: Measurement::Ftms(record),
                        });
                    }
                }
            }
            TransportEvent::SensorNotification {
                device_id,
                generation,
                protocol,
                received_at_ms,
                bytes,
            } => {
                if self.accepts_events(&device_id, generation)
                    && let Some(measurement) = self.sensors.receive(
                        &device_id,
                        generation,
                        protocol,
                        received_at_ms,
                        &bytes,
                    )
                    && let Some(recording) = &self.recording
                {
                    recording.note(SourceInput::Data {
                        source: SourceId {
                            device_id: device_id.clone(),
                            channel: protocol.channel(),
                        },
                        generation,
                        at_ms: received_at_ms,
                        measurement: measurement.value,
                    });
                }
            }
            TransportEvent::Control {
                device_id,
                generation,
                event,
            } => {
                if self.primary_device.as_deref() == Some(&device_id)
                    && self.accepts_events(&device_id, generation)
                    && self.sensors.matches(&device_id, generation)
                    && event.generation() == self.core.snapshot().generation
                    && let Some(recording) = &self.recording
                {
                    if matches!(
                        event,
                        training_desktop::control_io::ControlEvent::Ready { .. }
                    ) {
                        recording.note_control_connection(event, self.connect_control);
                    } else {
                        recording.note_control(event);
                    }
                } else if let training_desktop::control_io::ControlEvent::Ready { writer, .. } =
                    event
                {
                    writer.retire();
                }
            }
            TransportEvent::DiagnosticNotification { .. } => {}
            TransportEvent::Disconnected {
                device_id,
                generation,
                error,
            } => {
                let disconnected = self.sensors.disconnect(&device_id, generation, error);
                if disconnected && let Some(recording) = &self.recording {
                    if self.primary_device.as_deref() == Some(&device_id) {
                        recording.revoke_control(self.core.snapshot().generation);
                    }
                    recording.note(SourceInput::Disconnected {
                        device_id: device_id.clone(),
                        generation,
                        at_ms: recording.origin.elapsed_ms(),
                    });
                }
                if disconnected && self.primary_device.as_deref() == Some(&device_id) {
                    self.core.disconnected(self.core.snapshot().generation);
                    if self.info.take().is_some() {
                        self.connect_control = ConnectControl::AfterLoss;
                    }
                    self.error = error.map(Into::into);
                }
            }
        }
    }

    fn publish(&mut self) {
        let Some(watcher) = &self.watcher else {
            return;
        };
        // At most one unacknowledged snapshot. Core ingest/ticks never wait for JS.
        if watcher.pending.is_some() {
            return;
        }
        let Some(sequence) = self.sequence.checked_add(1) else {
            self.watcher = None;
            return;
        };
        self.sequence = sequence;
        let mut snapshot = SnapshotDto::project(
            &self.core.snapshot(),
            sequence,
            self.info.as_ref(),
            self.error.as_ref(),
        );
        if matches!(snapshot.freshness, crate::dto::FreshnessDto::Fresh)
            && let Some(sample) = self.core.snapshot().power
            && let Some(probe) = &mut self.latency
        {
            snapshot.latency_probe = probe.offer(&snapshot.sequence, sample.received_at_ms);
        }
        snapshot.recording = self.recording.as_ref().map(|r| r.status());
        snapshot.workout = self.recording.as_ref().and_then(|r| r.workout_status());
        snapshot.sensors = self.sensors.statuses();
        for sensor in &mut snapshot.sensors {
            sensor.reconnect_notice = self.reconnect_notice(&sensor.device_id);
        }
        #[cfg(any(mobile, test))]
        {
            snapshot.foreground_recovery = self
                .foreground_revision()
                .map(|revision| revision.to_string());
        }
        snapshot.trainer_control = self
            .recording
            .as_ref()
            .and_then(|r| r.control_state())
            .map(manual_control::TrainerControl::project);
        if let Some(control) = &mut snapshot.trainer_control
            && self
                .info
                .as_ref()
                .is_some_and(|info| info.control_setup_failed)
        {
            control.control_failed = true;
            control.message = self.info.as_ref().and_then(|info| info.feature_error.clone()).unwrap_or_else(|| "Trainer data is connected, but control setup failed. Disconnect the trainer and reconnect to retry.".into());
        }
        if snapshot.error.is_none()
            && let Some(generation) = self
                .recording
                .as_ref()
                .and_then(|service| service.unconfirmed_stop_generation())
            && Some(generation) != self.warned_disconnect_generation
        {
            snapshot.error = Some(AppError::new(
                ErrorCode::TrainerControl,
                crate::recording_service::STOP_UNCONFIRMED,
            ));
        }
        if snapshot.error.is_none() {
            snapshot.error = snapshot
                .recording
                .as_ref()
                .filter(|r| {
                    !(r.storage == "unavailable"
                        && matches!(
                            r.error_kind,
                            Some(crate::recording_service::RecordingErrorKind::Storage)
                        ))
                })
                .and_then(|r| Some(AppError::new(r.error_kind?.into(), r.error.as_ref()?)))
                .or_else(|| self.recording_error.clone());
        }
        let watcher = self.watcher.as_mut().expect("watcher checked above");
        watcher.pending = Some(snapshot.sequence.clone());
        if watcher.channel.send(snapshot).is_err() {
            self.watcher = None;
        }
    }

    fn acknowledge(&mut self, id: &str, sequence: &str) {
        if let Some(watcher) = &mut self.watcher
            && watcher.id == id
            && watcher.pending.as_deref() == Some(sequence)
        {
            watcher.pending = None;
        }
    }
}

enum Transport {
    Native(Box<BleTransport>),
    Simulated(crate::simulator::Simulator),
}
impl Transport {
    async fn scan(&mut self) -> Result<Vec<DeviceSummary>, crate::ble::BleError> {
        match self {
            Self::Native(transport) => transport.scan().await,
            Self::Simulated(_) => Ok(vec![
                crate::simulator::info().device,
                crate::simulator::sensor_info().device,
                crate::simulator::wheel_info(false).device,
                crate::simulator::wheel_info(true).device,
            ]),
        }
    }
    /// `primary` (FTMS required) only applies to native Bluetooth.
    async fn connect(
        &mut self,
        id: &str,
        generation: u64,
        origin: ElapsedClock,
        events: mpsc::Sender<TransportEvent>,
        primary: bool,
        control_setup: Option<crate::ble::ControlSetup>,
    ) -> Result<ConnectionInfo, crate::ble::BleError> {
        match self {
            Self::Native(transport) => {
                transport
                    .connect(id, generation, origin, events, primary, control_setup)
                    .await
            }
            Self::Simulated(transport) => {
                transport
                    .connect(id, generation, origin, events, control_setup)
                    .await
            }
        }
    }
    async fn disconnect_device(&mut self, id: &str) -> Result<(), crate::ble::BleError> {
        match self {
            Self::Native(transport) => transport.disconnect_device(id).await,
            Self::Simulated(transport) => {
                transport.disconnect_device(id);
                Ok(())
            }
        }
    }
    async fn disconnect(&mut self) -> Result<(), crate::ble::BleError> {
        match self {
            Self::Native(transport) => transport.disconnect().await,
            Self::Simulated(transport) => {
                #[cfg(test)]
                if let Some(rejected) = transport.reject_disconnect {
                    for id in transport.tasks.keys().cloned().collect::<Vec<_>>() {
                        if id != rejected {
                            transport.disconnect_device(&id);
                        }
                    }
                    return Err(crate::ble::BleError::Transport);
                }
                transport.disconnect();
                Ok(())
            }
        }
    }
}

pub mod history;
pub mod recording;
pub mod remote;
pub mod strava;

pub struct SessionRuntime {
    pub state: Mutex<SessionState>,
    transport: AsyncMutex<Option<Transport>>,
    pub events: mpsc::Sender<TransportEvent>,
    pub origin: ElapsedClock,
    pub strava: OnceLock<Arc<strava::StravaSync>>,
    pub app_data_dir: OnceLock<std::path::PathBuf>,
    simulated: bool,
    #[cfg(any(mobile, test))]
    local_bluetooth_blocked: std::sync::atomic::AtomicBool,
    #[cfg(mobile)]
    local_ride_start: AsyncMutex<()>,
}

impl SessionRuntime {
    pub fn new(simulated: bool) -> Arc<Self> {
        let (events, mut incoming) = mpsc::channel(64);
        let runtime = Arc::new(Self {
            state: Mutex::new(SessionState::default()),
            transport: AsyncMutex::new(None),
            events,
            origin: ElapsedClock::now(),
            strava: OnceLock::new(),
            app_data_dir: OnceLock::new(),
            simulated,
            #[cfg(any(mobile, test))]
            local_bluetooth_blocked: std::sync::atomic::AtomicBool::new(cfg!(mobile)),
            #[cfg(mobile)]
            local_ride_start: AsyncMutex::new(()),
        });
        let weak = Arc::downgrade(&runtime);
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            loop {
                let event =
                    tokio::select! { event = incoming.recv() => event, _ = tick.tick() => None };
                let Some(runtime) = weak.upgrade() else { break };
                let service = {
                    let Ok(mut state) = runtime.state.lock() else {
                        break;
                    };
                    if let Some(event) = event {
                        if let Some((id, generation)) =
                            state.retry_after_loss(&event, runtime.origin)
                        {
                            let owner = runtime.clone();
                            tauri::async_runtime::spawn(async move {
                                owner.retry_lost_link(id, generation).await;
                            });
                        }
                        state.ingest(event);
                    } else {
                        state.retain_awake_retries();
                        state.core.tick(runtime.origin.elapsed_ms());
                        state.publish();
                    }
                    state.recording.clone()
                };
                if let Some(service) = service
                    && let Some(generation) = service.reacquire_generation()
                {
                    let _ = service
                        .trainer_command(
                            generation,
                            training_core::ftms::procedure::Command::Acquire,
                        )
                        .await;
                }
            }
        });
        runtime
    }

    pub async fn initialize_recording(&self, directory: std::path::PathBuf) {
        let path = directory.join("activities.sqlite");
        let service = RecordingService::open(path.clone(), self.origin)
            .await
            .unwrap_or_else(|e| {
                RecordingService::without_storage(
                    path,
                    self.origin,
                    format!("Local recording storage unavailable: {e:?}"),
                )
            });
        if let Ok(mut state) = self.lock() {
            for input in state.sensors.recording_inputs(self.origin.elapsed_ms()) {
                service.note(input);
            }
            state.recording = Some(service);
            state.publish();
        }
    }
    pub async fn finish_for_exit(&self) -> Result<(), ExitError> {
        let service = {
            let mut state = self.lock().map_err(|_| ExitError::Both)?;
            state.foreground.cancel(None);
            state.recording.clone()
        };
        let Some(service) = service else {
            return Ok(());
        };
        let generation = service.begin_exit();
        if self.finish_recording().await.is_err() {
            return Err(
                if service.control_snapshot().is_some_and(|s| !s.stop_required) {
                    ExitError::Recording
                } else {
                    ExitError::Both
                },
            );
        }
        let generation = generation.map_err(|_| ExitError::Control)?;
        service
            .await_control_stop(generation)
            .await
            .map_err(|_| ExitError::Control)?;
        service
            .reset_before_disconnect(generation)
            .await
            .map_err(|_| ExitError::Reset)?;
        service
            .await_control_history()
            .await
            .map_err(|_| ExitError::Recording)
    }

    pub fn cancel_exit(&self) {
        if let Ok(state) = self.lock()
            && let Some(service) = &state.recording
        {
            service.cancel_exit();
        }
    }

    pub fn measure_latency(&self, path: std::path::PathBuf) -> std::io::Result<()> {
        self.state
            .lock()
            .map_err(|_| std::io::Error::other("session unavailable"))?
            .latency = Some(crate::latency::LatencyProbe::new(path)?);
        Ok(())
    }

    fn lock(&self) -> Result<MutexGuard<'_, SessionState>, AppError> {
        self.state.lock().map_err(|_| AppError::internal())
    }
    pub(super) fn service(&self) -> Result<Option<Arc<RecordingService>>, AppError> {
        Ok(self.lock()?.recording.clone())
    }
    fn store(&self) -> Result<Option<Arc<training_desktop::storage::ActivityStore>>, AppError> {
        Ok(self
            .lock()?
            .recording
            .as_ref()
            .and_then(|r| r.store.as_ref().cloned()))
    }

    #[cfg(mobile)]
    pub(crate) async fn admit_local_ride(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, AppError> {
        // A ride start and switching to the remote must observe each other's completed state.
        let guard = self.local_ride_start.lock().await;
        if self
            .local_bluetooth_blocked
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Leave remote mode to start a ride on this phone.",
            ));
        }
        Ok(guard)
    }

    #[cfg(any(mobile, test))]
    pub(crate) fn block_local_bluetooth(&self, blocked: bool) {
        self.local_bluetooth_blocked
            .store(blocked, std::sync::atomic::Ordering::SeqCst);
    }

    async fn transport(&self) -> Result<tokio::sync::MappedMutexGuard<'_, Transport>, AppError> {
        let mut guard = self.transport.lock().await;
        #[cfg(any(mobile, test))]
        if self
            .local_bluetooth_blocked
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Leave remote mode to use Bluetooth on this phone.",
            ));
        }
        if guard.is_none() {
            *guard = Some(if self.simulated {
                Transport::Simulated(crate::simulator::Simulator::default())
            } else {
                let directory = self.app_data_dir.get().ok_or_else(AppError::internal)?;
                Transport::Native(Box::new(BleTransport::new(directory).await?))
            });
        }
        Ok(tokio::sync::MutexGuard::map(guard, |transport| {
            transport.as_mut().expect("initialized above")
        }))
    }

    pub async fn scan(&self) -> Result<Vec<DeviceSummary>, AppError> {
        self.transport().await?.scan().await.map_err(AppError::from)
    }

    #[cfg(all(debug_assertions, desktop))]
    async fn simulate_trainer_loss(&self, allow_return: bool) -> Result<(), AppError> {
        let mut transport = self.transport.lock().await;
        match transport.as_mut() {
            Some(Transport::Simulated(simulator)) => {
                simulator
                    .drop_trainer(allow_return, self.origin, &self.events)
                    .await?;
                Ok(())
            }
            _ if self.simulated => Err(AppError::new(
                ErrorCode::Cancelled,
                "Connect the simulated trainer first.",
            )),
            _ => Err(AppError::new(
                ErrorCode::Cancelled,
                "Trainer loss simulation requires --simulate.",
            )),
        }
    }

    pub async fn connect(
        &self,
        id: &str,
        starting_power_watts: Option<i16>,
    ) -> Result<ConnectionInfo, AppError> {
        {
            let mut state = self.lock()?;
            let primary = state.primary_device.clone();
            if let Some(primary) = &primary {
                state.foreground.cancel(Some(primary));
            }
            state.foreground.cancel(Some(id));
        }
        self.connect_trainer(id, starting_power_watts, None).await
    }

    async fn connect_trainer(
        &self,
        id: &str,
        starting_power_watts: Option<i16>,
        mut recovery: Option<RecoveryLink>,
    ) -> Result<ConnectionInfo, AppError> {
        if starting_power_watts.is_some_and(|watts| !(1..=2000).contains(&watts)) {
            return Err(AppError::new(
                ErrorCode::TrainerControl,
                "Starting power must be between 1 and 2000 W.",
            ));
        }
        let mut transport = self.transport().await?;
        self.reset_and_revoke_control(None, recovery.map(|link| (id, link)))
            .await?;
        let (old, after_loss) = {
            let state = self.lock()?;
            state.check_recovery(id, recovery, None)?;
            (
                state.primary_device.clone(),
                recovery.is_some()
                    || (state.primary_device.as_deref() == Some(id)
                        && matches!(state.connect_control, ConnectControl::AfterLoss)),
            )
        };
        if let Some(old) = old {
            #[cfg(target_os = "android")]
            if matches!(&*transport, Transport::Native(_)) {
                crate::android::check_bluetooth_permissions()?;
            }
            transport.disconnect_device(&old).await?;
            let mut state = self.lock()?;
            if recovery.is_none() {
                state.foreground.cancel(Some(&old));
            }
            if let Some(generation) = state.sensors.generation(&old) {
                state.ingest(TransportEvent::Disconnected {
                    device_id: old.clone(),
                    generation,
                    error: None,
                });
            }
        }
        let generation = {
            let mut state = self.lock()?;
            let now_ms = self.origin.elapsed_ms();
            state.check_recovery(id, recovery, None)?;
            let generation = state.begin_link(id, &mut recovery)?;
            state.primary_device = Some(id.to_owned());
            state
                .core
                .begin_connection(now_ms)
                .ok_or_else(AppError::internal)?;
            state.connect_control = if after_loss {
                ConnectControl::AfterLoss
            } else {
                ConnectControl::Automatic(starting_power_watts)
            };
            state.info = None;
            state.error = None;
            state.publish();
            generation
        };
        let control_setup = {
            let state = self.lock()?;
            state
                .recording
                .as_ref()
                .map(|recording| crate::ble::ControlSetup {
                    generation: state.core.snapshot().generation,
                    recording: recording.clone(),
                })
        };
        let result = transport
            .connect(
                id,
                generation,
                self.origin,
                self.events.clone(),
                true,
                control_setup,
            )
            .await
            .map_err(AppError::from);
        if let Some(link) = recovery {
            self.finish_recovery_link(&mut transport, id, link).await?;
        }
        let mut state = self.lock()?;
        if !state.sensors.matches(id, generation)
            || state.core.snapshot().connection
                == training_core::session::ConnectionState::Disconnected
        {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Connection request was cancelled.",
            ));
        }
        if let Err(error) = &result {
            let core_generation = state.core.snapshot().generation;
            state.core.disconnected(core_generation);
            let reason = match error.code {
                ErrorCode::Bluetooth(reason) => reason,
                _ => crate::ble::BleError::Transport,
            };
            state.sensors.disconnect(id, generation, Some(reason));
        }
        state.publish();
        result
    }

    pub async fn connect_sensor(&self, id: &str) -> Result<ConnectionInfo, AppError> {
        self.lock()?.foreground.cancel(Some(id));
        self.connect_additional_sensor(id, None).await
    }

    async fn connect_additional_sensor(
        &self,
        id: &str,
        mut recovery: Option<RecoveryLink>,
    ) -> Result<ConnectionInfo, AppError> {
        let mut transport = self.transport().await?;
        let generation = {
            let mut state = self.lock()?;
            if state.primary_device.as_deref() == Some(id) {
                return Err(crate::ble::BleError::Unsupported.into());
            }
            state.check_recovery(id, recovery, Some(self.origin.elapsed_ms()))?;
            state.begin_link(id, &mut recovery)?
        };
        let result = transport
            .connect(
                id,
                generation,
                self.origin,
                self.events.clone(),
                false,
                None,
            )
            .await;
        if let Some(link) = recovery {
            self.finish_recovery_link(&mut transport, id, link).await?;
        }
        let mut state = self.lock()?;
        if !state.sensors.matches(id, generation) {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Connection request was cancelled.",
            ));
        }
        if let Err(error) = result {
            state.sensors.disconnect(id, generation, Some(error));
        }
        result.map_err(Into::into)
    }
    async fn reset_and_revoke_control(
        &self,
        device_id: Option<&str>,
        recovery: Option<(&str, RecoveryLink)>,
    ) -> Result<Option<u64>, AppError> {
        let (service, generation, connection) = {
            let state = self.lock()?;
            if let Some((id, link)) = recovery {
                state.check_recovery(id, Some(link), Some(self.origin.elapsed_ms()))?;
            }
            let connection = device_id.and_then(|id| state.sensors.generation(id));
            if device_id.is_some() && device_id != state.primary_device.as_deref() {
                return Ok(connection);
            }
            let Some(service) = &state.recording else {
                return Ok(connection);
            };
            if device_id.is_some() && service.status().state == "recording" {
                return Err(AppError::new(
                    ErrorCode::TrainerControl,
                    "Pause the ride to disconnect the trainer.",
                ));
            }
            (
                service.clone(),
                state.core.snapshot().generation,
                connection,
            )
        };
        let reset_unconfirmed = service.reset_before_disconnect(generation).await.is_err();
        let state = self.lock()?;
        if let Some((id, link)) = recovery {
            state.check_recovery(id, Some(link), None)?;
        }
        if state.core.snapshot().generation == generation {
            if reset_unconfirmed {
                service.mark_stop_unconfirmed(generation);
            }
            service.revoke_control(generation);
        } else if device_id.is_some() {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Disconnection request was cancelled.",
            ));
        }
        Ok(connection)
    }

    pub async fn disconnect_sensor(&self, id: &str) -> Result<Option<String>, AppError> {
        self.lock()?.foreground.cancel(Some(id));
        let connection = self.reset_and_revoke_control(Some(id), None).await?;
        let mut transport = self.transport().await?;
        let warning = {
            let mut state = self.lock()?;
            if state.sensors.generation(id) != connection {
                return Err(AppError::new(
                    ErrorCode::Cancelled,
                    "Disconnection request was cancelled.",
                ));
            }
            state.foreground.cancel(Some(id));
            let generation = state.core.snapshot().generation;
            let warn = state.primary_device.as_deref() == Some(id)
                && state.warned_disconnect_generation != Some(generation)
                && state
                    .recording
                    .as_ref()
                    .and_then(|s| s.unconfirmed_stop_generation())
                    == Some(generation);
            if warn {
                state.warned_disconnect_generation = Some(generation);
            }
            if let Some(generation) = state.sensors.generation(id) {
                state.ingest(TransportEvent::Disconnected {
                    device_id: id.into(),
                    generation,
                    error: None,
                });
            }
            if state.primary_device.as_deref() == Some(id) {
                let generation = state.core.snapshot().generation;
                state.core.disconnected(generation);
                state.primary_device = None;
                state.info = None;
                state.error = None;
                state.publish();
            }
            warn.then(|| crate::recording_service::STOP_UNCONFIRMED.to_string())
        };
        transport.disconnect_device(id).await?;
        if self.service()?.is_some() {
            self.recording_action(Action::ForgetSourceDevice(id.to_owned()))
                .await?;
        }
        Ok(warning)
    }
    pub async fn disconnect(&self) -> Result<(), AppError> {
        self.lock()?.foreground.cancel(None);
        self.reset_and_revoke_control(None, None).await?;
        self.disconnect_after_reset().await
    }

    pub async fn disconnect_after_reset(&self) -> Result<(), AppError> {
        self.lock()?.foreground.cancel(None);
        let mut transport = self.transport.lock().await;
        let result = if let Some(transport) = transport.as_mut() {
            transport.disconnect().await.map_err(AppError::from)
        } else {
            Ok(())
        };
        // A bulk disconnect can close some links and leave others open.
        let still_connected = |id: &str| match transport.as_ref() {
            Some(Transport::Native(transport)) => transport.has_active_connection(id),
            #[cfg(test)]
            Some(Transport::Simulated(transport)) => transport.tasks.contains_key(id),
            _ => false,
        };
        let mut state = self.lock()?;
        for status in state.sensors.statuses() {
            if !still_connected(&status.device_id)
                && let Some(generation) = state.sensors.generation(&status.device_id)
            {
                state.ingest(TransportEvent::Disconnected {
                    device_id: status.device_id,
                    generation,
                    error: None,
                });
            }
        }
        if !state.primary_device.as_deref().is_some_and(still_connected) {
            let generation = state.core.snapshot().generation;
            state.core.disconnected(generation);
            state.primary_device = None;
            state.info = None;
        }
        state.error = result.as_ref().err().cloned();
        state.publish();
        result
    }
}

#[tauri::command]
pub async fn scan_devices(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<Vec<DeviceSummary>, AppError> {
    runtime.scan().await
}
#[cfg(all(debug_assertions, desktop))]
#[tauri::command]
pub async fn simulate_trainer_loss(
    allow_return: bool,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<(), AppError> {
    runtime.simulate_trainer_loss(allow_return).await
}
#[tauri::command]
pub async fn connect_device(
    device_id: String,
    starting_power_watts: Option<i16>,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<ConnectionInfo, AppError> {
    runtime.connect(&device_id, starting_power_watts).await
}
#[tauri::command]
pub fn watch_session(
    subscription_id: String,
    on_snapshot: Channel<SnapshotDto>,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<(), AppError> {
    if subscription_id.is_empty() || subscription_id.len() > 64 {
        return Err(AppError::internal());
    }
    let mut state = runtime.lock()?;
    if let Some(probe) = &mut state.latency {
        probe.clear_pending();
    }
    state.watcher = Some(Watcher {
        id: subscription_id,
        channel: on_snapshot,
        pending: None,
    });
    state.publish();
    Ok(())
}
#[tauri::command]
pub fn unwatch_session(
    subscription_id: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<(), AppError> {
    let mut state = runtime.lock()?;
    if state
        .watcher
        .as_ref()
        .is_some_and(|watcher| watcher.id == subscription_id)
    {
        state.watcher = None;
        if let Some(probe) = &mut state.latency {
            probe.clear_pending();
        }
    }
    Ok(())
}
#[tauri::command]
pub fn acknowledge_snapshot(
    subscription_id: String,
    sequence: String,
    presented: Option<bool>,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<(), AppError> {
    let mut state = runtime.lock()?;
    if presented == Some(true) {
        if state
            .watcher
            .as_ref()
            .is_some_and(|watcher| watcher.id == subscription_id)
            && let Some(probe) = &mut state.latency
        {
            probe
                .presented(&sequence, runtime.origin.elapsed_ms())
                .map_err(|_| AppError::internal())?;
        }
    } else {
        state.acknowledge(&subscription_id, &sequence);
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[tauri::command]
pub async fn connect_sensor(
    device_id: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<ConnectionInfo, AppError> {
    runtime.connect_sensor(&device_id).await
}
#[tauri::command]
pub async fn disconnect_sensor(
    device_id: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<Option<String>, AppError> {
    runtime.disconnect_sensor(&device_id).await
}

#[cfg(test)]
mod sensor_runtime_tests;

#[cfg(test)]
mod disconnect_scope_tests;

pub(crate) fn utc_ms() -> Result<i64, AppError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .ok_or_else(AppError::internal)
}
#[cfg(test)]
mod recording_runtime_tests;

#[tauri::command]
pub async fn set_metric_source(
    metric: crate::sensors::SensorRole,
    device_id: Option<String>,
    protocol: Option<crate::sensors::MeasurementProtocol>,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    use crate::sensors::SensorRole;
    use training_core::sources::Metric;
    let metric = match metric {
        SensorRole::Power => Metric::Power,
        SensorRole::HeartRate => Metric::HeartRate,
        SensorRole::Cadence => Metric::Cadence,
        SensorRole::Speed => Metric::Speed,
        SensorRole::Distance => Metric::Distance,
    };
    let source = match (device_id, protocol) {
        (None, None) => None,
        (Some(device_id), Some(protocol)) => Some(SourceId {
            device_id,
            channel: protocol.channel(),
        }),
        _ => {
            return Err(AppError::new(
                ErrorCode::Protocol,
                "Choose a complete source or Automatic.",
            ));
        }
    };
    runtime
        .recording_action(Action::Preference { metric, source })
        .await
}

mod export_picker;
mod picked_file;
pub mod storage_transfer;

pub mod diagnostics;

pub mod wheel_settings;

#[cfg(test)]
mod control_tests;

pub mod manual_control;

pub mod athlete_settings;
pub mod dashboard_sections;

pub mod workout_execution;
pub mod workout_files;
pub mod workouts;

pub mod control_history;

#[cfg(test)]
mod remote_mode_tests;
