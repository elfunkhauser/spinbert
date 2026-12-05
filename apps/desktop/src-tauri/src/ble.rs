#[cfg(debug_assertions)]
pub mod input_inspection;

pub mod input;

use crate::sensors::{MeasurementProtocol, PROTOCOLS};
use btleplug::{
    api::{
        Central, CentralEvent, CentralState, CharPropFlags, Characteristic, Manager as _,
        Peripheral as _, ScanFilter, Service, bleuuid::uuid_from_u16,
    },
    platform::{Adapter, Manager, Peripheral},
};
use futures::{FutureExt, StreamExt};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt, fs,
    future::Future,
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use training_core::ftms::control::Features;
use training_desktop::{
    ElapsedClock,
    control_io::{ControlEvent, ControlWriter},
};

pub struct ControlSetup {
    pub generation: u64,
    pub recording: std::sync::Arc<training_desktop::recording_service::RecordingService>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum BleError {
    PermissionDenied,
    #[cfg(any(target_os = "android", test))]
    LocationPermissionDenied,
    AdapterOff,
    Unavailable,
    Timeout,
    DeviceNotFound,
    DeviceLimitReached,
    Unsupported,
    DuplicateControlCharacteristic,
    Transport,
    Overflow,
    IdentityStorage,
}

impl fmt::Display for BleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PermissionDenied => "Allow Bluetooth access in system settings, then retry.",
            #[cfg(any(target_os = "android", test))]
            Self::LocationPermissionDenied => {
                "Allow Location for Spinbert in system settings and turn on Location, then retry."
            }
            Self::AdapterOff => "Turn Bluetooth on, then retry.",
            Self::Unavailable => {
                "No ready Bluetooth adapter is available. Retry after checking Bluetooth settings."
            }
            Self::Timeout => "The Bluetooth operation timed out. Disconnect and retry.",
            Self::DeviceNotFound => "The selected device is no longer available. Scan again.",
            Self::DeviceLimitReached => "Bluetooth device limit reached. Spinbert supports 8 active devices and 128 distinct device IDs per app session.",
            Self::Unsupported => {
                "The selected device has no supported measurement notification path."
            }
            Self::DuplicateControlCharacteristic => "Trainer control unavailable. Android found duplicate FTMS control characteristics. Measurements can continue.",
            Self::Transport => "Bluetooth communication failed. Disconnect and retry.",
            Self::Overflow => "Measurements were lost. Reconnect the affected device to recover.",
            Self::IdentityStorage => {
                "Spinbert could not load or save Bluetooth device identity in app data."
            }
        })
    }
}
impl std::error::Error for BleError {}
impl From<btleplug::Error> for BleError {
    fn from(error: btleplug::Error) -> Self {
        match error {
            btleplug::Error::RuntimeError(message)
                if message == "Duplicate FTMS control characteristic" =>
            {
                Self::DuplicateControlCharacteristic
            }
            btleplug::Error::PermissionDenied => Self::PermissionDenied,
            btleplug::Error::NoAdapterAvailable => Self::Unavailable,
            btleplug::Error::DeviceNotFound => Self::DeviceNotFound,
            btleplug::Error::TimedOut(_) => Self::Timeout,
            btleplug::Error::NotSupported(_) | btleplug::Error::NoSuchCharacteristic => {
                Self::Unsupported
            }
            _ => Self::Transport,
        }
    }
}

async fn operation<T>(future: impl Future<Output = btleplug::Result<T>>) -> Result<T, BleError> {
    tokio::time::timeout(
        Duration::from_secs(15),
        std::panic::AssertUnwindSafe(future).catch_unwind(),
    )
    .await
    .map_err(|_| BleError::Timeout)?
    .map_err(|_| BleError::Transport)?
    .map_err(Into::into)
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    pub rssi: Option<i16>,
    pub simulated: bool,
    // Keep the actual advertisement separate from OS connected-service retrieval.
    #[serde(skip)]
    #[ts(skip)]
    pub advertised_services: Vec<String>,
    // Discovery hints only; connection still verifies discovered services.
    pub advertised_protocols: Vec<MeasurementProtocol>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct CharacteristicSummary {
    pub service: String,
    pub characteristic: String,
    pub properties: String,
}

#[derive(Debug, Clone, Default)]
pub struct DeviceIdentifiers {
    pub serial: Option<String>,
    pub system_id: Option<String>,
    pub address: Option<String>,
    pub peripheral_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub device: DeviceSummary,
    #[serde(skip)]
    #[ts(skip)]
    pub control_setup_failed: bool,
    pub power_supported: Option<bool>,
    pub feature_bytes: Option<Vec<u8>>,
    pub feature_error: Option<String>,
    pub firmware: Option<String>,
    pub model: Option<String>,
    pub manufacturer: Option<String>,
    // Local device-details projection only; inspection exports omit the serial.
    #[serde(skip_serializing)]
    #[ts(skip)]
    pub serial_number: Option<DeviceIdentifiers>,
    pub supported_power_range_bytes: Option<Vec<u8>>,
    pub supported_inclination_range_bytes: Option<Vec<u8>>,
    pub supported_resistance_range_bytes: Option<Vec<u8>>,
    pub characteristics: Vec<CharacteristicSummary>,
    pub measurement_protocols: Vec<MeasurementProtocol>,
}

impl ConnectionInfo {
    pub(crate) fn control_capabilities(
        &self,
    ) -> Option<training_core::ftms::procedure::Capabilities> {
        let features = Features::decode(self.feature_bytes.as_deref()?).ok()?;
        use training_core::ftms::{
            control::{InclinationRange, PowerRange},
            procedure::Capabilities,
            targets::{ResistanceLimits, SimulationLimits},
        };
        let inclination_range = self
            .supported_inclination_range_bytes
            .as_deref()
            .and_then(|b| InclinationRange::decode(b).ok())
            .filter(|r| {
                r.minimum_tenths_percent >= -250
                    && r.maximum_tenths_percent <= 250
                    && r.contains(0)
                    && r.contains(r.maximum_tenths_percent)
            });
        let resistance_limits = self
            .supported_resistance_range_bytes
            .as_deref()
            .filter(|_| features.targets_resistance())
            .and_then(ResistanceLimits::from_supported_range);
        let simulation_limits = if !features.simulates_indoor_bike() {
            None
        } else if self.supported_inclination_range_bytes.is_some() {
            inclination_range.map(|range| SimulationLimits {
                minimum_grade_hundredths_percent: range.minimum_tenths_percent * 10,
                maximum_grade_hundredths_percent: range.maximum_tenths_percent * 10,
            })
        } else if features.targets_inclination() {
            None
        } else {
            Some(SimulationLimits {
                minimum_grade_hundredths_percent: -1000,
                maximum_grade_hundredths_percent: 1000,
            })
        };
        Some(Capabilities {
            features,
            power_range: self
                .supported_power_range_bytes
                .as_deref()
                .filter(|_| features.targets_power())
                .and_then(|b| PowerRange::decode(b).ok())
                .filter(|r| r.contains(r.maximum_watts)),
            inclination_range: inclination_range.filter(|_| features.targets_inclination()),
            resistance_limits,
            simulation_limits,
        })
    }
}

#[derive(Debug, Clone)]
pub enum TransportEvent {
    Connected {
        generation: u64,
        requested_at_ms: u64,
        connected_at_ms: u64,
        info: Box<ConnectionInfo>,
    },
    Notification {
        device_id: String,
        generation: u64,
        received_at_ms: u64,
        bytes: Vec<u8>,
    },
    SensorNotification {
        device_id: String,
        generation: u64,
        protocol: MeasurementProtocol,
        received_at_ms: u64,
        bytes: Vec<u8>,
    },
    DiagnosticNotification {
        generation: u64,
        received_at_ms: u64,
        bytes: Vec<u8>,
    },
    Control {
        device_id: String,
        generation: u64,
        event: ControlEvent,
    },
    Disconnected {
        device_id: String,
        generation: u64,
        error: Option<BleError>,
    },
}

// Sensor callbacks cannot grow an upstream queue by waiting for a slow consumer.
// On overload, end this generation explicitly rather than silently losing a frame.
pub async fn forward_event(events: &mpsc::Sender<TransportEvent>, event: TransportEvent) -> bool {
    forward_with_control(events, event, None).await
}
pub(crate) async fn forward_with_control(
    events: &mpsc::Sender<TransportEvent>,
    event: TransportEvent,
    control: Option<&ControlWriter>,
) -> bool {
    let terminal = matches!(event, TransportEvent::Disconnected { .. });
    if terminal && let Some(control) = control {
        control.retire();
    }
    let sent = events.try_send(event);
    if sent.is_err()
        && let Some(control) = control
    {
        control.retire();
    }
    match sent {
        Ok(()) => !terminal,
        Err(mpsc::error::TrySendError::Full(TransportEvent::Notification {
            device_id,
            generation,
            ..
        }))
        | Err(mpsc::error::TrySendError::Full(TransportEvent::SensorNotification {
            device_id,
            generation,
            ..
        }))
        | Err(mpsc::error::TrySendError::Full(TransportEvent::Control {
            device_id,
            generation,
            ..
        })) => {
            let _ = events
                .send(TransportEvent::Disconnected {
                    device_id,
                    generation,
                    error: Some(BleError::Overflow),
                })
                .await;
            false
        }
        Err(mpsc::error::TrySendError::Full(event)) => {
            events.send(event).await.is_ok() && !terminal
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

struct ActiveConnection {
    peripheral: Peripheral,
    control: Option<ControlWriter>,
    characteristics: Vec<Characteristic>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

pub struct BleTransport {
    adapter: Adapter,
    devices: HashMap<String, (DeviceSummary, Peripheral)>,
    install_salt: [u8; 32],
    discovered_handles: HashSet<String>,
    active: HashMap<String, ActiveConnection>,
    pub inspect_power: bool,
    input_live: Option<(
        String,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        tauri::ipc::Channel<input::InputEvent>,
    )>,
}

fn load_install_salt(directory: &Path) -> Result<[u8; 32], BleError> {
    fs::create_dir_all(directory).map_err(|_| BleError::IdentityStorage)?;
    let path = directory.join("ble-salt.bin");
    // Serialize salt creation and repair across app processes.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| BleError::IdentityStorage)?;
    lock.lock().map_err(|_| BleError::IdentityStorage)?;
    match fs::read(&path) {
        Ok(bytes) => {
            if let Ok(salt) = bytes.try_into() {
                return Ok(salt);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(BleError::IdentityStorage),
    }
    let mut salt = [0; 32];
    getrandom::fill(&mut salt).map_err(|_| BleError::IdentityStorage)?;
    training_desktop::file_export::write_atomic(&path, &salt, "bin")
        .map_err(|_| BleError::IdentityStorage)?;
    Ok(salt)
}

fn device_id(install_salt: &[u8; 32], peripheral_id: &str) -> String {
    let digest = Sha256::new()
        .chain_update(install_salt)
        .chain_update(peripheral_id)
        .finalize();
    let mut id = format!("ble-{digest:x}");
    id.truncate("ble-".len() + 16);
    id
}

async fn ready_adapter() -> Result<Adapter, BleError> {
    let manager = operation(Manager::new()).await?;
    let adapter = operation(manager.adapters())
        .await?
        .into_iter()
        .next()
        .ok_or(BleError::Unavailable)?;
    #[cfg(target_vendor = "apple")]
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match ensure_powered_on(&adapter).await {
                Err(BleError::Unavailable) => tokio::time::sleep(Duration::from_millis(100)).await,
                result => break result,
            }
        }
    })
    .await
    .map_err(|_| BleError::Unavailable)??;
    #[cfg(not(target_vendor = "apple"))]
    ensure_powered_on(&adapter).await?;
    Ok(adapter)
}

impl BleTransport {
    pub async fn new(directory: &Path) -> Result<Self, BleError> {
        let adapter = ready_adapter().await?;
        let install_salt = load_install_salt(directory)?;
        Ok(Self {
            adapter,
            devices: HashMap::new(),
            install_salt,
            discovered_handles: HashSet::new(),
            active: HashMap::new(),
            inspect_power: false,
            input_live: None,
        })
    }

    pub async fn scan(&mut self) -> Result<Vec<DeviceSummary>, BleError> {
        ensure_powered_on(&self.adapter).await?;
        #[cfg(target_os = "android")]
        crate::android::check_location_services()?;
        let mut advertisements = operation(self.adapter.events()).await?;
        operation(
            self.adapter.start_scan(ScanFilter {
                services: PROTOCOLS
                    .iter()
                    .map(|p| uuid_from_u16(p.uuids().0))
                    .collect(),
            }),
        )
        .await?;
        let observed = collect_advertisements(
            &self.adapter,
            &mut advertisements,
            Duration::from_secs(5),
            true,
        )
        .await?;
        #[allow(unused_mut)] // Populated by native connected-device CoreBluetooth retrieval.
        let mut peripherals: HashMap<_, _> = operation(self.adapter.peripherals())
            .await?
            .into_iter()
            .map(|peripheral| (peripheral.id(), peripheral))
            .collect();
        // A connected CoreBluetooth peripheral may no longer advertise. Retrieve by
        // service, never by cached identifier: an old identity is not availability.
        #[cfg(target_vendor = "apple")]
        let mut retrieved = HashMap::<_, Vec<MeasurementProtocol>>::new();
        #[cfg(target_vendor = "apple")]
        for protocol in PROTOCOLS {
            let connected = operation(self.adapter.retrieve_peripherals(
                btleplug::api::RetrievePeripheralsOptions {
                    identifiers: None,
                    services: Some(vec![uuid_from_u16(protocol.uuids().0)]),
                },
            ))
            .await?;
            for peripheral in connected {
                retrieved.entry(peripheral.id()).or_default().push(protocol);
                peripherals.insert(peripheral.id(), peripheral);
            }
        }
        let mut candidates = Vec::new();
        for peripheral in peripherals.into_values() {
            #[cfg(target_vendor = "apple")]
            let connected_protocols = retrieved.remove(&peripheral.id()).unwrap_or_default();
            #[cfg(not(target_vendor = "apple"))]
            let connected_protocols: Vec<MeasurementProtocol> = Vec::new();
            let advertised = observed.contains(&peripheral.id());
            if !advertised && connected_protocols.is_empty() {
                continue;
            }
            let Some(properties) = operation(peripheral.properties()).await? else {
                continue;
            };
            let advertised_protocols: Vec<_> = PROTOCOLS
                .into_iter()
                .filter(|p| {
                    (advertised && properties.services.contains(&uuid_from_u16(p.uuids().0)))
                        || connected_protocols.contains(p)
                })
                .collect();
            if advertised_protocols.is_empty() {
                continue;
            }
            let summary = DeviceSummary {
                simulated: false,
                advertised_protocols,
                advertised_services: properties
                    .services
                    .iter()
                    .filter(|_| advertised)
                    .map(ToString::to_string)
                    .collect(),
                id: device_id(&self.install_salt, &peripheral.id().to_string()),
                name: properties
                    .local_name
                    .unwrap_or_else(|| "Training sensor".into()),
                rssi: properties.rssi,
            };
            candidates.push((summary, peripheral));
            if candidates.len() == 128 {
                break;
            }
        }
        self.devices.retain(|id, _| self.active.contains_key(id));
        self.discovered_handles.clear();
        let mut found = Vec::new();
        for (summary, peripheral) in candidates {
            let id = summary.id.clone();
            if self.devices.len() >= 128 && !self.devices.contains_key(&id) {
                continue;
            }
            self.discovered_handles.insert(id.clone());
            self.devices.insert(id, (summary.clone(), peripheral));
            found.push(summary);
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        // Return fresh advertisements and native connected-service results, never cache alone.
        Ok(found)
    }

    pub async fn connect(
        &mut self,
        id: &str,
        generation: u64,
        origin: ElapsedClock,
        events: mpsc::Sender<TransportEvent>,
        require_ftms: bool,
        control_setup: Option<ControlSetup>,
    ) -> Result<ConnectionInfo, BleError> {
        #[cfg(target_os = "android")]
        ensure_powered_on(&self.adapter).await?;
        let requested_at_ms = origin.elapsed_ms();
        self.disconnect_device(id).await?;
        // Consume a discovered handle once. Disconnects/failed attempts require
        // rediscovery because CoreBluetooth invalidates the native peripheral entry.
        // A fresh scan recomputes the app IDs and can resolve a saved ID after restart.
        if !self.discovered_handles.remove(id) {
            let found = self.scan().await?;
            if !found.iter().any(|device| device.id == id) {
                return Err(BleError::DeviceNotFound);
            }
            self.discovered_handles.remove(id);
        }
        let (device, peripheral) = self
            .devices
            .get(id)
            .cloned()
            .ok_or(BleError::DeviceNotFound)?;
        // Register lifecycle stream before connect/discovery to avoid missing a link event.
        let mut lifecycle = operation(self.adapter.events()).await?;
        if let Err(error) = operation(peripheral.connect()).await {
            let _ = operation(peripheral.disconnect()).await;
            return Err(error);
        }
        let result = async {
            operation(peripheral.discover_services()).await?;
            let characteristics = unique_service_characteristics(peripheral.services());
            let mut subscriptions = measurement_subscriptions(&characteristics, require_ftms)?;
            let mut feature_bytes = None;
            let mut feature_error = None;
            let mut power_supported = None;
            if let Some(feature) = find_characteristic(&characteristics, 0x1826, 0x2acc, true) {
                match operation(peripheral.read(feature)).await {
                    Ok(bytes) => {
                        power_supported = Features::decode(&bytes).map(Features::measures_power).ok();
                        if power_supported.is_none() {
                            feature_error = Some("Invalid FTMS feature layout".into());
                        }
                        feature_bytes = Some(bytes);
                    },
                    Err(error) => feature_error = Some(error.to_string()),
                }
            } else if require_ftms { feature_error = Some("FTMS feature characteristic unavailable".into()); }
            let (mut firmware, mut model, mut manufacturer, mut serial_number) = (None, None, None, None);
            for (uuid, destination) in [(0x2a26, &mut firmware), (0x2a24, &mut model), (0x2a29, &mut manufacturer), (0x2a25, &mut serial_number)] {
                if let Some(c) = find_characteristic(&characteristics, 0x180a, uuid, true) {
                    *destination = operation(peripheral.read(c)).await.ok()
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .map(|text| text.trim_matches(char::from(0)).trim().to_owned())
                        .filter(|text| !text.is_empty());
                }
            }
            let (mut supported_power_range_bytes, mut supported_inclination_range_bytes, mut supported_resistance_range_bytes) = (None, None, None);
            for (uuid, destination) in [(0x2ad8, &mut supported_power_range_bytes), (0x2ad5, &mut supported_inclination_range_bytes), (0x2ad6, &mut supported_resistance_range_bytes)] {
                if characteristics.iter().any(|c| c.service_uuid == uuid_from_u16(0x1826) && c.uuid == uuid_from_u16(uuid)) {
                    // Preserve present-but-unreadable separately from an absent optional range.
                    *destination = Some(if let Some(c) = find_characteristic(&characteristics, 0x1826, uuid, true) {
                        operation(peripheral.read(c)).await.unwrap_or_default()
                    } else { Vec::new() });
                }
            }
            let system_id = if let Some(c) = find_characteristic(&characteristics, 0x180a, 0x2a23, true) {
                operation(peripheral.read(c)).await.ok().filter(|bytes| bytes.len() == 8)
                    .map(|bytes| bytes.iter().map(|byte| format!("{byte:02x}")).collect())
            } else { None };
            let serial_number = Some(DeviceIdentifiers { serial: serial_number, system_id,
                address: Some(peripheral.address().to_string()), peripheral_id: Some(peripheral.id().to_string()) });
            let mut info = ConnectionInfo {
                control_setup_failed: false,
                measurement_protocols: subscriptions.iter().filter_map(|c| find_protocol(&PROTOCOLS, c.service_uuid.as_u128(), c.uuid.as_u128())).collect(),
                device, power_supported, feature_bytes, feature_error, firmware, model, manufacturer, serial_number, supported_power_range_bytes, supported_inclination_range_bytes, supported_resistance_range_bytes,
                characteristics: characteristics.iter().map(|c| CharacteristicSummary { service: c.service_uuid.to_string(), characteristic: c.uuid.to_string(), properties: format!("{:?}", c.properties) }).collect(),
            };
            let mut notifications = operation(peripheral.notifications()).await?;
            let inspect_power = self.inspect_power && cfg!(debug_assertions);
            let measurement_count = subscriptions.len();
            let mut control = None;
            let mut control_ready = None;
            let control_owner = control_setup.as_ref().map(|setup| setup.recording.clone());
            if let Some(setup) = control_setup {
                let cp = find_characteristic(&characteristics, 0x1826, 0x2ad9, false);
                info.control_setup_failed = characteristics.iter().any(|c| c.service_uuid == uuid_from_u16(0x1826) && c.uuid == uuid_from_u16(0x2ad9));
                let status = find_characteristic(&characteristics, 0x1826, 0x2ada, false);
                if let (Some(cp), Some(status), Some(capabilities)) = (cp, status, info.control_capabilities()) {
                    let subscribed = async {
                        operation(peripheral.subscribe(cp)).await?;
                        operation(peripheral.subscribe(status)).await
                    }.await;
                    if subscribed.is_ok() {
                        control = ControlWriter::from_subscribed(peripheral.clone(), cp.clone(), status, setup.generation, setup.recording.control_fence(), origin);
                    }
                    if let Some(writer) = &control {
                        info.control_setup_failed = false;
                        subscriptions.extend([cp.clone(), status.clone()]);
                        control_ready = Some(ControlEvent::Ready {
                            device_id: id.into(),
                            generation: setup.generation, requested_at_ms,
                            capabilities, writer: writer.clone(),
                        });
                    } else {
                        // A partial/unsupported control setup must not discard valid telemetry.
                        let _ = operation(peripheral.unsubscribe(cp)).await;
                        let _ = operation(peripheral.unsubscribe(status)).await;
                        eprintln!("FTMS control subscriptions unavailable; measurement connection remains active.");
                    }
                }
            }

            // Finish optional setup before enabling measurements so a slow control
            // subscription cannot leave telemetry buffering behind setup awaits.
            for characteristic in &subscriptions[..measurement_count] { operation(peripheral.subscribe(characteristic)).await?; }
            events.send(TransportEvent::Connected { generation, requested_at_ms, connected_at_ms: origin.elapsed_ms(), info: Box::new(info.clone()) }).await.map_err(|_| BleError::Transport)?;
            if let Some(event) = control_ready {
                events.send(TransportEvent::Control { device_id: id.into(), generation, event }).await.map_err(|_| BleError::Transport)?;
            }
            let peripheral_id = peripheral.id();
            let watched_peripheral = peripheral.clone();
            let device_id = id.to_owned();
            let subscribed = info.measurement_protocols.clone();
            let watched_control = control.clone();
            let d100_profile = crate::compatibility::is_verified_d100(&info);
            let task = tauri::async_runtime::spawn(async move {
                loop {
                    let event = tokio::select! {
                        notification = notifications.next() => match notification {
                            Some(n) if watched_control.is_some() && n.service_uuid == uuid_from_u16(0x1826) && (n.uuid == uuid_from_u16(0x2ad9) || n.uuid == uuid_from_u16(0x2ada)) => {
                                let writer = watched_control.as_ref().unwrap();
                                let control_generation = writer.generation();
                                let received_at_ms = origin.elapsed_ms();
                                let event = if n.uuid == uuid_from_u16(0x2ad9) {
                                    ControlEvent::Indication { generation: control_generation, received_at_ms, bytes: n.value }
                                } else {
                                    if let Some(owner) = &control_owner
                                        && !owner.observe_control_status(writer, &n.value, d100_profile) { continue; }
                                    ControlEvent::Status { generation: control_generation, received_at_ms, bytes: n.value }
                                };
                                TransportEvent::Control { device_id: device_id.clone(), generation, event }
                            },
                            Some(n) if n.uuid == uuid_from_u16(0x2ad2) && n.service_uuid == uuid_from_u16(0x1826) => TransportEvent::Notification { device_id: device_id.clone(), generation, received_at_ms: origin.elapsed_ms(), bytes: n.value },
                            Some(n) if inspect_power && n.uuid == uuid_from_u16(0x2a63) && n.service_uuid == uuid_from_u16(0x1818) => TransportEvent::DiagnosticNotification { generation, received_at_ms: origin.elapsed_ms(), bytes: n.value },
                            Some(n) => {
                                let Some(protocol) = find_protocol(&subscribed, n.service_uuid.as_u128(), n.uuid.as_u128()) else { continue; };
                                TransportEvent::SensorNotification { device_id: device_id.clone(), generation, protocol, received_at_ms: origin.elapsed_ms(), bytes: n.value }
                            },
                            None => TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: None },
                        },
                        state = lifecycle.next() => match state {
                            Some(CentralEvent::DeviceDisconnected(id)) if id == peripheral_id => {
                                // A delayed event from the previous link must not retire control or end the live link.
                                if operation(watched_peripheral.is_connected()).await == Ok(true) { continue; }
                                if let Some(writer) = &watched_control {
                                    writer.retire();
                                    let event = TransportEvent::Control { device_id: device_id.clone(), generation,
                                        event: ControlEvent::Disconnected { generation: writer.generation() } };
                                    if !forward_with_control(&events, event, Some(writer)).await { break; }
                                }
                                TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: None }
                            },
                            Some(CentralEvent::DeviceServicesModified(id)) if id == peripheral_id => TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: Some(BleError::Unsupported) },
                            Some(CentralEvent::StateUpdate(CentralState::PoweredOff)) => TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: Some(BleError::AdapterOff) },
                            Some(CentralEvent::StateUpdate(CentralState::Unknown)) => TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: Some(BleError::Unavailable) },
                            Some(_) => continue,
                            None => TransportEvent::Disconnected { device_id: device_id.clone(), generation, error: Some(BleError::Unavailable) },
                        }
                    };
                    if !forward_with_control(&events, event, watched_control.as_ref()).await { break; }
                }
            });
            Ok((info, subscriptions, task, control))
        }.await;
        match result {
            Ok((info, characteristics, task, control)) => {
                self.active.insert(
                    id.to_owned(),
                    ActiveConnection {
                        peripheral,
                        control,
                        characteristics,
                        task: Some(task),
                    },
                );
                Ok(info)
            }
            Err(error) => {
                let _ = operation(peripheral.disconnect()).await;
                Err(error)
            }
        }
    }

    pub fn has_active_connection(&self, id: &str) -> bool {
        self.active.contains_key(id)
    }

    pub async fn disconnect(&mut self) -> Result<(), BleError> {
        let mut error = None;
        for id in self.active.keys().cloned().collect::<Vec<_>>() {
            if let Err(e) = self.disconnect_device(&id).await {
                error = Some(e);
            }
        }
        error.map_or(Ok(()), Err)
    }
    pub async fn disconnect_device(&mut self, id: &str) -> Result<(), BleError> {
        if matches!(id, "input-left" | "input-right") {
            self.retire_input("Remote disconnected.");
        }
        if let Some(active) = self.active.remove(id) {
            self.discovered_handles.remove(id);
            if let Some(control) = &active.control {
                control.retire();
            }
            if let Some(task) = &active.task {
                task.abort();
            }
            if disconnect_peripheral(&active.peripheral, &active.characteristics)
                .await
                .is_err()
            {
                self.active.insert(id.to_owned(), active);
                return Err(BleError::Transport);
            }
            // A confirmed disconnected peer wins even if a lost link rejected cleanup.
        }
        Ok(())
    }
}

impl Drop for BleTransport {
    fn drop(&mut self) {
        self.retire_input("Remote input closed.");
        for active in self.active.values() {
            if let Some(control) = &active.control {
                control.retire();
            }
            if let Some(task) = &active.task {
                task.abort();
            }
        }
    }
}

async fn disconnect_peripheral(
    peripheral: &Peripheral,
    characteristics: &[Characteristic],
) -> Result<(), BleError> {
    for characteristic in characteristics {
        let _ = operation(peripheral.unsubscribe(characteristic)).await;
    }
    if let Err(error) = operation(peripheral.disconnect()).await {
        eprintln!("Bluetooth disconnect request failed: {error}");
    }
    if operation(peripheral.is_connected()).await == Ok(false) {
        Ok(())
    } else {
        Err(BleError::Transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bluetooth_id_is_stable_and_scoped_to_the_installation() {
        let peripheral = "A1:B2:C3:D4:E5:F6";
        let id = device_id(&[7; 32], peripheral);
        assert_eq!(id, "ble-2b3639e6188d1ab8");
        assert_ne!(device_id(&[8; 32], peripheral), id);
        assert!(!id.contains(peripheral));
    }

    #[test]
    fn bluetooth_salt_is_reused_after_creation() {
        let dir = tempfile::tempdir().unwrap();
        let salt = load_install_salt(dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("ble-salt.bin")).unwrap(), salt);
        assert_eq!(load_install_salt(dir.path()).unwrap(), salt);
    }

    #[test]
    fn bluetooth_salt_is_replaced_when_its_length_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ble-salt.bin");
        fs::write(&path, [0]).unwrap();

        let salt = load_install_salt(dir.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), salt);
    }

    #[test]
    fn asynchronous_backend_panic_is_contained_as_a_safe_transport_error() {
        let result: Result<(), BleError> = tauri::async_runtime::block_on(operation(async {
            panic!("synthetic backend failure");
        }));
        assert_eq!(result, Err(BleError::Transport));
    }
    #[test]
    fn full_handoff_queue_ends_the_generation_with_an_explicit_loss_error() {
        tauri::async_runtime::block_on(async {
            let (events, mut incoming) = mpsc::channel(1);
            events
                .try_send(TransportEvent::Notification {
                    device_id: "test".into(),
                    generation: 7,
                    received_at_ms: 0,
                    bytes: vec![],
                })
                .unwrap();
            let forward = forward_event(
                &events,
                TransportEvent::Notification {
                    device_id: "test".into(),
                    generation: 7,
                    received_at_ms: 1,
                    bytes: vec![0x40, 0],
                },
            );
            futures::pin_mut!(forward);
            assert!(futures::poll!(forward.as_mut()).is_pending());
            incoming.recv().await.unwrap();
            assert!(!forward.await);
            assert!(matches!(
                incoming.recv().await,
                Some(TransportEvent::Disconnected {
                    generation: 7,
                    error: Some(BleError::Overflow),
                    ..
                })
            ));
        });
    }
    #[test]
    fn errors_expose_safe_actionable_categories() {
        assert_eq!(
            BleError::from(btleplug::Error::PermissionDenied),
            BleError::PermissionDenied
        );
        assert_eq!(
            BleError::from(btleplug::Error::NoAdapterAvailable),
            BleError::Unavailable
        );
        assert_eq!(
            BleError::from(btleplug::Error::TimedOut(Duration::from_secs(1))),
            BleError::Timeout
        );
        assert_eq!(
            BleError::from(btleplug::Error::RuntimeError("private device ID".into())),
            BleError::Transport
        );
        assert!(!BleError::Transport.to_string().contains("private"));
    }
}

async fn ensure_powered_on(_adapter: &Adapter) -> Result<(), BleError> {
    #[cfg(target_os = "android")]
    return crate::android::check_bluetooth_adapter();
    #[cfg(not(target_os = "android"))]
    match operation(_adapter.adapter_state()).await? {
        CentralState::PoweredOff => Err(BleError::AdapterOff),
        CentralState::Unknown => Err(BleError::Unavailable),
        CentralState::PoweredOn => Ok(()),
    }
}
/// Collect advertising peripheral IDs until `timeout`, then stop scanning.
async fn collect_advertisements(
    adapter: &Adapter,
    events: &mut (impl futures::Stream<Item = CentralEvent> + Unpin),
    timeout: Duration,
    include_services: bool,
) -> Result<HashSet<btleplug::platform::PeripheralId>, BleError> {
    let end = Instant::now() + timeout;
    let mut observed = HashSet::new();
    while let Some(remaining) = end.checked_duration_since(Instant::now()) {
        match tokio::time::timeout(remaining, events.next()).await {
            Ok(Some(
                CentralEvent::DeviceDiscovered(id)
                | CentralEvent::DeviceUpdated(id)
                | CentralEvent::ManufacturerDataAdvertisement { id, .. },
            )) => {
                observed.insert(id);
            }
            Ok(Some(CentralEvent::ServicesAdvertisement { id, .. })) if include_services => {
                observed.insert(id);
            }
            Ok(Some(CentralEvent::StateUpdate(CentralState::PoweredOff))) => {
                let _ = operation(adapter.stop_scan()).await;
                return Err(BleError::AdapterOff);
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    operation(adapter.stop_scan()).await?;
    Ok(observed)
}
// A flat inventory can otherwise combine a measurement from one FTMS instance
// with a control point or range from another. Keep unrelated services usable.
fn unique_service_characteristics(
    services: std::collections::BTreeSet<Service>,
) -> std::collections::BTreeSet<Characteristic> {
    let mut seen = HashSet::new();
    let duplicates: HashSet<_> = services
        .iter()
        .filter_map(|s| (!seen.insert(s.uuid)).then_some(s.uuid))
        .collect();
    services
        .into_iter()
        .filter(|s| !duplicates.contains(&s.uuid))
        .flat_map(|s| s.characteristics)
        .collect()
}

fn find_characteristic(
    characteristics: &std::collections::BTreeSet<Characteristic>,
    service: u16,
    uuid: u16,
    readable: bool,
) -> Option<&Characteristic> {
    let mut matching = characteristics
        .iter()
        .filter(|c| c.service_uuid == uuid_from_u16(service) && c.uuid == uuid_from_u16(uuid));
    let c = matching.next()?;
    (matching.next().is_none() && (!readable || c.properties.contains(CharPropFlags::READ)))
        .then_some(c)
}
/// UUIDs are compared as `u128` because this crate does not depend on `uuid` directly.
fn find_protocol(
    protocols: &[MeasurementProtocol],
    service: u128,
    uuid: u128,
) -> Option<MeasurementProtocol> {
    protocols.iter().copied().find(|p| {
        (
            uuid_from_u16(p.uuids().0).as_u128(),
            uuid_from_u16(p.uuids().1).as_u128(),
        ) == (service, uuid)
    })
}
fn measurement_subscriptions(
    characteristics: &std::collections::BTreeSet<Characteristic>,
    require_ftms: bool,
) -> Result<Vec<Characteristic>, BleError> {
    let mut subscriptions = Vec::new();
    for protocol in PROTOCOLS {
        if !require_ftms && protocol == MeasurementProtocol::Ftms {
            continue;
        }
        let (service, measurement) = protocol.uuids();
        let matches: Vec<_> = characteristics
            .iter()
            .filter(|c| {
                c.service_uuid == uuid_from_u16(service)
                    && c.uuid == uuid_from_u16(measurement)
                    && c.properties.contains(CharPropFlags::NOTIFY)
            })
            .collect();
        // Ambiguous duplicate service instances are not silently merged into one source.
        if matches.len() > 1 {
            return Err(BleError::Unsupported);
        }
        if let Some(c) = matches.first() {
            subscriptions.push((*c).clone());
        }
    }
    if subscriptions.is_empty()
        || (require_ftms
            && !subscriptions
                .iter()
                .any(|c| c.uuid == uuid_from_u16(0x2ad2)))
    {
        return Err(BleError::Unsupported);
    }
    Ok(subscriptions)
}

#[cfg(test)]
mod subscription_tests {
    use super::*;
    use std::collections::BTreeSet;
    fn characteristic(protocol: MeasurementProtocol, properties: CharPropFlags) -> Characteristic {
        let (service, uuid) = protocol.uuids();
        Characteristic {
            service_uuid: uuid_from_u16(service),
            uuid: uuid_from_u16(uuid),
            properties,
            descriptors: BTreeSet::new(),
        }
    }
    #[test]
    fn subscriptions_use_exact_service_characteristic_and_notify_capabilities() {
        let mut chars: BTreeSet<_> = PROTOCOLS
            .iter()
            .map(|p| characteristic(*p, CharPropFlags::NOTIFY))
            .collect();
        assert_eq!(measurement_subscriptions(&chars, true).unwrap().len(), 4);
        assert_eq!(measurement_subscriptions(&chars, false).unwrap().len(), 3);
        chars.remove(&characteristic(
            MeasurementProtocol::Ftms,
            CharPropFlags::NOTIFY,
        ));
        assert_eq!(
            measurement_subscriptions(&chars, true),
            Err(BleError::Unsupported)
        );
        let mut wrong = characteristic(MeasurementProtocol::HeartRate, CharPropFlags::NOTIFY);
        wrong.service_uuid = uuid_from_u16(0x180a);
        assert!(measurement_subscriptions(&BTreeSet::from([wrong]), false).is_err());
        assert!(
            measurement_subscriptions(
                &BTreeSet::from([characteristic(
                    MeasurementProtocol::HeartRate,
                    CharPropFlags::READ
                )]),
                false
            )
            .is_err()
        );
        chars.insert(characteristic(
            MeasurementProtocol::HeartRate,
            CharPropFlags::NOTIFY | CharPropFlags::READ,
        ));
        assert_eq!(
            measurement_subscriptions(&chars, false),
            Err(BleError::Unsupported)
        );
    }
    #[test]
    fn disjoint_characteristics_from_duplicate_ftms_instances_cannot_form_one_trainer() {
        let service = |c: Characteristic| Service {
            uuid: c.service_uuid,
            primary: true,
            characteristics: BTreeSet::from([c]),
        };
        let measurement = characteristic(MeasurementProtocol::Ftms, CharPropFlags::NOTIFY);
        let mut control = measurement.clone();
        control.uuid = uuid_from_u16(0x2ad9);
        let hr = characteristic(MeasurementProtocol::HeartRate, CharPropFlags::NOTIFY);
        let chars = unique_service_characteristics(BTreeSet::from([
            service(measurement),
            service(control),
            service(hr.clone()),
        ]));
        assert_eq!(
            measurement_subscriptions(&chars, true),
            Err(BleError::Unsupported)
        );
        assert_eq!(measurement_subscriptions(&chars, false).unwrap(), vec![hr]);
    }

    #[test]
    fn measurement_only_trainer_stays_usable_and_ambiguous_control_is_ignored() {
        let mut chars = BTreeSet::from([characteristic(
            MeasurementProtocol::Ftms,
            CharPropFlags::NOTIFY,
        )]);
        assert_eq!(measurement_subscriptions(&chars, true).unwrap().len(), 1);
        assert!(find_characteristic(&chars, 0x1826, 0x2ad9, false).is_none());
        let mut cp = characteristic(
            MeasurementProtocol::Ftms,
            CharPropFlags::WRITE | CharPropFlags::INDICATE,
        );
        cp.uuid = uuid_from_u16(0x2ad9);
        chars.insert(cp.clone());
        cp.properties |= CharPropFlags::READ;
        chars.insert(cp);
        assert!(find_characteristic(&chars, 0x1826, 0x2ad9, false).is_none());
        assert_eq!(measurement_subscriptions(&chars, true).unwrap().len(), 1);
    }
    #[test]
    fn sensor_overflow_and_disposed_consumers_stop_the_affected_producer() {
        tauri::async_runtime::block_on(async {
            let (events, mut incoming) = mpsc::channel(1);
            let notification = || TransportEvent::SensorNotification {
                device_id: "strap".into(),
                generation: 2,
                protocol: MeasurementProtocol::HeartRate,
                received_at_ms: 100,
                bytes: vec![0, 142],
            };
            events.try_send(notification()).unwrap();
            let forward = forward_event(&events, notification());
            futures::pin_mut!(forward);
            assert!(futures::poll!(forward.as_mut()).is_pending());
            incoming.recv().await.unwrap();
            assert!(!forward.await);
            assert!(
                matches!(incoming.recv().await,Some(TransportEvent::Disconnected {device_id,error:Some(BleError::Overflow),..}) if device_id=="strap")
            );
            drop(incoming);
            assert!(!forward_event(&events, notification()).await);
        });
    }
}

#[cfg(test)]
mod control_tests;
