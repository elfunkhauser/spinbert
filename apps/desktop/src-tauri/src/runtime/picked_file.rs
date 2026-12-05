use super::AppError;
#[cfg(mobile)]
use super::ErrorCode;
use std::path::PathBuf;
use tauri_plugin_dialog::FilePath;

#[cfg(target_os = "ios")]
pub(super) mod ios_export;

#[cfg(mobile)]
pub(super) fn staging_directory(app: &tauri::AppHandle) -> Result<tempfile::TempDir, AppError> {
    use tauri::Manager;
    let stage = || {
        let cache = app.path().app_cache_dir().ok()?;
        std::fs::create_dir_all(&cache).ok()?;
        tempfile::tempdir_in(cache).ok()
    };
    stage().ok_or_else(|| {
        AppError::new(
            ErrorCode::Storage,
            "Could not stage a file in the app cache.",
        )
    })
}

#[cfg(desktop)]
pub(super) type PickedFile = PathBuf;

#[cfg(mobile)]
pub(super) struct PickedFile {
    pub(super) app: tauri::AppHandle,
    path: FilePath,
}

pub(super) fn picked_file(
    #[cfg_attr(desktop, allow(unused_variables))] app: &tauri::AppHandle,
    path: FilePath,
) -> Result<PickedFile, AppError> {
    #[cfg(desktop)]
    {
        path.into_path().map_err(|_| AppError::internal())
    }
    #[cfg(mobile)]
    Ok(PickedFile {
        app: app.clone(),
        path,
    })
}

pub(super) fn picked_filename(path: &PickedFile) -> Option<String> {
    #[cfg(mobile)]
    let path: PathBuf = path.path.clone().into_path().ok()?;
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[cfg(mobile)]
impl PickedFile {
    pub(super) fn with_file<T>(
        &self,
        options: &tauri_plugin_fs::OpenOptions,
        use_file: impl FnOnce(std::fs::File) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        use tauri_plugin_fs::FsExt;
        let fs = self.app.fs();
        let result = fs
            .open(self.path.clone(), options.clone())
            .and_then(use_file);
        #[cfg(target_os = "ios")]
        if matches!(&self.path, FilePath::Url(url) if url.scheme() == "file") {
            let _ = fs.stop_accessing_security_scoped_resource(self.path.clone());
        }
        result
    }

    #[cfg(target_os = "android")]
    pub(super) fn write_from(&self, source: &mut impl std::io::Read) -> Result<(), AppError> {
        self.with_file(
            tauri_plugin_fs::OpenOptions::new()
                .write(true)
                .truncate(true),
            |mut file| std::io::copy(source, &mut file).map(|_| ()),
        )
        .map_err(|_| {
            AppError::new(
                ErrorCode::Storage,
                "Could not write the selected document. Choose a writable destination and retry.",
            )
        })
    }
}
