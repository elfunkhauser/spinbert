//! Historical read projections have no activation or control authority.
use super::*;
use serde::Serialize;
use training_desktop::{
    storage::{
        athlete::SettingsDocument,
        control_history_view::{ControlHistoryOffsets, ControlHistoryPage},
    },
    workout_preflight::ErgPreview,
    workout_status::{WorkoutIntervalStatus, WorkoutMode},
};
use ts_rs::TS;

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SavedWorkoutPlan {
    pub execution_id: String,
    pub prepared_utc_ms: String,
    pub activation_recorded: bool,
    pub name: String,
    pub settings: SettingsDocument,
    pub mode: WorkoutMode,
    pub heart_rate_mode: bool,
    pub recipe: workouts::WorkoutPreview,
    pub intervals: Vec<WorkoutIntervalStatus>,
    pub sequence: Vec<usize>,
    pub erg: Option<ErgPreview>,
}
#[tauri::command]
pub async fn saved_control_history(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    offsets: ControlHistoryOffsets,
) -> Result<ControlHistoryPage, AppError> {
    workouts::store(&runtime)?
        .control_history(activity_id, offsets)
        .await
        .map_err(history_error)
}
#[tauri::command]
pub async fn saved_workout_plan(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    activity_id: String,
    execution_id: String,
) -> Result<SavedWorkoutPlan, AppError> {
    let (context, activation_recorded) = workouts::store(&runtime)?
        .saved_workout_plan(activity_id, execution_id)
        .await
        .map_err(history_error)?;
    let plan = context.plan();
    let intervals = plan
        .workout()
        .steps()
        .iter()
        .enumerate()
        .map(|(index, authored)| {
            let mut interval = WorkoutIntervalStatus::project(plan, index, index, 0)
                .ok_or_else(AppError::internal)?;
            interval.cues = authored
                .cues
                .iter()
                .map(|cue| match cue.timing {
                    training_core::workout::CueTiming::Entry => {
                        format!("At interval start: {}", cue.text)
                    }
                    training_core::workout::CueTiming::AtMs(ms) => {
                        format!("At {} seconds: {}", ms as f64 / 1000.0, cue.text)
                    }
                })
                .collect();
            Ok(interval)
        })
        .collect::<Result<_, AppError>>()?;
    Ok(SavedWorkoutPlan {
        execution_id: context.execution_id().into(),
        prepared_utc_ms: plan.prepared_at_utc_ms().to_string(),
        activation_recorded,
        name: plan.workout().header().name.clone(),
        settings: SettingsDocument::from(plan.settings()),
        mode: match context.mode() {
            training_core::workout::ExecutionMode::Guidance => WorkoutMode::Guidance,
            training_core::workout::ExecutionMode::Erg => WorkoutMode::Erg,
        },
        heart_rate_mode: plan.heart_rate_mode(),
        recipe: workouts::project_workout(plan.workout()),
        intervals,
        sequence: plan
            .occurrences()
            .iter()
            .map(|occurrence| occurrence.get() + 1)
            .collect(),
        erg: context
            .erg_preview()
            .map(|preview| preview.preview().clone()),
    })
}
#[cfg(test)]
mod tests;
