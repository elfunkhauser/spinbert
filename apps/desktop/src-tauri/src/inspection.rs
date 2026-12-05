//! Explicit debug-only physical-device inspection through the production BLE adapter.
use crate::ble::{BleError, BleTransport, TransportEvent};
use crate::sensors::MeasurementProtocol;
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use training_core::ftms::{RecordAssembler, RecordOutcome};
use training_desktop::ElapsedClock;

// Only share product labels from Device Information; omit numeric identifiers.
fn product_label(value: Option<&str>) -> Option<&str> {
    value.filter(|v| {
        !v.is_empty()
            && v.len() <= 64
            && v.bytes()
                .all(|b| b.is_ascii_alphabetic() || b == b' ' || b == b'-')
    })
}

fn safe_value(info: &crate::ble::ConnectionInfo, value: &str) -> bool {
    let ids = info.serial_number.as_ref();
    let compact = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>()
    };
    let candidate = compact(value);
    [
        Some(info.device.id.as_str()),
        ids.and_then(|i| i.serial.as_deref()),
        ids.and_then(|i| i.system_id.as_deref()),
        ids.and_then(|i| i.address.as_deref()),
        ids.and_then(|i| i.peripheral_id.as_deref()),
    ]
    .into_iter()
    .flatten()
    .filter(|id| !id.is_empty())
    .all(|id| {
        let normalized = compact(id);
        !value
            .to_ascii_lowercase()
            .contains(&id.to_ascii_lowercase())
            && (normalized.is_empty() || !candidate.contains(&normalized))
    })
}

fn firmware_version(value: Option<&str>) -> Option<&str> {
    value.filter(|v| {
        v.contains('.')
            && v.len() <= 24
            && v.split('.').all(|part| {
                !part.is_empty() && part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit())
            })
    })
}

pub fn device_report(info: &crate::ble::ConnectionInfo) -> String {
    let raw = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) if !bytes.is_empty() && bytes.len() <= 8 => bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" "),
        Some(_) => "Invalid length".into(),
        None => "Unavailable".into(),
    };
    use btleplug::api::bleuuid::uuid_from_u16;
    let known: Vec<_> = crate::sensors::PROTOCOLS
        .into_iter()
        .map(|p| p.uuids().0)
        .chain([0x1800, 0x1801, 0x180a, 0x180f])
        .map(|id| uuid_from_u16(id).to_string())
        .collect();
    let mut services = Vec::new();
    let mut custom = 0;
    for uuid in &info.device.advertised_services {
        if known.iter().any(|id| id.eq_ignore_ascii_case(uuid)) {
            if safe_value(info, uuid) {
                services.push(uuid.clone());
            }
        } else {
            custom += 1;
        }
    }
    if custom > 0 {
        services.push(format!("{custom} custom services"));
    }
    let fields = [
        (
            "Manufacturer",
            product_label(info.manufacturer.as_deref())
                .unwrap_or_default()
                .into(),
        ),
        (
            "Source",
            if info.device.simulated {
                "Simulator"
            } else {
                "Bluetooth"
            }
            .into(),
        ),
        ("Advertised services", services.join(", ")),
        (
            "Model",
            product_label(info.model.as_deref())
                .unwrap_or_default()
                .into(),
        ),
        (
            "Firmware",
            firmware_version(info.firmware.as_deref())
                .unwrap_or_default()
                .into(),
        ),
        (
            "FTMS feature (2ACC, little endian)",
            raw(info.feature_bytes.as_deref()),
        ),
        (
            "Power range (2AD8)",
            raw(info.supported_power_range_bytes.as_deref()),
        ),
        (
            "Resistance range (2AD6)",
            raw(info.supported_resistance_range_bytes.as_deref()),
        ),
        (
            "Inclination range (2AD5)",
            raw(info.supported_inclination_range_bytes.as_deref()),
        ),
    ];
    fields
        .into_iter()
        .map(|(label, value)| {
            let safe = if !value.is_empty() && safe_value(info, &value) {
                &value
            } else {
                "Unavailable"
            };
            format!("{label}: {safe}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn run(directory: &Path) -> Result<Value, BleError> {
    eprintln!("Device inspection: initialize Bluetooth adapter");
    let origin = ElapsedClock::now();
    let mut transport = BleTransport::new(directory).await?;
    transport.inspect_power = true;
    eprintln!("Device inspection: scan FTMS services");
    let mut devices = transport.scan().await?;
    devices.retain(|device| {
        device
            .advertised_protocols
            .contains(&MeasurementProtocol::Ftms)
    });
    // Never auto-select among several actual devices.
    if devices.len() != 1 {
        return Err(BleError::DeviceNotFound);
    }
    let id = devices[0].id.clone();
    let (events, mut incoming) = mpsc::channel(64);
    let mut report = json!({"scanCount": 1, "controlWrites": 0, "rounds": []});
    for generation in 1..=2 {
        eprintln!("Device inspection: connect round {generation}");
        let mut info = match transport
            .connect(&id, generation, origin, events.clone(), true, None)
            .await
        {
            Ok(info) => info,
            Err(error) => {
                report["error"] = json!(error);
                report["failedStage"] = json!("connect");
                return Ok(report);
            }
        };
        let mut assembler = RecordAssembler::with_layout(crate::compatibility::layout(&info));
        report["deviceReport"] = json!(device_report(&info));
        info.manufacturer = product_label(info.manufacturer.as_deref())
            .filter(|v| safe_value(&info, v))
            .map(str::to_owned);
        info.model = product_label(info.model.as_deref())
            .filter(|v| safe_value(&info, v))
            .map(str::to_owned);
        info.firmware = firmware_version(info.firmware.as_deref())
            .filter(|v| safe_value(&info, v))
            .map(str::to_owned);
        info.device.name = "Selected FTMS trainer".into();
        info.device.id.clear();
        let end = Instant::now() + Duration::from_secs(if generation == 1 { 60 } else { 5 });
        let mut packets = 0;
        let mut powers = 0;
        let mut malformed = 0;
        let mut flags = std::collections::BTreeSet::new();
        let mut intervals = Vec::new();
        let mut previous = None;
        let mut examples = Vec::new();
        let mut samples = Vec::new();
        let mut cycling_power_samples = Vec::new();
        let mut failure = None;
        eprintln!(
            "Device inspection: read-only capture started for {} seconds",
            if generation == 1 { 60 } else { 5 }
        );
        while let Some(remaining) = end.checked_duration_since(Instant::now()) {
            match tokio::time::timeout(remaining, incoming.recv()).await {
                Ok(Some(TransportEvent::Notification {
                    generation: event_generation,
                    received_at_ms,
                    bytes,
                    ..
                })) if event_generation == generation => {
                    packets += 1;
                    if samples.len() < 512 {
                        samples.push(json!({"receivedAtMs": received_at_ms, "bytes": bytes}));
                    }
                    if let Some(last) = previous {
                        intervals.push(received_at_ms - last);
                    }
                    previous = Some(received_at_ms);
                    if bytes.len() >= 2 {
                        flags.insert(u16::from_le_bytes([bytes[0], bytes[1]]));
                    }
                    if examples.len() < 3 {
                        examples.push(
                            bytes
                                .iter()
                                .map(|byte| format!("{byte:02X}"))
                                .collect::<Vec<_>>()
                                .join(" "),
                        );
                    }
                    match assembler.push(received_at_ms, &bytes) {
                        RecordOutcome::Complete(record) if record.power.is_some() => powers += 1,
                        RecordOutcome::Rejected(_) => malformed += 1,
                        _ => {}
                    }
                }
                Ok(Some(TransportEvent::DiagnosticNotification {
                    generation: event_generation,
                    received_at_ms,
                    bytes,
                    ..
                })) if event_generation == generation => {
                    if cycling_power_samples.len() < 512 {
                        cycling_power_samples
                            .push(json!({"receivedAtMs": received_at_ms, "bytes": bytes}));
                    }
                }
                Ok(Some(TransportEvent::Disconnected {
                    generation: event_generation,
                    error,
                    ..
                })) if event_generation == generation => {
                    failure = Some(error.unwrap_or(BleError::Transport));
                    break;
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        if let Err(error) = transport.disconnect().await {
            failure = Some(error);
        }
        report["rounds"].as_array_mut().unwrap().push(json!({"generation": generation, "connection": info, "notifications": packets, "powerRecords": powers, "malformed": malformed, "flags": flags, "intervalMs": intervals, "synthetic": false, "packetExamples": examples, "samples": samples, "cyclingPowerSamples": cycling_power_samples}));
        if let Some(error) = failure {
            report["error"] = json!(error);
            report["failedStage"] = json!("receive_or_disconnect");
            return Ok(report);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_identifiers_and_custom_services_never_enter_the_shareable_fields() {
        let mut info = crate::simulator::info();
        info.serial_number = Some(crate::ble::DeviceIdentifiers {
            serial: Some("12.34.56".into()),
            address: Some("AB:CD:EF:AB:CD:EF".into()),
            system_id: Some("0011223344556677".into()),
            peripheral_id: None,
        });
        info.firmware = Some("12.34.56".into());
        info.model = Some("Trainer-ABCDEFABCDEF".into());
        info.feature_bytes = Some(vec![0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77]);
        info.device
            .advertised_services
            .push("cd586e35-3865-46ca-b125-67cff21beb6e".into());
        let report = device_report(&info);
        for private in [
            "12.34.56",
            "ABCDEFABCDEF",
            "00 11 22 33 44 55 66 77",
            "cd586e35",
        ] {
            assert!(!report.contains(private), "{report}");
        }
        assert!(report.contains("1 custom services"));
    }

    #[test]
    fn shareable_report_uses_metadata_and_withholds_embedded_identifiers() {
        let mut info = crate::simulator::info();
        info.device.id = "private-install-id".into();
        info.manufacturer = Some("Example Equipment".into());
        info.model = Some("Unit ZX93Q7".into());
        info.serial_number = Some(crate::ble::DeviceIdentifiers {
            serial: Some("privateSerial".into()),
            ..Default::default()
        });
        info.firmware = Some("1.20".into());
        for name in ["Lukas Home Trainer", "Unit ZX93Q7"] {
            info.device.name = name.into();
            let report = device_report(&info);
            for private in [name, "Unit ZX93Q7", "private", "rssi", "powerWatts"] {
                assert!(!report.contains(private));
            }
        }
        info.model = Some("Model-privateSERIAL".into());
        assert!(!device_report(&info).contains("privateSERIAL"));
        info.model = Some("Smart Bike".into());
        let report = device_report(&info);
        assert!(report.contains("Manufacturer: Example Equipment"));
        assert!(report.contains("Model: Smart Bike"));
        assert!(report.contains("Firmware: 1.20"));
        assert!(report.contains("00001826-0000-1000-8000-00805f9b34fb"));
        assert!(report.contains("Power range (2AD8): 32 00 58 02 01 00"));
    }
}
