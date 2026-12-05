use super::AppError;
#[cfg(not(target_os = "android"))]
use super::ErrorCode;
#[cfg(target_os = "ios")]
use super::picked_file;
#[cfg(not(target_os = "ios"))]
use super::picked_file::{PickedFile, picked_file, picked_filename};

#[cfg(not(target_os = "android"))]
pub(super) type ExportPath = std::path::PathBuf;
#[cfg(target_os = "android")]
pub(super) type ExportPath = PickedFile;

/// Save an export through the platform picker. `None` means the user cancelled.
pub(super) async fn save_export(
    app: &tauri::AppHandle,
    #[cfg_attr(target_os = "ios", allow(unused_variables))] filter_name: impl Into<String>,
    #[cfg_attr(target_os = "ios", allow(unused_variables))] extension: &str,
    default_name: &str,
    write: impl AsyncFnOnce(ExportPath) -> Result<(), AppError>,
) -> Result<Option<String>, AppError> {
    #[cfg(target_os = "ios")]
    {
        let staged = picked_file::staging_directory(app)?;
        let source = staged.path().join(default_name);
        write(source.clone()).await?;
        picked_file::ios_export::pick_destination(app, source).await
    }
    #[cfg(not(target_os = "ios"))]
    {
        let Some((path, filename)) =
            choose_save_path(app, filter_name, extension, default_name).await?
        else {
            return Ok(None);
        };
        write(path).await?;
        Ok(Some(filename))
    }
}

#[cfg(not(target_os = "ios"))]
async fn choose_save_path(
    app: &tauri::AppHandle,
    filter_name: impl Into<String>,
    extension: &str,
    default_name: &str,
) -> Result<Option<(PickedFile, String)>, AppError> {
    use tauri_plugin_dialog::DialogExt;
    let (send, result) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter(filter_name, &[extension])
        .set_file_name(default_name)
        .save_file(move |path| {
            let _ = send.send(path);
        });
    let Some(path) = result.await.map_err(|_| AppError::internal())? else {
        return Ok(None);
    };
    let path = picked_file(app, path)?;
    let filename = picked_filename(&path).unwrap_or_else(|| default_name.to_owned());
    Ok(Some((path, filename)))
}
pub(super) async fn write_export(
    path: ExportPath,
    bytes: Vec<u8>,
    #[cfg_attr(target_os = "android", allow(unused_variables))] extension: &'static str,
) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(not(target_os = "android"))]
        {
            training_desktop::file_export::write_atomic(&path, &bytes, extension)
                .map_err(|message| AppError::new(ErrorCode::Storage, message))
        }
        #[cfg(target_os = "android")]
        path.write_from(&mut bytes.as_slice())
    })
    .await
    .map_err(|_| AppError::internal())?
}
