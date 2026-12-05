use super::*;
#[cfg(desktop)]
use tauri::Manager;

#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum StorageTransferResult {
    Cancelled,
    Saved {
        filename: String,
    },
    Restored {
        recovery_file: String,
        reconnect_required: bool,
    },
}
#[tauri::command]
pub async fn backup_activities(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<StorageTransferResult, AppError> {
    let store = history::store(&runtime)?;
    let Some(filename) = save_export(
        &app,
        "Training backup",
        "sqlite",
        "training-backup.sqlite",
        async |path| {
            #[cfg(not(target_os = "android"))]
            {
                store.backup(path).await.map_err(history_error)
            }
            #[cfg(target_os = "android")]
            {
                let staged = picked_file::staging_directory(&app)?;
                let source = staged.path().join("backup.sqlite");
                store.backup(source.clone()).await.map_err(history_error)?;
                tauri::async_runtime::spawn_blocking(move || {
                    let _staged = staged;
                    let mut file = std::fs::File::open(source).map_err(|_| staging_error())?;
                    path.write_from(&mut file)
                })
                .await
                .map_err(|_| AppError::internal())?
            }
        },
    )
    .await?
    else {
        return Ok(StorageTransferResult::Cancelled);
    };
    Ok(StorageTransferResult::Saved { filename })
}
#[tauri::command]
pub async fn restore_activities(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<StorageTransferResult, AppError> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};
    let service = runtime
        .service()?
        .ok_or_else(|| history_error(training_desktop::storage::StoreError::Closed))?;
    let store = service
        .store
        .as_ref()
        .ok_or_else(|| history_error(training_desktop::storage::StoreError::Closed))?;
    let Some(path) = workout_files::pick_file(&app, "Training backup", "sqlite").await? else {
        return Ok(StorageTransferResult::Cancelled);
    };
    #[cfg(desktop)]
    let candidate = store.prepare_restore(path).await.map_err(history_error)?;
    #[cfg(mobile)]
    let candidate = {
        use std::io::Read;
        use training_desktop::storage::{
            StoreError,
            backup::{CANDIDATE_FILE, MAX_BYTES},
        };
        let staged = picked_file::staging_directory(&path.app)?;
        store
            .prepare_restore_with(move || {
                let copy_error =
                    StoreError::Transfer("Could not copy the selected backup to the app cache.");
                let mut target = std::fs::File::create(staged.path().join(CANDIDATE_FILE))
                    .map_err(|_| copy_error)?;
                let bytes = path
                    .with_file(tauri_plugin_fs::OpenOptions::new().read(true), |file| {
                        std::io::copy(&mut file.take(MAX_BYTES + 1), &mut target)
                    })
                    .map_err(|_| copy_error)?;
                if bytes == 0 || bytes > MAX_BYTES {
                    return Err(StoreError::Transfer(
                        "Choose a SQLite backup no larger than 1 GiB.",
                    ));
                }
                Ok(staged)
            })
            .await
            .map_err(history_error)?
    };
    let (send, result) = tokio::sync::oneshot::channel();
    #[cfg(desktop)]
    let window = app
        .get_webview_window("main")
        .ok_or_else(AppError::internal)?;
    let dialog = app.dialog().message("Restore replaces all local activities, measurements, workouts and their saved targets, device settings and athlete settings, including FTP and heart-rate zones. Older backups may contain no saved workouts, workout targets or athlete settings. A private copy of the current data will be kept for recovery. Exported files and your color theme stay unchanged. Finish saving any current ride first.");
    #[cfg(desktop)]
    let dialog = dialog.parent(&window);
    dialog.title("Replace local training data?")
        .buttons(MessageDialogButtons::OkCancelCustom("Replace from backup".into(), "Keep current data".into()))
        .show_with_result(move |choice| { let _ = send.send(matches!(choice, MessageDialogResult::Custom(label) if label == "Replace from backup")); });
    if !result.await.map_err(|_| AppError::internal())? {
        return Ok(StorageTransferResult::Cancelled);
    }
    let recovery = service
        .restore(candidate)
        .await
        .map_err(|message| AppError::new(ErrorCode::Storage, message))?;
    let weight = store
        .athlete_settings_at(utc_ms()?)
        .await
        .map_err(history_error)?
        .and_then(|settings| settings.snapshot().body_weight_kg);
    runtime.recording_action(Action::BodyWeight(weight)).await?;
    // Reconnecting reloads restored wheel settings and starts fresh sensor generations.
    let _ = runtime.disconnect().await;
    Ok(StorageTransferResult::Restored {
        recovery_file: recovery.to_string_lossy().into_owned(),
        reconnect_required: true,
    })
}

#[cfg(target_os = "android")]
fn staging_error() -> AppError {
    AppError::new(
        ErrorCode::Storage,
        "Could not stage the backup in the app cache.",
    )
}
