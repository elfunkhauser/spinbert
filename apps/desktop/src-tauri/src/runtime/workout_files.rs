//! Frozen conversion previews. Only native dialogs supply filesystem paths.
use super::workouts::store;
use super::*;
use serde::{Deserialize, Serialize};
use std::io::Read;
use training_core::workout::{MAX_DOCUMENT_BYTES, Workout, check_id};
use training_desktop::workout_conversion::{ConversionNotice, WorkoutSource};
use training_desktop::{
    workout_document::WorkoutDocument,
    workout_fit::{self, FitWorkoutError},
    workout_zwo::{self, ZwoError},
};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkoutFileFormat {
    Zwo,
    Fit,
}
impl WorkoutFileFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Zwo => "zwo",
            Self::Fit => "fit",
        }
    }
}
#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(
    tag = "format",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkoutFileExport {
    Zwo {},
    Fit { ramp_interval_ms: u32 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkoutFileDirection {
    Import,
    Export,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutFilePreview {
    pub id: String,
    pub direction: WorkoutFileDirection,
    pub format: WorkoutFileFormat,
    pub name: String,
    pub filename: String,
    pub ftp_watts: Option<u32>,
    pub sequence: String,
    pub workout: workouts::WorkoutPreview,
    pub notices: Vec<ConversionNotice>,
}
#[derive(Debug, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkoutFileResult {
    Cancelled,
    Imported { name: String },
    Exported { filename: String },
}
enum Content {
    Import(Workout),
    Export(Vec<u8>),
}
pub(super) struct Pending {
    preview: WorkoutFilePreview,
    content: Content,
}
fn error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::Protocol, message)
}
fn conversion_error(cause: ZwoError) -> AppError {
    error(match cause {
        ZwoError::ResolutionRequired => {
            "Resolve the workout with athlete settings before converting its power targets.".into()
        }
        ZwoError::TooLarge => {
            "This conversion exceeds the supported file or interval limit.".into()
        }
        ZwoError::Malformed => "This is not a valid supported UTF-8 ZWO workout.".into(),
        ZwoError::Unsupported { field } => {
            format!("ZWO cannot preserve this field in the supported subset: {field}.")
        }
        ZwoError::Precision { field } => format!(
            "{field} must use exact decimal values within millisecond or 0.01% FTP precision. No value was rounded."
        ),
        ZwoError::InvalidWorkout(_) => {
            "This ZWO workout violates supported interval, target or repetition limits.".into()
        }
    })
}
fn fit_error(cause: FitWorkoutError) -> AppError {
    error(match cause {
        FitWorkoutError::TooLarge => {
            "FIT exceeds the file/2048-step limit. For ramps, review a coarser sampling interval."
                .into()
        }
        FitWorkoutError::InvalidIdentity => "The current date cannot be represented in FIT.".into(),
        FitWorkoutError::ResolutionRequired => {
            "Resolve the workout with athlete settings before converting zones or ramps.".into()
        }
        FitWorkoutError::Unsupported { step_id, field } => format!(
            "FIT conversion rejected {}: {field}.",
            step_id.as_deref().unwrap_or("workout")
        ),
        FitWorkoutError::Encoding => "The proposed FIT file could not be encoded.".into(),
        FitWorkoutError::Malformed => {
            "This is not a complete, checksum-valid supported FIT Workout file.".into()
        }
        FitWorkoutError::InvalidWorkout(_) => {
            "The FIT workout violates supported interval, target or repetition limits.".into()
        }
    })
}
fn begin(runtime: &SessionRuntime, id: &str) -> Result<(), AppError> {
    if check_id(id).is_err() {
        return Err(error("Invalid file preview identity."));
    }
    runtime.lock()?.workout_file = None;
    Ok(())
}
fn approved<'a>(
    state: &'a SessionState,
    id: &str,
    accept_changes: bool,
) -> Result<&'a Pending, AppError> {
    let pending = state
        .workout_file
        .as_ref()
        .filter(|pending| pending.preview.id == id)
        .ok_or_else(|| error("The file preview changed. Review it again before continuing."))?;
    if !pending.preview.notices.is_empty() && !accept_changes {
        return Err(error(
            "Review and accept every displayed conversion change before continuing.",
        ));
    }
    Ok(pending)
}
fn finish(runtime: &SessionRuntime, id: &str) -> Result<(), AppError> {
    let mut state = runtime.lock()?;
    if state
        .workout_file
        .as_ref()
        .is_some_and(|pending| pending.preview.id == id)
    {
        state.workout_file = None;
    }
    Ok(())
}
fn sequence(workout: &Workout, nodes: &[training_core::workout::Node]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            training_core::workout::Node::Step(index) => {
                workouts::interval_label(&workout.steps()[index.get()].label, index.get())
            }
            training_core::workout::Node::Repeat {
                count, children, ..
            } => format!("Repeat {count} times ({})", sequence(workout, children)),
        })
        .collect::<Vec<_>>()
        .join(" → ")
}
async fn load_import(
    runtime: &SessionRuntime,
    id: String,
    revision: String,
    path: PickedFile,
    format: WorkoutFileFormat,
) -> Result<WorkoutFilePreview, AppError> {
    workouts::require_user_workout_id(&revision)?;
    let filename =
        picked_filename(&path).unwrap_or_else(|| format!("workout.{}", format.extension()));
    let (workout, notices) = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(desktop)]
        let bytes = {
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(format.extension()))
            {
                return Err(error(format!(
                    "Choose a .{} workout file.",
                    format.extension()
                )));
            }
            if !std::fs::metadata(&path)
                .map_err(|_| error("The selected workout could not be opened."))?
                .is_file()
            {
                return Err(error("Choose a regular local workout file."));
            }
            let file = std::fs::File::open(path)
                .map_err(|_| error("The selected workout could not be opened."))?;
            read_workout(file).map_err(|_| error("The workout file could not be read."))?
        };
        #[cfg(mobile)]
        let bytes = path
            .with_file(tauri_plugin_fs::OpenOptions::new().read(true), read_workout)
            .map_err(|_| error("The selected workout could not be read."))?;
        match format {
            WorkoutFileFormat::Zwo => workout_zwo::decode(&bytes, revision)
                .map(|value| (value.workout, value.notices))
                .map_err(conversion_error),
            WorkoutFileFormat::Fit => workout_fit::decode(&bytes, revision)
                .map(|value| (value.workout, value.notices))
                .map_err(fit_error),
        }
    })
    .await
    .map_err(|_| AppError::internal())??;
    WorkoutDocument::encode_json(&workout)
        .map_err(|_| error("This imported workout is too large to save."))?;
    let preview = WorkoutFilePreview {
        id,
        direction: WorkoutFileDirection::Import,
        format,
        name: workout.header().name.clone(),
        filename,
        ftp_watts: None,
        sequence: sequence(&workout, workout.nodes()),
        workout: workouts::project_workout(&workout),
        notices,
    };
    runtime.lock()?.workout_file = Some(Pending {
        preview: preview.clone(),
        content: Content::Import(workout),
    });
    Ok(preview)
}
fn read_workout(file: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((MAX_DOCUMENT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) async fn pick_file(
    app: &tauri::AppHandle,
    label: &str,
    extension: &str,
) -> Result<Option<PickedFile>, AppError> {
    use tauri_plugin_dialog::DialogExt;
    let (send, result) = tokio::sync::oneshot::channel();
    let dialog = app.dialog().file().add_filter(label, &[extension]);
    #[cfg(target_os = "ios")]
    let dialog = dialog.set_file_access_mode(tauri_plugin_dialog::FileAccessMode::Scoped);
    dialog.pick_file(move |path| {
        let _ = send.send(path);
    });
    result
        .await
        .map_err(|_| AppError::internal())?
        .map(|path| picked_file(app, path))
        .transpose()
}

#[tauri::command]
pub async fn preview_workout_import(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
    revision: String,
    format: WorkoutFileFormat,
) -> Result<Option<WorkoutFilePreview>, AppError> {
    begin(&runtime, &id)?;
    store(&runtime)?;
    let label = format!("{} workout", format.extension().to_uppercase());
    let Some(path) = pick_file(&app, &label, format.extension()).await? else {
        return Ok(None);
    };
    load_import(&runtime, id, revision, path, format)
        .await
        .map(Some)
}
async fn encode_for_export<T, E: PartialEq>(
    runtime: &SessionRuntime,
    workout: &Workout,
    workout_id: String,
    id: &str,
    encode: impl Fn(WorkoutSource<'_>) -> Result<T, E>,
    resolution_required: E,
    map_error: impl Fn(E) -> AppError,
) -> Result<(T, Option<u32>), AppError> {
    match encode(WorkoutSource::Authored(workout)) {
        Ok(output) => Ok((output, None)),
        Err(cause) if cause == resolution_required => {
            let plan = workout_execution::resolve_saved_workout(
                runtime,
                workout_id,
                id.into(),
                false,
                vec![],
                None,
            )
            .await?;
            let output = encode(WorkoutSource::Resolved(&plan)).map_err(map_error)?;
            Ok((output, plan.settings().snapshot().ftp_watts))
        }
        Err(cause) => Err(map_error(cause)),
    }
}

#[tauri::command]
pub async fn preview_workout_export(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
    workout_id: String,
    options: WorkoutFileExport,
) -> Result<WorkoutFilePreview, AppError> {
    begin(&runtime, &id)?;
    let workout = store(&runtime)?
        .workout_revision(workout_id.clone())
        .await
        .map_err(|_| error("The saved workout could not be loaded."))?
        .ok_or_else(|| error("Reload the workout library before exporting."))?;
    let (format, bytes, notices, ftp_watts, converted) = match options {
        WorkoutFileExport::Zwo {} => {
            let (output, ftp) = encode_for_export(
                &runtime,
                &workout,
                workout_id,
                &id,
                workout_zwo::encode,
                ZwoError::ResolutionRequired,
                conversion_error,
            )
            .await?;
            let converted = workout_zwo::decode(output.xml.as_bytes(), id.clone())
                .map_err(conversion_error)?
                .workout;
            (
                WorkoutFileFormat::Zwo,
                output.xml.into_bytes(),
                output.notices,
                ftp,
                converted,
            )
        }
        WorkoutFileExport::Fit { ramp_interval_ms } => {
            use std::hash::BuildHasher;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| error("Check the computer's date before FIT export."))?;
            let identity = workout_fit::FileIdentity {
                serial_number: (std::collections::hash_map::RandomState::new().hash_one(&id)
                    as u32)
                    .max(1),
                created_unix_seconds: i64::try_from(now.as_secs())
                    .map_err(|_| error("The current date is outside FIT limits."))?,
            };
            let options = workout_fit::FitOptions {
                ramp_interval_ms: u64::from(ramp_interval_ms),
            };
            let (output, ftp) = encode_for_export(
                &runtime,
                &workout,
                workout_id,
                &id,
                |source| workout_fit::encode(source, identity, options),
                FitWorkoutError::ResolutionRequired,
                fit_error,
            )
            .await?;
            let converted = workout_fit::decode(&output.bytes, id.clone())
                .map_err(fit_error)?
                .workout;
            (
                WorkoutFileFormat::Fit,
                output.bytes,
                output.notices,
                ftp,
                converted,
            )
        }
    };
    // Show decoded proposed file targets, not the unconverted source recipe.
    WorkoutDocument::encode_json(&converted)
        .map_err(|_| error("The converted workout is too large."))?;
    let preview = WorkoutFilePreview {
        id,
        direction: WorkoutFileDirection::Export,
        format,
        name: converted.header().name.clone(),
        filename: format!("workout.{}", format.extension()),
        ftp_watts,
        sequence: sequence(&converted, converted.nodes()),
        workout: workouts::project_workout(&converted),
        notices,
    };
    runtime.lock()?.workout_file = Some(Pending {
        preview: preview.clone(),
        content: Content::Export(bytes),
    });
    Ok(preview)
}
async fn commit_import(
    runtime: &SessionRuntime,
    id: &str,
    accept_changes: bool,
) -> Result<WorkoutFileResult, AppError> {
    let workout = {
        let state = runtime.lock()?;
        match &approved(&state, id, accept_changes)?.content {
            Content::Import(workout) => workout.clone(),
            _ => return Err(error("This preview is not an import.")),
        }
    };
    let name = workout.header().name.clone();
    store(runtime)?.save_workout(workout, None).await.map_err(|_|error("The workout could not be saved. Your preview is retained; retry when storage is ready."))?;
    finish(runtime, id)?;
    Ok(WorkoutFileResult::Imported { name })
}
async fn export_with(
    runtime: &SessionRuntime,
    id: &str,
    accept_changes: bool,
    save: impl AsyncFnOnce(Vec<u8>, WorkoutFileFormat) -> Result<Option<String>, AppError>,
) -> Result<WorkoutFileResult, AppError> {
    let (bytes, format) = {
        let state = runtime.lock()?;
        let pending = approved(&state, id, accept_changes)?;
        match &pending.content {
            Content::Export(bytes) => (bytes.clone(), pending.preview.format),
            _ => return Err(error("This preview is not an export.")),
        }
    };
    let Some(filename) = save(bytes, format).await? else {
        return Ok(WorkoutFileResult::Cancelled);
    };
    finish(runtime, id)?;
    Ok(WorkoutFileResult::Exported { filename })
}
#[tauri::command]
pub async fn apply_workout_file(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
    accept_changes: bool,
) -> Result<WorkoutFileResult, AppError> {
    let direction = {
        let state = runtime.lock()?;
        approved(&state, &id, accept_changes)?.preview.direction
    };
    if direction == WorkoutFileDirection::Import {
        return commit_import(&runtime, &id, accept_changes).await;
    }
    export_with(&runtime, &id, accept_changes, async |bytes, format| {
        let extension = format.extension();
        save_export(
            &app,
            format!("{} workout", extension.to_uppercase()),
            extension,
            &format!("workout.{extension}"),
            async |path| {
                approved(&*runtime.lock()?, &id, accept_changes)?;
                super::write_export(path, bytes, extension).await
            },
        )
        .await
    })
    .await
}
#[cfg(test)]
mod tests;
