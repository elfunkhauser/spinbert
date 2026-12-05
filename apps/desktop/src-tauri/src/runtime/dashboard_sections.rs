use super::{
    history::{StorageContext, storage_error, store},
    *,
};
use training_desktop::storage::{
    dashboard_sections::{DashboardSection, WorkoutPlacement},
    dashboard_tiles::DashboardMetric,
};

#[tauri::command]
pub async fn workout_placement(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<WorkoutPlacement, AppError> {
    store(&runtime)?
        .workout_placement()
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}

#[tauri::command]
pub async fn save_workout_placement(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    placement: WorkoutPlacement,
) -> Result<(), AppError> {
    store(&runtime)?
        .save_workout_placement(placement)
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}

#[tauri::command]
pub async fn hidden_dashboard_sections(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<Vec<DashboardSection>, AppError> {
    store(&runtime)?
        .hidden_dashboard_sections()
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}

#[tauri::command]
pub async fn save_hidden_dashboard_sections(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    sections: Vec<DashboardSection>,
) -> Result<(), AppError> {
    store(&runtime)?
        .save_hidden_dashboard_sections(&sections)
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}

#[tauri::command]
pub async fn dashboard_tiles(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<Vec<DashboardMetric>, AppError> {
    store(&runtime)?
        .dashboard_tiles()
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}

#[tauri::command]
pub async fn save_dashboard_tiles(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    tiles: Vec<DashboardMetric>,
) -> Result<(), AppError> {
    store(&runtime)?
        .save_dashboard_tiles(tiles)
        .await
        .map_err(|error| storage_error(error, StorageContext::Dashboard))
}
