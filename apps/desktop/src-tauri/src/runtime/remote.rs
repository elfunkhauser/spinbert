use super::*;
use crate::ble::input::InputEvent;

#[tauri::command]
pub async fn connect_remote(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
    on_input: Channel<InputEvent>,
    device_ids: Option<(Option<String>, String)>,
) -> Result<(), AppError> {
    if training_core::workout::check_id(&id).is_err() {
        return Err(AppError::new(
            ErrorCode::Cancelled,
            "Invalid remote registration.",
        ));
    }
    match &mut *runtime.transport().await? {
        Transport::Native(transport) => {
            #[cfg(target_os = "android")]
            crate::android::check_bluetooth_permissions()?;
            transport
                .connect_input(id, on_input, device_ids)
                .await
                .map_err(|message| {
                    AppError::new(
                        ErrorCode::Bluetooth(crate::ble::BleError::Unsupported),
                        message,
                    )
                })
        }
        Transport::Simulated(_) => Err(AppError::new(
            ErrorCode::Cancelled,
            "Physical controllers are disabled in the simulator.",
        )),
    }
}
#[tauri::command]
pub async fn disconnect_remote(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
) -> Result<(), AppError> {
    if let Some(Transport::Native(transport)) = runtime.transport.lock().await.as_mut() {
        transport.disconnect_input_owner(&id).await?;
    }
    Ok(())
}
