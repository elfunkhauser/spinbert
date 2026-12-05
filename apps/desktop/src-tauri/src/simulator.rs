use crate::ble::{BleError, ConnectionInfo, DeviceSummary, TransportEvent};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use training_desktop::{
    ElapsedClock,
    control_io::{
        ControlEvent, ControlWriter,
        simulator::{self, CAPABILITIES},
    },
};

pub(crate) mod rider;
use rider::{Rider, SAMPLE_PERIOD, next_heart_rate};

const TRAINER_ID: &str = "simulated-ftms";

// Synthetic FTMS fixtures, not device captures. A gap deliberately makes power stale.
const REPLAY: &[(u64, &[u8])] = &[
    (250, &[0x40, 0, 0, 0, 0, 0]),
    (1_000, &[0x40, 0, 0, 0, 183, 0]),
    (1_500, &[0x40, 0, 0]),
    (2_000, &[0, 0, 0, 0]),
    (5_000, &[0x40, 0, 0, 0, 240, 0]),
    (5_500, &[0x41, 0, 200, 0]),
    (5_750, &[0, 0, 0, 0]),
];

pub fn info() -> ConnectionInfo {
    let power = CAPABILITIES.power_range.unwrap();
    let inclination = CAPABILITIES.inclination_range.unwrap();
    let resistance = CAPABILITIES.resistance_limits.unwrap();
    ConnectionInfo {
        device: DeviceSummary {
            id: TRAINER_ID.into(),
            name: "Simulated FTMS trainer (synthetic)".into(),
            rssi: None,
            simulated: true,
            advertised_services: vec!["00001826-0000-1000-8000-00805f9b34fb".into()],
            advertised_protocols: vec![crate::sensors::MeasurementProtocol::Ftms],
        },
        control_setup_failed: false,
        power_supported: Some(true),
        feature_bytes: Some(
            CAPABILITIES
                .features
                .measurement_bits
                .to_le_bytes()
                .into_iter()
                .chain(CAPABILITIES.features.target_bits.to_le_bytes())
                .collect(),
        ),
        feature_error: None,
        firmware: None,
        model: None,
        manufacturer: None,
        serial_number: None,
        supported_power_range_bytes: Some(
            [
                power.minimum_watts.to_le_bytes(),
                power.maximum_watts.to_le_bytes(),
                power.increment_watts.to_le_bytes(),
            ]
            .concat(),
        ),
        supported_inclination_range_bytes: Some(
            [
                inclination.minimum_tenths_percent.to_le_bytes(),
                inclination.maximum_tenths_percent.to_le_bytes(),
                inclination.increment_tenths_percent.to_le_bytes(),
            ]
            .concat(),
        ),
        supported_resistance_range_bytes: Some(vec![
            resistance.minimum_tenths,
            0,
            resistance.maximum_tenths,
            0,
            resistance.increment_tenths,
            0,
        ]),
        characteristics: Vec::new(),
        measurement_protocols: vec![crate::sensors::MeasurementProtocol::Ftms],
    }
}

pub fn sensor_info() -> ConnectionInfo {
    let mut value = info();
    value.device.id = "simulated-hr".into();
    value.device.name = "Simulated HR strap (synthetic)".into();
    value.device.advertised_services = vec!["0000180d-0000-1000-8000-00805f9b34fb".into()];
    value.device.advertised_protocols = vec![crate::sensors::MeasurementProtocol::HeartRate];
    value.measurement_protocols = value.device.advertised_protocols.clone();
    value.power_supported = None;
    value.feature_bytes = None;
    value.supported_power_range_bytes = None;
    value.supported_inclination_range_bytes = None;
    value.supported_resistance_range_bytes = None;
    value
}

pub fn wheel_info(crank_only: bool) -> ConnectionInfo {
    let mut value = sensor_info();
    value.device.id = if crank_only {
        "simulated-crank"
    } else {
        "simulated-wheel"
    }
    .into();
    value.device.name = if crank_only {
        "Simulated crank-only sensor (synthetic)"
    } else {
        "Simulated wheel sensor (synthetic)"
    }
    .into();
    value.device.advertised_services = vec!["00001816-0000-1000-8000-00805f9b34fb".into()];
    value.device.advertised_protocols = vec![crate::sensors::MeasurementProtocol::Csc];
    value.measurement_protocols = value.device.advertised_protocols.clone();
    value
}

#[derive(Default)]
pub struct Simulator {
    pub(crate) tasks: BTreeMap<String, tauri::async_runtime::JoinHandle<()>>,
    control: BTreeMap<String, ControlWriter>,
    trainer_power: Arc<AtomicU16>,
    #[cfg(all(debug_assertions, desktop))]
    trainer_generation: Option<u64>,
    #[cfg(all(debug_assertions, desktop))]
    trainer_unavailable_until_ms: u64,
    pub(crate) control_scenario: simulator::Scenario,
    #[cfg(test)]
    pub(crate) control_indications: Arc<std::sync::Mutex<Vec<ControlEvent>>>,
    #[cfg(test)]
    pub(crate) reject_disconnect: Option<&'static str>,
}

impl Simulator {
    pub async fn connect(
        &mut self,
        id: &str,
        generation: u64,
        origin: ElapsedClock,
        events: mpsc::Sender<TransportEvent>,
        control_setup: Option<crate::ble::ControlSetup>,
    ) -> Result<ConnectionInfo, BleError> {
        let requested_at_ms = origin.elapsed_ms();
        #[cfg(all(debug_assertions, desktop))]
        if id == TRAINER_ID && requested_at_ms < self.trainer_unavailable_until_ms {
            return Err(BleError::DeviceNotFound);
        }
        let info = match id {
            TRAINER_ID => info(),
            "simulated-hr" => sensor_info(),
            "simulated-wheel" => wheel_info(false),
            "simulated-crank" => wheel_info(true),
            _ => return Err(BleError::DeviceNotFound),
        };
        self.disconnect_device(id);
        events
            .send(TransportEvent::Connected {
                requested_at_ms,
                connected_at_ms: origin.elapsed_ms(),
                generation,
                info: Box::new(info.clone()),
            })
            .await
            .map_err(|_| BleError::Transport)?;
        if matches!(id, "simulated-wheel" | "simulated-crank") {
            let crank_only = id == "simulated-crank";
            let device_id = id.to_owned();
            let task = tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_millis(500));
                let mut revolutions = 0u32;
                loop {
                    tick.tick().await;
                    revolutions = revolutions.wrapping_add(1);
                    let event_time = revolutions.wrapping_mul(512) as u16;
                    let bytes = if crank_only {
                        let mut bytes = vec![2];
                        bytes.extend_from_slice(&(revolutions as u16).to_le_bytes());
                        bytes.extend_from_slice(&event_time.to_le_bytes());
                        bytes
                    } else {
                        let mut bytes = vec![1];
                        bytes.extend_from_slice(&revolutions.to_le_bytes());
                        bytes.extend_from_slice(&event_time.to_le_bytes());
                        bytes
                    };
                    if !crate::ble::forward_event(
                        &events,
                        TransportEvent::SensorNotification {
                            device_id: device_id.clone(),
                            generation,
                            protocol: crate::sensors::MeasurementProtocol::Csc,
                            received_at_ms: origin.elapsed_ms(),
                            bytes,
                        },
                    )
                    .await
                    {
                        return;
                    }
                }
            });
            self.tasks.insert(id.into(), task);
            return Ok(info);
        }
        if id == "simulated-hr" {
            let trainer_power = self.trainer_power.clone();
            let task = tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(SAMPLE_PERIOD);
                let mut bpm = 110.0;
                loop {
                    tick.tick().await;
                    bpm = next_heart_rate(bpm, trainer_power.load(Ordering::Relaxed));
                    if !crate::ble::forward_event(
                        &events,
                        TransportEvent::SensorNotification {
                            device_id: "simulated-hr".into(),
                            generation,
                            protocol: crate::sensors::MeasurementProtocol::HeartRate,
                            received_at_ms: origin.elapsed_ms(),
                            bytes: vec![0, bpm.round() as u8],
                        },
                    )
                    .await
                    {
                        return;
                    }
                }
            });
            self.tasks.insert(id.into(), task);
            return Ok(info);
        }
        if let Some(setup) = control_setup {
            let (writer, mut responses, targets) = simulator::connection(
                setup.generation,
                setup.recording.control_fence(),
                origin,
                self.control_scenario,
            );
            events
                .send(TransportEvent::Control {
                    device_id: id.into(),
                    generation,
                    event: ControlEvent::Ready {
                        device_id: id.into(),
                        generation: setup.generation,
                        requested_at_ms,
                        capabilities: info.control_capabilities().ok_or(BleError::Unsupported)?,
                        writer: writer.clone(),
                    },
                })
                .await
                .map_err(|_| BleError::Transport)?;
            self.control.insert(id.into(), writer.clone());
            #[cfg(all(debug_assertions, desktop))]
            if id == TRAINER_ID {
                self.trainer_generation = Some(generation);
            }
            let trainer_power = self.trainer_power.clone();
            #[cfg(test)]
            let indications = self.control_indications.clone();
            self.tasks.insert(id.into(), tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(SAMPLE_PERIOD);
                let mut rider = Rider::new(1);
                let resistance = CAPABILITIES.resistance_limits.unwrap();
                loop {
                    let event = tokio::select! {
                        event = responses.recv() => {
                            let Some(event) = event else { return; };
                            #[cfg(test)]
                            if matches!(event, ControlEvent::Indication { .. }) {
                                indications.lock().unwrap().push(event.clone());
                            }
                            if let ControlEvent::Status { bytes, .. } = &event
                                && !setup.recording.observe_control_status(&writer, bytes, false) { continue; }
                            TransportEvent::Control { device_id: TRAINER_ID.into(), generation, event }
                        }
                        _ = tick.tick() => {
                            let sample = rider.tick(*targets.borrow(), resistance);
                            trainer_power.store(sample.power_watts, Ordering::Relaxed);
                            TransportEvent::Notification {
                                device_id: TRAINER_ID.into(), generation,
                                received_at_ms: origin.elapsed_ms(),
                                bytes: sample.bytes(),
                            }
                        }
                    };
                    if !crate::ble::forward_with_control(&events, event, Some(&writer)).await { return; }
                }
            }));
            return Ok(info);
        }
        self.tasks.insert(
            id.into(),
            tauri::async_runtime::spawn(async move {
                let start = tokio::time::Instant::now();
                let base = origin.elapsed_ms();
                for &(offset, bytes) in REPLAY {
                    tokio::time::sleep_until(start + Duration::from_millis(offset)).await;
                    if !crate::ble::forward_event(
                        &events,
                        TransportEvent::Notification {
                            device_id: TRAINER_ID.into(),
                            generation,
                            received_at_ms: base + offset,
                            bytes: bytes.into(),
                        },
                    )
                    .await
                    {
                        return;
                    }
                }
                tokio::time::sleep_until(start + Duration::from_secs(9)).await;
                let _ = events
                    .send(TransportEvent::Disconnected {
                        device_id: TRAINER_ID.into(),
                        generation,
                        error: Some(BleError::Transport),
                    })
                    .await;
            }),
        );
        Ok(info)
    }

    #[cfg(all(debug_assertions, desktop))]
    pub async fn drop_trainer(
        &mut self,
        allow_return: bool,
        origin: ElapsedClock,
        events: &mpsc::Sender<TransportEvent>,
    ) -> Result<(), BleError> {
        let generation = self.trainer_generation.ok_or(BleError::DeviceNotFound)?;
        let event = events.reserve().await.map_err(|_| BleError::Transport)?;
        self.trainer_unavailable_until_ms = if allow_return {
            0
        } else {
            origin.elapsed_ms() + 35_000
        };
        self.disconnect_device(TRAINER_ID);
        event.send(TransportEvent::Disconnected {
            device_id: TRAINER_ID.into(),
            generation,
            error: Some(BleError::Transport),
        });
        Ok(())
    }

    pub fn disconnect_device(&mut self, id: &str) {
        if let Some(writer) = self.control.remove(id) {
            writer.retire();
        }
        if let Some(task) = self.tasks.remove(id) {
            task.abort();
        }
        if id == TRAINER_ID {
            #[cfg(all(debug_assertions, desktop))]
            {
                self.trainer_generation = None;
            }
            self.trainer_power.store(0, Ordering::Relaxed);
        }
    }
    pub fn disconnect(&mut self) {
        for (_, writer) in std::mem::take(&mut self.control) {
            writer.retire();
        }
        for (_, task) in std::mem::take(&mut self.tasks) {
            task.abort();
        }
        #[cfg(all(debug_assertions, desktop))]
        {
            self.trainer_generation = None;
        }
        self.trainer_power.store(0, Ordering::Relaxed);
    }
}
impl Drop for Simulator {
    fn drop(&mut self) {
        self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dto::SnapshotDto, runtime::SessionState};
    use training_core::session::{ConnectionState, Freshness};

    fn replay() -> Vec<serde_json::Value> {
        let mut state = SessionState::default();
        let generation = state.core.begin_connection(0).unwrap();
        state.primary_device = Some("simulated-ftms".into());
        state.sensors.begin("simulated-ftms").unwrap();
        state.ingest(TransportEvent::Connected {
            requested_at_ms: 0,
            connected_at_ms: 0,
            generation,
            info: Box::new(info()),
        });
        let mut snapshots = Vec::new();
        for &(time, bytes) in REPLAY {
            state.ingest(TransportEvent::Notification {
                device_id: "simulated-ftms".into(),
                generation,
                received_at_ms: time,
                bytes: bytes.into(),
            });
            state.core.tick(time);
            snapshots.push(
                serde_json::to_value(SnapshotDto::project(
                    &state.core.snapshot(),
                    time,
                    None,
                    None,
                ))
                .unwrap(),
            );
        }
        // No sleeping: injected time verifies stale data and original split-field time.
        state.core.tick(8_500);
        assert_eq!(state.core.snapshot().freshness, Freshness::Stale);
        assert_eq!(state.core.snapshot().power.unwrap().received_at_ms, 5_500);
        let next = state.core.begin_connection(9_000).unwrap();
        state.sensors.begin("simulated-ftms").unwrap();
        state.ingest(TransportEvent::Connected {
            requested_at_ms: 0,
            connected_at_ms: 0,
            generation: next,
            info: Box::new(info()),
        });
        state.ingest(TransportEvent::Notification {
            device_id: "simulated-ftms".into(),
            generation,
            received_at_ms: 10_000,
            bytes: vec![0x40, 0, 0, 0, 99, 0],
        });
        state.ingest(TransportEvent::Disconnected {
            device_id: "simulated-ftms".into(),
            generation,
            error: None,
        });
        assert_eq!(state.core.snapshot().connection, ConnectionState::Connected);
        assert_eq!(state.core.snapshot().freshness, Freshness::Missing);
        assert_eq!(state.core.snapshot().received_packets, 0);
        state.ingest(TransportEvent::Disconnected {
            device_id: "simulated-ftms".into(),
            generation: next,
            error: Some(BleError::PermissionDenied),
        });
        assert_eq!(
            state.core.snapshot().connection,
            ConnectionState::Disconnected
        );
        snapshots
    }

    #[test]
    fn replay_is_deterministic_and_uses_the_real_parser_and_lifecycle() {
        let snapshots = replay();
        assert_eq!(snapshots, replay());
        assert_eq!(snapshots[0]["powerWatts"], 0);
        assert_eq!(snapshots[1]["powerWatts"], 183);
        assert_eq!(snapshots[2]["diagnosticCount"], "1");
        assert_eq!(snapshots[3]["sampleReceivedAtMs"], "1000");
        assert_eq!(snapshots[4]["powerWatts"], 240);
        assert_eq!(snapshots[5]["powerWatts"], 240);
        assert_eq!(snapshots[6]["powerWatts"], 200);
    }
}
