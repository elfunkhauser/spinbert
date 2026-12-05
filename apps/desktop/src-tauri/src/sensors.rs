//! Host-owned device generations and parsed streams. Source selection remains in core (S1-07).
use crate::ble::{BleError, ConnectionInfo, DeviceSummary};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use training_core::{csc, cycling_power, ftms, heart_rate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementProtocol {
    Ftms,
    HeartRate,
    CyclingPower,
    Csc,
}
impl MeasurementProtocol {
    pub fn channel(self) -> training_core::sources::Channel {
        use training_core::sources::Channel;
        match self {
            Self::Ftms => Channel::Ftms,
            Self::HeartRate => Channel::HeartRate,
            Self::CyclingPower => Channel::CyclingPower,
            Self::Csc => Channel::Csc,
        }
    }
    pub fn uuids(self) -> (u16, u16) {
        match self {
            Self::Ftms => (0x1826, 0x2ad2),
            Self::HeartRate => (0x180d, 0x2a37),
            Self::CyclingPower => (0x1818, 0x2a63),
            Self::Csc => (0x1816, 0x2a5b),
        }
    }
}
pub const PROTOCOLS: [MeasurementProtocol; 4] = [
    MeasurementProtocol::Ftms,
    MeasurementProtocol::HeartRate,
    MeasurementProtocol::CyclingPower,
    MeasurementProtocol::Csc,
];
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct SensorStatus {
    pub device_id: String,
    pub generation: String,
    pub connected: bool,
    pub connecting: bool,
    pub reconnect_notice: Option<String>,
    pub device: Option<DeviceSummary>,
    pub protocols: Vec<MeasurementProtocol>,
    pub error: Option<BleError>,
    pub protocol_errors: String,
    pub reported_roles: Vec<SensorRole>,
    pub last_received_at_ms: Option<String>,
}
pub use training_core::sources::Measurement;
#[derive(Debug, Clone)]
pub struct ReceivedMeasurement {
    pub received_at_ms: u64,
    pub value: Measurement,
}
#[derive(Default)]
pub struct SensorHub {
    devices: BTreeMap<String, DeviceStreams>,
}
struct DeviceStreams {
    generation: u64,
    accepting: bool,
    connected_at_ms: Option<u64>,
    device: Option<DeviceSummary>,
    protocols: Vec<MeasurementProtocol>,
    error: Option<BleError>,
    protocol_errors: u64,
    report: Option<String>,
    latest: BTreeMap<MeasurementProtocol, ReceivedMeasurement>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum SensorRole {
    Power,
    HeartRate,
    Cadence,
    Speed,
    Distance,
}
impl SensorHub {
    pub fn begin(&mut self, id: &str) -> Result<u64, BleError> {
        training_core::workout::check_id(id).map_err(|_| BleError::DeviceNotFound)?;
        if !self.devices.contains_key(id) && self.devices.len() >= 128 {
            return Err(BleError::DeviceLimitReached);
        }
        if self.devices.values().filter(|d| d.accepting).count() >= 8
            && !self.devices.get(id).is_some_and(|d| d.accepting)
        {
            return Err(BleError::DeviceLimitReached);
        }
        let generation = self
            .generation(id)
            .map_or(Ok(1), |g| g.checked_add(1).ok_or(BleError::Unavailable))?;
        self.devices.insert(
            id.into(),
            DeviceStreams {
                generation,
                accepting: true,
                connected_at_ms: None,
                device: None,
                protocols: vec![],
                error: None,
                protocol_errors: 0,
                report: None,
                latest: BTreeMap::new(),
            },
        );
        Ok(generation)
    }
    pub fn generation(&self, id: &str) -> Option<u64> {
        self.devices.get(id).map(|d| d.generation)
    }
    #[cfg(any(mobile, test))]
    pub fn connected_generations(&self) -> Vec<(String, u64)> {
        self.devices
            .iter()
            .filter(|(_, device)| device.connected_at_ms.is_some())
            .map(|(id, device)| (id.clone(), device.generation))
            .collect()
    }
    pub fn is_lost(&self, id: &str, generation: u64, now_ms: u64) -> bool {
        use training_core::activity::Metric;

        self.devices.get(id).is_some_and(|device| {
            device.generation == generation
                && device.connected_at_ms.is_none_or(|connected_at_ms| {
                    !device.protocols.iter().any(|protocol| {
                        let last = device
                            .latest
                            .get(protocol)
                            .map_or(connected_at_ms, |measurement| measurement.received_at_ms);
                        let metric = if *protocol == MeasurementProtocol::HeartRate {
                            Metric::HeartRate
                        } else {
                            Metric::Power
                        };
                        now_ms.saturating_sub(last) < metric.freshness_ms()
                    })
                })
        })
    }
    pub fn matches(&self, id: &str, generation: u64) -> bool {
        self.devices
            .get(id)
            .is_some_and(|d| d.accepting && d.generation == generation)
    }
    pub fn connected_device(&self, id: &str, generation: u64) -> Option<&DeviceSummary> {
        let device = self.devices.get(id)?;
        (device.generation == generation && device.connected_at_ms.is_some()).then_some(())?;
        device.device.as_ref()
    }
    pub fn connected(&mut self, generation: u64, info: &ConnectionInfo, at_ms: u64) -> bool {
        if !self.matches(&info.device.id, generation) {
            return false;
        }
        let d = self.devices.get_mut(&info.device.id).unwrap();
        d.connected_at_ms = Some(at_ms);
        d.report = Some(crate::inspection::device_report(info));
        d.device = Some(info.device.clone());
        d.protocols = info.measurement_protocols.clone();
        d.error = None;
        true
    }
    pub fn disconnect(&mut self, id: &str, generation: u64, error: Option<BleError>) -> bool {
        if !self.matches(id, generation) {
            return false;
        }
        let d = self.devices.get_mut(id).unwrap();
        d.accepting = false;
        d.connected_at_ms = None;
        d.error = error;
        d.report = None;
        d.latest.clear();
        true
    }
    pub fn receive(
        &mut self,
        id: &str,
        generation: u64,
        protocol: MeasurementProtocol,
        received_at_ms: u64,
        bytes: &[u8],
    ) -> Option<ReceivedMeasurement> {
        if !self.matches(id, generation) {
            return None;
        }
        let d = self.devices.get_mut(id).unwrap();
        if d.connected_at_ms.is_none() || !d.protocols.contains(&protocol) {
            return None;
        }
        let parsed = match protocol {
            MeasurementProtocol::HeartRate => heart_rate::decode_measurement(bytes)
                .map(Measurement::HeartRate)
                .map_err(|_| ()),
            MeasurementProtocol::CyclingPower => cycling_power::decode_measurement(bytes)
                .map(Measurement::CyclingPower)
                .map_err(|_| ()),
            MeasurementProtocol::Csc => csc::decode_measurement(bytes)
                .map(Measurement::Csc)
                .map_err(|_| ()),
            MeasurementProtocol::Ftms => return None, // Existing Session owns FTMS record assembly.
        };
        match parsed {
            Ok(value) => {
                if d.latest
                    .get(&protocol)
                    .is_some_and(|m| received_at_ms < m.received_at_ms)
                {
                    d.protocol_errors = d.protocol_errors.saturating_add(1);
                    return None;
                }
                let measurement = ReceivedMeasurement {
                    received_at_ms,
                    value,
                };
                d.latest.insert(protocol, measurement.clone());
                return Some(measurement);
            }
            Err(()) => d.protocol_errors = d.protocol_errors.saturating_add(1),
        }
        None
    }
    pub fn ftms_record(
        &mut self,
        id: &str,
        generation: u64,
        received_at_ms: u64,
        record: ftms::IndoorBikeRecord,
    ) {
        if self.matches(id, generation)
            && let Some(d) = self.devices.get_mut(id)
            && d.connected_at_ms.is_some()
        {
            d.latest.insert(
                MeasurementProtocol::Ftms,
                ReceivedMeasurement {
                    received_at_ms,
                    value: Measurement::Ftms(record),
                },
            );
        }
    }
    pub fn recording_inputs(&self, now_ms: u64) -> Vec<crate::recording_service::SourceInput> {
        use crate::recording_service::SourceInput;
        use training_core::sources::SourceId;
        let mut inputs = Vec::new();
        for (id, d) in &self.devices {
            if d.connected_at_ms.is_none() {
                continue;
            }
            for protocol in &d.protocols {
                let source = SourceId {
                    device_id: id.clone(),
                    channel: protocol.channel(),
                };
                inputs.push(SourceInput::Connected {
                    source: source.clone(),
                    generation: d.generation,
                    at_ms: now_ms,
                });
                if let Some(m) = d.latest.get(protocol) {
                    inputs.push(SourceInput::Data {
                        source,
                        generation: d.generation,
                        at_ms: m.received_at_ms,
                        measurement: m.value.clone(),
                    });
                }
            }
        }
        inputs
    }
    pub fn device_reports(&self) -> Vec<&str> {
        self.devices
            .values()
            .filter_map(|d| d.report.as_deref())
            .collect()
    }
    pub fn statuses(&self) -> Vec<SensorStatus> {
        self.devices
            .iter()
            .map(|(id, d)| {
                let mut roles = BTreeSet::new();
                for m in d.latest.values() {
                    match &m.value {
                        Measurement::Ftms(v) => {
                            if v.power.is_some() {
                                roles.insert(SensorRole::Power);
                            }
                            if v.speed.is_some() {
                                roles.insert(SensorRole::Speed);
                            }
                            if v.cadence.is_some() {
                                roles.insert(SensorRole::Cadence);
                            }
                            if v.distance.is_some() {
                                roles.insert(SensorRole::Distance);
                            }
                        }
                        Measurement::HeartRate(v) => {
                            if v.beats_per_minute > 0 {
                                roles.insert(SensorRole::HeartRate);
                            }
                        }
                        Measurement::CyclingPower(v) => {
                            roles.insert(SensorRole::Power);
                            if v.crank.is_some() {
                                roles.insert(SensorRole::Cadence);
                            }
                            if v.wheel.is_some() {
                                roles.insert(SensorRole::Speed);
                                roles.insert(SensorRole::Distance);
                            }
                        }
                        Measurement::Csc(v) => {
                            if v.crank.is_some() {
                                roles.insert(SensorRole::Cadence);
                            }
                            if v.wheel.is_some() {
                                roles.insert(SensorRole::Speed);
                                roles.insert(SensorRole::Distance);
                            }
                        }
                    }
                }
                SensorStatus {
                    device_id: id.clone(),
                    generation: d.generation.to_string(),
                    reconnect_notice: None,
                    connected: d.connected_at_ms.is_some(),
                    connecting: d.accepting && d.connected_at_ms.is_none(),
                    device: d.device.clone(),
                    protocols: d.protocols.clone(),
                    error: d.error,
                    protocol_errors: d.protocol_errors.to_string(),
                    reported_roles: roles.into_iter().collect(),
                    last_received_at_ms: d
                        .latest
                        .values()
                        .map(|m| m.received_at_ms)
                        .max()
                        .map(|t| t.to_string()),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn connect(hub: &mut SensorHub, id: &str, protocols: Vec<MeasurementProtocol>) -> u64 {
        let generation = hub.begin(id).unwrap();
        let mut info = crate::simulator::info();
        info.device.id = id.into();
        info.measurement_protocols = protocols;
        assert!(hub.connected(generation, &info, 0));
        generation
    }
    #[test]
    fn lost_links_use_their_own_receipt_clock_and_protocol_threshold() {
        let mut hub = SensorHub::default();
        let hr = connect(&mut hub, "strap", vec![MeasurementProtocol::HeartRate]);
        let power = connect(&mut hub, "meter", vec![MeasurementProtocol::CyclingPower]);
        assert!(!hub.is_lost("meter", power, 2_999));
        assert!(hub.is_lost("meter", power, 3_000));

        hub.receive("strap", hr, MeasurementProtocol::HeartRate, 100, &[0, 142]);
        hub.receive(
            "meter",
            power,
            MeasurementProtocol::CyclingPower,
            100,
            &[0, 0, 183, 0],
        );
        assert!(!hub.is_lost("meter", power, 3_099));
        assert!(hub.is_lost("meter", power, 3_100));
        assert!(!hub.is_lost("strap", hr, 5_099));
        assert!(hub.is_lost("strap", hr, 5_100));

        hub.disconnect("strap", hr, None);
        assert!(hub.is_lost("strap", hr, 101));
        assert!(!hub.is_lost("strap", hr + 1, 101));
    }
    #[test]
    fn simultaneous_streams_reach_real_parsers_with_separate_sources() {
        let mut hub = SensorHub::default();
        let hr = connect(&mut hub, "strap", vec![MeasurementProtocol::HeartRate]);
        let combined = connect(
            &mut hub,
            "meter",
            vec![MeasurementProtocol::CyclingPower, MeasurementProtocol::Csc],
        );
        hub.receive("strap", hr, MeasurementProtocol::HeartRate, 100, &[0, 142]);
        hub.receive(
            "meter",
            combined,
            MeasurementProtocol::CyclingPower,
            200,
            &[0, 0, 183, 0],
        );
        hub.receive(
            "meter",
            combined,
            MeasurementProtocol::Csc,
            300,
            &[2, 10, 0, 0, 4],
        );
        assert!(
            matches!(&hub.devices["strap"].latest[&MeasurementProtocol::HeartRate].value,Measurement::HeartRate(v) if v.beats_per_minute==142)
        );
        assert!(
            matches!(&hub.devices["meter"].latest[&MeasurementProtocol::CyclingPower].value,Measurement::CyclingPower(v) if v.watts==183)
        );
        assert!(
            matches!(&hub.devices["meter"].latest[&MeasurementProtocol::Csc].value,Measurement::Csc(v) if v.crank.unwrap().revolutions==10)
        );
        assert_eq!(
            hub.statuses()
                .into_iter()
                .find(|s| s.device_id == "meter")
                .unwrap()
                .reported_roles,
            vec![SensorRole::Power, SensorRole::Cadence]
        );
        hub.disconnect("strap", hr, Some(BleError::Transport));
        assert!(hub.devices["strap"].latest.is_empty());
        assert_eq!(hub.devices["meter"].latest.len(), 2);
    }
    #[test]
    fn reconnect_disposal_and_malformed_callbacks_cannot_refresh_or_resurrect() {
        let mut hub = SensorHub::default();
        let old = connect(&mut hub, "strap", vec![MeasurementProtocol::HeartRate]);
        hub.receive("strap", old, MeasurementProtocol::HeartRate, 100, &[0, 142]);
        hub.receive("strap", old, MeasurementProtocol::HeartRate, 200, &[0]);
        assert_eq!(
            hub.devices["strap"].latest[&MeasurementProtocol::HeartRate].received_at_ms,
            100
        );
        assert_eq!(hub.devices["strap"].protocol_errors, 1);
        hub.receive("strap", old, MeasurementProtocol::Csc, 300, &[0]);
        assert_eq!(hub.devices["strap"].latest.len(), 1);
        let next = connect(&mut hub, "strap", vec![MeasurementProtocol::HeartRate]);
        assert_eq!(next, old + 1);
        hub.receive("strap", old, MeasurementProtocol::HeartRate, 500, &[0, 200]);
        assert!(!hub.disconnect("strap", old, None));
        assert!(hub.devices["strap"].latest.is_empty());
        hub.receive(
            "strap",
            next,
            MeasurementProtocol::HeartRate,
            600,
            &[0, 143],
        );
        assert!(hub.disconnect("strap", next, None));
        let mut info = crate::simulator::info();
        info.device.id = "strap".into();
        assert!(!hub.connected(next, &info, 0));
        hub.receive(
            "strap",
            next,
            MeasurementProtocol::HeartRate,
            700,
            &[0, 144],
        );
        assert!(hub.devices["strap"].latest.is_empty());
    }
    #[test]
    fn pending_devices_are_bounded_and_clocks_do_not_move_backwards() {
        let mut hub = SensorHub::default();
        let generation = connect(&mut hub, "strap", vec![MeasurementProtocol::HeartRate]);
        hub.receive(
            "strap",
            generation,
            MeasurementProtocol::HeartRate,
            100,
            &[0, 142],
        );
        hub.receive(
            "strap",
            generation,
            MeasurementProtocol::HeartRate,
            99,
            &[0, 143],
        );
        assert_eq!(
            hub.devices["strap"].latest[&MeasurementProtocol::HeartRate].received_at_ms,
            100
        );
        for i in 1..8 {
            hub.begin(&format!("pending-{i}")).unwrap();
        }
        let error = hub.begin("ninth").unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap(), "device_limit_reached");
        assert!(error.to_string().contains("device limit"));
        hub.disconnect("strap", generation, None);
        assert!(hub.begin("ninth").is_ok());
    }

    #[test]
    fn a_129th_device_id_reports_the_device_limit_even_with_no_active_devices() {
        let mut hub = SensorHub::default();
        for index in 0..128 {
            let id = format!("sensor-{index}");
            let generation = hub.begin(&id).unwrap();
            assert!(hub.disconnect(&id, generation, None));
        }
        let error = hub.begin("one-more").unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap(), "device_limit_reached");
        assert!(error.to_string().contains("device limit"));
        assert_eq!(hub.begin("sensor-0"), Ok(2));
    }
}
