use super::*;
use training_desktop::activity_export::ActivityExportFormat;
use training_desktop::storage::{ActivityStore, StoreError};

pub(super) fn store(runtime: &SessionRuntime) -> Result<Arc<ActivityStore>, AppError> {
    runtime.store()?.ok_or_else(|| {
        AppError::new(
            ErrorCode::Storage,
            "Local training storage is unavailable. Retry after storage is ready.",
        )
    })
}

#[tauri::command]
pub async fn delete_activity(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
) -> Result<(), AppError> {
    runtime
        .recording_action(Action::Delete { activity_id })
        .await
        .map(|_| ())
}
#[tauri::command]
pub async fn saved_rides(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    offset: u32,
) -> Result<Vec<training_desktop::storage::history::SavedRide>, AppError> {
    store(&runtime)?.rides(offset).await.map_err(history_error)
}
#[tauri::command]
pub async fn saved_activity(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
) -> Result<training_desktop::storage::history::SavedActivity, AppError> {
    store(&runtime)?
        .activity(activity_id)
        .await
        .map_err(history_error)
}
#[tauri::command]
pub async fn ramp_result(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    execution_id: String,
) -> Result<Option<training_desktop::storage::history::FtpTestResult>, AppError> {
    store(&runtime)?
        .ramp_result(activity_id, execution_id)
        .await
        .map_err(history_error)
}
#[tauri::command]
pub async fn saved_activity_series(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    bucket_ms: Option<String>,
) -> Result<training_desktop::storage::history::RideSeries, AppError> {
    let store = store(&runtime)?;
    let bucket_ms = bucket_ms
        .map(|width| width.parse::<u64>())
        .transpose()
        .map_err(|_| history_error(StoreError::InvalidBucketWidth))?;
    store
        .activity_series(activity_id, bucket_ms)
        .await
        .map_err(history_error)
}
#[tauri::command]
pub async fn saved_comparison(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    other_activity_id: String,
) -> Result<training_desktop::storage::history::comparison::SavedComparison, AppError> {
    store(&runtime)?
        .comparison(activity_id, other_activity_id)
        .await
        .map_err(history_error)
}
#[tauri::command]
pub async fn weekly_totals(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    week_starts_utc_ms: Vec<String>,
) -> Result<Vec<training_desktop::storage::history::WeekTotal>, AppError> {
    let week_starts_utc_ms = week_starts_utc_ms
        .iter()
        .map(|start| start.parse::<i64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| history_error(StoreError::InvalidWeekBoundaries))?;
    store(&runtime)?
        .weekly_totals(week_starts_utc_ms)
        .await
        .map_err(history_error)
}
pub(super) fn history_error(error: StoreError) -> AppError {
    storage_error(error, StorageContext::History)
}

#[derive(Clone, Copy)]
pub(super) enum StorageContext {
    History,
    Workout,
    Athlete,
    Dashboard,
}

pub(super) fn storage_error(error: StoreError, context: StorageContext) -> AppError {
    use StorageContext::*;
    use StoreError::*;

    let message = match (error, context) {
        (InvalidBucketWidth, History) => {
            return AppError::new(
                ErrorCode::Protocol,
                "Choose a positive bucket width in milliseconds that gives at most 600 buckets.",
            );
        }
        (DuplicateComparisonActivity, History) => {
            return AppError::new(
                ErrorCode::Protocol,
                "Choose two different rides to compare.",
            );
        }
        (InvalidWeekBoundaries, History) => {
            return AppError::new(
                ErrorCode::Protocol,
                "Provide strictly increasing week boundaries as decimal UTC milliseconds for 1 to 53 weeks.",
            );
        }
        (Export(message) | Transfer(message), History) => message,
        (Busy, Workout | Athlete | Dashboard) => {
            "Another storage operation is pending. Wait and retry."
        }
        (Full, Workout) => "Free some disk space, then retry saving your workout.",
        (Full, Athlete) => "Free some disk space, then retry saving athlete settings.",
        (ReadOnly, Workout) => "Local workout storage is read-only.",
        (ReadOnly, Athlete | Dashboard) => "Local training storage is read-only.",
        (UnsupportedVersion(_), History) => {
            "This saved data uses an unsupported version. Update the app before opening it."
        }
        (UnsupportedVersion(_), Workout) => "Update the app before opening this saved data.",
        (UnsupportedVersion(_), Athlete | Dashboard) => {
            "This saved data requires a newer app version."
        }
        (InvalidData | Corrupt, History) => {
            "This activity is missing or damaged. Choose another ride or retry; your saved data has not been changed."
        }
        (InvalidData | Corrupt, Workout) => {
            "This workout is invalid or its saved version differs. Reload it and save a copy."
        }
        (InvalidData | Corrupt, Athlete) => {
            "Saved athlete settings are invalid or their revision conflicts. Reload settings or restore a known backup."
        }
        (_, History) => {
            "Local history could not be read. Retry; your saved data has not been changed."
        }
        (_, Workout) => "Workouts could not be loaded or saved. Retry when local storage is ready.",
        (_, Athlete) => {
            "Athlete settings could not be loaded or saved. Retry when local storage is ready."
        }
        (_, Dashboard) => {
            "Start page settings could not be loaded or saved. Retry when local storage is ready."
        }
    };
    AppError::new(ErrorCode::Storage, message)
}

#[derive(Debug, serde::Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActivityExportResult {
    Cancelled,
    Saved {
        filename: String,
        warnings: Vec<String>,
    },
}
#[tauri::command]
pub async fn export_activity(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    format: Option<ActivityExportFormat>,
) -> Result<ActivityExportResult, AppError> {
    let format = format.unwrap_or_default();
    let (label, extension, default_name) = match format {
        ActivityExportFormat::Fit => ("FIT activity", "fit", "activity.fit"),
        ActivityExportFormat::Tcx => ("TCX activity", "tcx", "activity.tcx"),
        ActivityExportFormat::Csv => ("CSV samples", "csv", "activity.csv"),
    };
    let output = store(&runtime)?
        .export_activity(activity_id, format)
        .await
        .map_err(history_error)?;
    let Some(filename) = save_export(&app, label, extension, default_name, |path| {
        write_export(path, output.bytes, extension)
    })
    .await?
    else {
        return Ok(ActivityExportResult::Cancelled);
    };
    Ok(ActivityExportResult::Saved {
        filename,
        warnings: output.warnings,
    })
}
