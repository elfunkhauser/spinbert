//! Debug-only controller inventory. Never constructs a trainer control writer.
use super::input::{
    self, ACTIVATION_SPACING, CLICK_INDICATE, CLICK_NOTIFY, CLICK_RX, Side, activation_write_type,
};
use super::{BleError, operation, ready_adapter};
use btleplug::api::{
    CharPropFlags, Characteristic, Peripheral as _, WriteType, bleuuid::uuid_from_u16,
};
use futures::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct PodReport {
    device_type: Option<u8>,
    side: Option<Side>,
    characteristics: Vec<Value>,
    firmware: Option<String>,
    model: Option<String>,
    manufacturer: Option<String>,
    activation_writes: Vec<&'static [u8]>,
    activation_result: ActivationResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<BleError>,
    connected_at_capture_end: Option<bool>,
    #[serde(skip)]
    activation_started: Option<Duration>,
    #[serde(skip)]
    edges: training_core::input::ButtonEdges,
}

#[derive(Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ActivationResult {
    #[default]
    NoResponse,
    Accepted,
    Challenge,
    Error,
}

impl PodReport {
    fn new(device_type: Option<u8>) -> Self {
        Self {
            device_type,
            side: Side::from_device_type(device_type),
            ..Self::default()
        }
    }

    fn info_field(&mut self, characteristic: &Characteristic) -> Option<&mut Option<String>> {
        if characteristic.service_uuid != uuid_from_u16(0x180a)
            || !characteristic.properties.contains(CharPropFlags::READ)
        {
            return None;
        }
        match characteristic.uuid {
            value if value == uuid_from_u16(0x2a26) => Some(&mut self.firmware),
            value if value == uuid_from_u16(0x2a24) => Some(&mut self.model),
            value if value == uuid_from_u16(0x2a29) => Some(&mut self.manufacturer),
            _ => None,
        }
    }

    async fn activate<'a, F>(
        &mut self,
        characteristics: &'a std::collections::BTreeSet<Characteristic>,
        origin: Instant,
        mut write: impl FnMut(&'a Characteristic, &'static [u8], WriteType) -> F,
    ) -> Result<(), BleError>
    where
        F: Future<Output = Result<(), BleError>>,
    {
        let rx = characteristics
            .iter()
            .find(|c| {
                is_controller_service(c.service_uuid.as_u128()) && c.uuid.as_u128() == CLICK_RX
            })
            .ok_or(BleError::Unsupported)?;
        let write_type = activation_write_type(rx.properties).ok_or(BleError::Unsupported)?;
        self.activation_started = Some(origin.elapsed());
        for bytes in input::ACTIVATION {
            write(rx, bytes, write_type).await?;
            self.activation_writes.push(bytes);
            tokio::time::sleep(ACTIVATION_SPACING).await;
        }
        Ok(())
    }

    fn observe(&mut self, received: Duration, bytes: &[u8]) -> Option<u16> {
        let pressed = training_core::input::click::decode(bytes).ok();
        if self
            .activation_started
            .is_some_and(|start| received >= start)
            && self.error.is_none()
        {
            if bytes.first() == Some(&0xff) {
                self.activation_result = ActivationResult::Challenge;
            } else if pressed.is_some() && self.activation_result == ActivationResult::NoResponse {
                self.activation_result = ActivationResult::Accepted;
            }
        }
        pressed
    }

    fn packet_summary(
        &mut self,
        index: usize,
        elapsed_ms: u128,
        packet: &btleplug::api::ValueNotification,
        pressed: Option<u16>,
    ) -> (Value, Option<u16>) {
        let bytes = &packet.value;
        let mut event = json!({"podIndex": index, "side": self.side, "elapsedMs": elapsed_ms,
            "characteristic": packet.uuid.to_string(), "length": bytes.len(), "type": bytes.first()});
        let mut edge = None;
        if bytes.first() == Some(&0x23) {
            edge = self.edges.receive(pressed);
            event["pressedBits"] = json!(pressed);
            event["pressEdge"] = json!(edge);
            // Retain only a bare, decoded uint32 bitmap. Extensions can contain private data.
            if pressed.is_some() && bytes.len() == 7 && bytes[1] == 8 {
                event["bytes"] = json!(bytes);
            }
        }
        (event, edge)
    }
}

const CLICK_SERVICE: u128 = 0x00000001_19ca_4651_86e5_fa29dcdd09d1;

fn is_controller_service(service: u128) -> bool {
    service == CLICK_SERVICE || service == uuid_from_u16(0xfc82).as_u128()
}

fn is_controller_notification(service: u128, characteristic: u128) -> bool {
    is_controller_service(service) && matches!(characteristic, CLICK_NOTIFY | CLICK_INDICATE)
}

pub async fn run(report_path: &std::path::Path) -> Result<Value, BleError> {
    let stop_path = report_path.with_extension("stop");
    if stop_path.exists() {
        return Err(BleError::Unavailable);
    }
    let adapter = ready_adapter().await?;
    let devices = input::discover_controllers(&adapter).await?;
    let mut pods: Vec<_> = devices
        .iter()
        .map(|(device_type, _)| PodReport::new(*device_type))
        .collect();
    let mut report = json!({"trainerControlWriterConstructed": false, "pods": []});
    if devices.is_empty() {
        report["error"] =
            json!("No advertising Zwift controllers found. Wake the controllers and retry.");
        return Ok(report);
    }
    let origin = Instant::now();
    let (outgoing, mut incoming) = mpsc::channel(512);
    let overflow = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut connections = Vec::new();
    for (index, ((_, peripheral), pod)) in devices.iter().zip(&mut pods).enumerate() {
        connections.push((peripheral.clone(), Vec::new(), None));
        let entry = connections.last_mut().unwrap();
        let setup = async {
            operation(peripheral.connect()).await?;
            operation(peripheral.discover_services()).await?;
            let characteristics = peripheral.characteristics();
            for characteristic in &characteristics {
                pod.characteristics.push(json!({
                    "uuid": characteristic.uuid.to_string(),
                    "service": characteristic.service_uuid.to_string(),
                    "properties": format!("{:?}", characteristic.properties)
                }));
                if let Some(field) = pod.info_field(characteristic) {
                    *field = operation(peripheral.read(characteristic))
                        .await
                        .ok()
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .map(|text| text.trim_matches(char::from(0)).chars().take(128).collect());
                }
            }
            let mut notifications = operation(peripheral.notifications()).await?;
            for characteristic in &characteristics {
                if is_controller_notification(
                    characteristic.service_uuid.as_u128(),
                    characteristic.uuid.as_u128(),
                ) && characteristic
                    .properties
                    .intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE)
                {
                    operation(peripheral.subscribe(characteristic)).await?;
                    entry.1.push(characteristic.clone());
                }
            }
            let sender = outgoing.clone();
            let overflow = overflow.clone();
            entry.2 = Some(tauri::async_runtime::spawn(async move {
                while let Some(notification) = notifications.next().await {
                    if !is_controller_notification(
                        notification.service_uuid.as_u128(),
                        notification.uuid.as_u128(),
                    ) {
                        continue;
                    }
                    match sender.try_send((index, origin.elapsed(), notification)) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            overflow.store(true, std::sync::atomic::Ordering::SeqCst);
                            break;
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                    }
                }
            }));
            pod.activate(&characteristics, origin, |rx, bytes, write_type| {
                operation(peripheral.write(rx, bytes, write_type))
            })
            .await
        }
        .await;
        if let Err(error) = setup {
            pod.error = Some(error);
            pod.activation_result = ActivationResult::Error;
            if let Some(task) = entry.2.take() {
                task.abort();
            }
        }
    }
    drop(outgoing);
    eprintln!(
        "Controller capture ready. Follow the announced single-button test. Maximum duration: ten minutes."
    );
    let start = Instant::now();
    let capture_started = origin.elapsed();
    let end = start + Duration::from_secs(600);
    let mut packets = Vec::new();
    let mut presses = Vec::new();
    let mut omitted_packets = 0_u64;
    let mut omitted_presses = 0_u64;
    loop {
        let remaining = end.saturating_duration_since(Instant::now());
        if remaining.is_zero() || stop_path.exists() {
            // Finish all already-received activation evidence before writing the report.
            incoming.close();
        }
        match tokio::time::timeout(remaining.min(Duration::from_millis(250)), incoming.recv()).await
        {
            Ok(Some((index, received, packet))) => {
                let pod = &mut pods[index];
                let pressed = pod.observe(received, &packet.value);
                let Some(elapsed) = received.checked_sub(capture_started) else {
                    continue;
                };
                let at_ms = elapsed.as_millis();
                let (event, edge) = pod.packet_summary(index, at_ms, &packet, pressed);
                if let Some(bits) = edge {
                    eprintln!("Controller {index} press bits={bits:#06x} at {at_ms} ms");
                    if presses.len() < 512 {
                        presses.push(json!({"podIndex": index, "side": pod.side, "bits": bits, "elapsedMs": at_ms}));
                    } else {
                        omitted_presses += 1;
                    }
                }
                if packets.len() < 512 {
                    packets.push(event);
                } else {
                    omitted_packets += 1;
                }
            }
            Ok(None) => break,
            Err(_) => continue,
        }
    }
    report["stoppedByRequest"] = json!(stop_path.exists());
    report["presses"] = json!(presses);
    report["omittedPackets"] = json!(omitted_packets);
    report["omittedPresses"] = json!(omitted_presses);
    report["captureElapsedMs"] = json!(start.elapsed().as_millis());
    report["packets"] = json!(packets);
    for ((_, peripheral), pod) in devices.iter().zip(&mut pods) {
        match operation(peripheral.is_connected()).await {
            Ok(connected) => pod.connected_at_capture_end = Some(connected),
            Err(error) => report["error"] = json!(error),
        }
    }
    if pods.iter().any(|pod| pod.error.is_some()) {
        report["error"] = json!("One or more controllers could not complete activation");
    }
    report["pods"] = json!(pods);
    let mut cleanup_error = None;
    for (peripheral, subscriptions, task) in connections {
        if let Some(task) = task {
            task.abort();
        }
        for characteristic in subscriptions {
            if let Err(error) = operation(peripheral.unsubscribe(&characteristic)).await {
                cleanup_error = Some(error);
            }
        }
        if let Err(error) = operation(peripheral.disconnect()).await {
            cleanup_error = Some(error);
        }
        if operation(peripheral.is_connected()).await.unwrap_or(true) {
            cleanup_error = Some(BleError::Transport);
        }
    }
    if overflow.load(std::sync::atomic::Ordering::SeqCst) {
        report["error"] = json!("Controller notification queue overflow; capture is incomplete");
    }
    if let Some(error) = cleanup_error {
        report["cleanupError"] = json!(error);
        report["error"] = json!("Controller disconnect could not be confirmed");
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn unknown_controller_reports_activation_evidence_and_omits_private_payloads() {
        let start = Duration::from_secs(1);
        let mut pod = PodReport::new(Some(0x42));
        pod.activation_started = Some(start);
        let mut packet = btleplug::api::ValueNotification {
            service_uuid: uuid_from_u16(0xfc82),
            uuid: "00000002-19ca-4651-86e5-fa29dcdd09d1".parse().unwrap(),
            value: vec![0x23, 8, 255, 255, 255, 255, 15],
        };
        pod.observe(Duration::ZERO, &packet.value);
        assert_eq!(json!(pod)["activationResult"], "no_response");
        let pressed = pod.observe(start, &packet.value);
        assert_eq!(json!(pod)["activationResult"], "accepted");
        assert_eq!(
            pod.packet_summary(2, 0, &packet, pressed).0["bytes"],
            json!(packet.value)
        );
        packet.value.extend_from_slice(b"\x12\x0eprivate-serial");
        let pressed = pod.observe(start, &packet.value);
        assert_eq!(pressed, Some(0));
        assert!(
            pod.packet_summary(2, 1, &packet, pressed)
                .0
                .get("bytes")
                .is_none()
        );
        packet.value = b"\xffprivate-challenge".to_vec();
        let pressed = pod.observe(start, &packet.value);
        let event = pod.packet_summary(2, 2, &packet, pressed).0;
        assert_eq!(event["podIndex"], 2);
        assert_eq!(event["type"], 255);
        assert!(event.get("bytes").is_none());
        pod.observe(start, &[0x23, 8, 255, 255, 255, 255, 15]);
        let result = json!(pod);
        assert_eq!(result["deviceType"], 0x42);
        assert!(result["side"].is_null());
        assert_eq!(result["activationResult"], "challenge");
        assert!(!result.to_string().contains("private"));
        assert!(result.get("address").is_none());
        assert!(result.get("serialNumber").is_none());
    }

    #[tokio::test]
    async fn inspection_writes_only_click_activation_even_with_a_trainer_control_point_present() {
        let mut c = Characteristic {
            service_uuid: uuid_from_u16(0x1826),
            uuid: uuid_from_u16(0x2ad9),
            properties: CharPropFlags::WRITE,
            descriptors: BTreeSet::new(),
        };
        let mut pod = PodReport::new(Some(0x42));
        let mut chars = BTreeSet::from([c.clone()]);
        let mut writes = Vec::new();
        let mut write = |target: &Characteristic, bytes: &'static [u8], _: WriteType| {
            writes.push((target.clone(), bytes));
            std::future::ready(Ok(()))
        };
        assert!(matches!(
            pod.activate(&chars, Instant::now(), &mut write).await,
            Err(BleError::Unsupported)
        ));
        c.uuid = "00000003-19ca-4651-86e5-fa29dcdd09d1".parse().unwrap();
        chars.insert(c.clone());
        assert!(matches!(
            pod.activate(&chars, Instant::now(), &mut write).await,
            Err(BleError::Unsupported)
        ));
        c.service_uuid = uuid_from_u16(0xfc82);
        chars.insert(c.clone());
        pod.activate(&chars, Instant::now(), &mut write)
            .await
            .unwrap();
        assert_eq!(writes, input::ACTIVATION.map(|bytes| (c.clone(), bytes)));
        assert_eq!(json!(pod)["activationResult"], "no_response");
    }

    #[test]
    fn only_public_device_information_is_read() {
        let mut pod = PodReport::new(None);
        let mut c = Characteristic {
            service_uuid: uuid_from_u16(0x180a),
            uuid: uuid_from_u16(0x2a25),
            properties: CharPropFlags::READ,
            descriptors: BTreeSet::new(),
        };
        for uuid in [0x2a25, 0x2a23, 0x2a50] {
            c.uuid = uuid_from_u16(uuid);
            assert!(pod.info_field(&c).is_none());
        }
        c.uuid = uuid_from_u16(0x2a24);
        *pod.info_field(&c).unwrap() = Some("Test controller".into());
        assert_eq!(json!(pod)["model"], "Test controller");
    }
}
