//! Allowlisted, frozen support snapshot. Never serialize the runtime wholesale.
use super::*;
use serde_json::{Value, json};

const MAX_BYTES: usize = 16 * 1024;
fn report(state: &SessionState) -> Result<String, AppError> {
    let core = state.core.snapshot();
    let sensors = state.sensors.statuses();
    let recording = state.recording.as_ref().map(|service| service.status());
    let mut errors = Vec::<Value>::new();
    for code in state
        .error
        .iter()
        .chain(state.recording_error.iter())
        .map(|e| e.code.clone())
        .chain(core.diagnostic.iter().map(|_| ErrorCode::Protocol))
        .chain(
            sensors
                .iter()
                .filter_map(|s| s.error.map(ErrorCode::Bluetooth)),
        )
        .chain(
            recording
                .iter()
                .filter_map(|r| r.error_kind.map(ErrorCode::from)),
        )
    {
        let category = serde_json::to_value(code).map_err(|_| AppError::internal())?;
        if !errors.contains(&category) {
            errors.push(category);
        }
    }
    let recording = recording.map(|r| {
        json!({
            "state": r.state,
            "storage": r.storage,
            "sleepPrevention": r.sleep_prevention,
            "pendingFragments": r.pending_fragments,
            "pendingEvents": r.pending_events,
            "recoveredActivities": r.recovered_activities,
        })
    });
    let value = json!({
        "schemaVersion": 1,
        "appVersion": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "debugBuild": cfg!(debug_assertions),
        "errorCategories": errors,
        "trainer": {
            "connection": format!("{:?}", core.connection).to_lowercase(),
            "freshness": format!("{:?}", core.freshness).to_lowercase(),
            "receivedPackets": core.received_packets.to_string(),
            "protocolErrors": core.diagnostic_count.to_string(),
        },
        "sensors": {
            "tracked": sensors.len(),
            "connected": sensors.iter().filter(|s| s.connected).count(),
            "connecting": sensors.iter().filter(|s| s.connecting).count(),
            "connectionGenerationsObserved": sensors.iter().filter_map(|s| s.generation.parse::<u64>().ok()).fold(0u64, u64::saturating_add).to_string(),
            "protocolErrors": sensors.iter().filter_map(|s| s.protocol_errors.parse::<u64>().ok()).fold(0u64, u64::saturating_add).to_string(),
        },
        "recording": recording,
        "scope": "Current process snapshot only. No historical error log or raw training data."
    });
    let output = serde_json::to_string_pretty(&value).map_err(|_| AppError::internal())?;
    if output.len() > MAX_BYTES {
        return Err(AppError::internal());
    }
    Ok(output)
}

#[tauri::command]
pub fn device_report(runtime: tauri::State<'_, Arc<SessionRuntime>>) -> Result<String, AppError> {
    let state = runtime.lock()?;
    let reports = state.sensors.device_reports();
    if reports.is_empty() {
        return Err(AppError::new(
            ErrorCode::Bluetooth(crate::ble::BleError::DeviceNotFound),
            "Connect a trainer or sensor, then try again.",
        ));
    }
    Ok(reports.join("\n\n"))
}

#[tauri::command]
pub fn preview_diagnostics(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<String, AppError> {
    let mut state = runtime.lock()?;
    let output = report(&state)?;
    state.diagnostic_preview = Some(output.clone());
    Ok(output)
}
#[tauri::command]
pub async fn export_diagnostics(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    preview: String,
) -> Result<Option<String>, AppError> {
    if preview.len() > MAX_BYTES || runtime.lock()?.diagnostic_preview.as_deref() != Some(&preview)
    {
        return Err(AppError::new(
            ErrorCode::Internal,
            "Refresh the diagnostic preview before exporting.",
        ));
    }
    save_export(
        &app,
        "Private diagnostics",
        "json",
        "training-diagnostics.json",
        |path| write_export(path, preview.into_bytes(), "json"),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adversarial_error_messages_and_identifiers_never_reach_report() {
        let secret = "token=secret /Users/private/ride.fit AA:BB:CC:DD:EE:FF serial-123 power=999";
        let mut state = SessionState {
            recording_error: Some(AppError::new(ErrorCode::Storage, secret)),
            primary_device: Some(secret.into()),
            ..SessionState::default()
        };
        state.core.begin_connection(0).unwrap();
        let generation = state.sensors.begin(secret).unwrap();
        let mut info = crate::simulator::info();
        info.device.id = secret.into();
        info.device.name = secret.into();
        info.firmware = Some(secret.into());
        info.model = Some(secret.into());
        info.manufacturer = Some(secret.into());
        info.serial_number = Some(crate::ble::DeviceIdentifiers {
            serial: Some(secret.into()),
            ..Default::default()
        });
        state.ingest(TransportEvent::Connected {
            requested_at_ms: 0,
            connected_at_ms: 0,
            generation,
            info: Box::new(info),
        });
        // ingest clears the transport error; restore an adversarial message for projection.
        state.error = Some(AppError::new(
            ErrorCode::Bluetooth(crate::ble::BleError::Timeout),
            secret.repeat(100_000),
        ));
        let output = report(&state).unwrap();
        assert!(output.len() < MAX_BYTES);
        for private in [
            "secret",
            "/Users",
            "AA:BB",
            "serial-123",
            "999",
            "message",
            "deviceId",
        ] {
            assert!(!output.contains(private), "{private}");
        }
        let value: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(
            value["errorCategories"],
            json!([{"type":"bluetooth","reason":"timeout"},{"type":"storage"}])
        );
        assert_eq!(value["sensors"]["connected"], 1);
        assert!(value["recording"].is_null());
    }
}
