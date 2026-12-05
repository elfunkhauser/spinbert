use super::*;

#[tauri::command]
pub async fn set_wheel_circumference(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    device_id: String,
    millimeters: Option<u16>,
) -> Result<RecordingStatus, AppError> {
    let value = millimeters
        .map(training_core::revolutions::WheelCircumference::from_mm)
        .transpose()
        .map_err(|_| {
            AppError::new(
                ErrorCode::Protocol,
                "Enter a whole-number circumference between 1 and 10000 mm, or clear the setting.",
            )
        })?;
    runtime
        .recording_action(Action::Circumference { device_id, value })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::Manager;
    #[tokio::test]
    async fn invalid_native_values_leave_saved_and_active_settings_unchanged() {
        use training_core::{
            csc::CscMeasurement,
            revolutions::{CounterReading, WheelCircumference},
            sources::{Channel, Measurement, SourceId},
        };
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().to_owned()).await;
        let service = runtime.lock().unwrap().recording.clone().unwrap();
        let source = SourceId {
            device_id: "wheel".into(),
            channel: Channel::Csc,
        };
        let at_ms = runtime.origin.elapsed().as_millis() as u64;
        service.note(crate::recording_service::SourceInput::Connected {
            source: source.clone(),
            generation: 1,
            at_ms,
        });
        service.note(crate::recording_service::SourceInput::Data {
            source,
            generation: 1,
            at_ms,
            measurement: Measurement::Csc(CscMeasurement {
                wheel: Some(CounterReading {
                    revolutions: 1,
                    event_time: 0,
                }),
                crank: None,
            }),
        });
        service
            .action(Action::Circumference {
                device_id: "wheel".into(),
                value: Some(WheelCircumference::from_mm(2100).unwrap()),
            })
            .await
            .unwrap();
        let app = tauri::test::mock_builder()
            .manage(runtime)
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        for millimeters in [0, 10001] {
            let error = set_wheel_circumference(
                app.state::<Arc<SessionRuntime>>(),
                "wheel".into(),
                Some(millimeters),
            )
            .await
            .unwrap_err();
            assert!(matches!(error.code, ErrorCode::Protocol));
            assert_eq!(
                service.status().wheel_settings[0].circumference_mm,
                Some(2100)
            );
            assert_eq!(
                service
                    .store
                    .as_ref()
                    .unwrap()
                    .circumference("wheel".into())
                    .await
                    .unwrap()
                    .unwrap()
                    .mm(),
                2100
            );
        }
    }
}
