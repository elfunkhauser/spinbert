//! Workout library boundary. Validation and expansion remain in training-core.
mod predefined;
pub(super) use predefined::ramp_test;

pub(super) use super::history::store;
use super::{
    history::{StorageContext, storage_error},
    *,
};
use serde::Serialize;
use training_core::workout::{
    Band, EndCondition, HeartRateTarget, PowerEndpoints, PowerTarget, Prescription, Target,
    ValidationErrorKind, Workout,
};
use training_desktop::{
    storage::workouts::{BUILT_IN_WORKOUT_PREFIX, WorkoutListing},
    workout_document::{DocumentError, PrescriptionDocument, WorkoutDocument},
};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutIntervalPreview {
    pub id: String,
    pub label: String,
    pub prescription: PrescriptionDocument,
    pub name: String,
    pub ending: String,
    pub target: String,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutPreview {
    pub occurrences: String,
    pub timed_ms: String,
    pub distance_mm: String,
    pub manual_steps: String,
    pub intervals: Vec<WorkoutIntervalPreview>,
    /// Zero-based indices into the authored intervals, in riding order.
    pub sequence: Vec<usize>,
}
fn decode(document: &str) -> Result<Workout, AppError> {
    WorkoutDocument::decode_json(document).map_err(|error| {
        let message = match error {
            DocumentError::TooLarge => {
                "This workout exceeds the supported size. Use fewer intervals or shorter notes."
                    .into()
            }
            DocumentError::MalformedDocument => {
                "Workout fields are incomplete or use unsupported values.".into()
            }
            DocumentError::Validation(error) => {
                let label = match error.field {
                    "name" => "Workout name",
                    "duration_ms" => "Step duration",
                    "distance_mm" => "Step distance",
                    "power_watts" => "Power target",
                    "power_basis_points" => "FTP target",
                    "heart_rate_bpm" | "heart_rate_basis_points" => "Heart-rate target",
                    "cadence_rpm" => "Cadence",
                    "repeat_count" => "Repeat count",
                    "nodes" => "Intervals",
                    "cue_text" => "Cue text",
                    "cue_offset_ms" => "Cue offset",
                    "cues" => "Cues",
                    _ => "Workout",
                };
                let reason = match error.kind {
                    ValidationErrorKind::Empty => "is required".into(),
                    ValidationErrorKind::InvertedBand => {
                        "needs a lower value no greater than its upper value".into()
                    }
                    ValidationErrorKind::InvalidCueOffset => {
                        "has a cue outside the interval".into()
                    }
                    ValidationErrorKind::UnsupportedVersion => {
                        "uses an unsupported version; reload it before editing".into()
                    }
                    ValidationErrorKind::DuplicateId => {
                        "contains a duplicated interval; remove it and add it again".into()
                    }
                    ValidationErrorKind::Limit { maximum } => {
                        format!("exceeds the supported limit of {maximum}")
                    }
                    ValidationErrorKind::Range { minimum, maximum } => {
                        let (scale, unit) = match error.field {
                            "duration_ms" => (1000.0, "seconds"),
                            "distance_mm" => (1000.0, "metres"),
                            "power_basis_points" | "heart_rate_basis_points" => (100.0, "%"),
                            "power_watts" => (1.0, "W"),
                            "heart_rate_bpm" => (1.0, "bpm"),
                            "cadence_rpm" => (1.0, "rpm"),
                            _ => (1.0, ""),
                        };
                        format!(
                            "must be between {} and {} {unit}",
                            minimum as f64 / scale,
                            maximum as f64 / scale
                        )
                    }
                    _ => "contains unsupported values".into(),
                };
                let position = if error.path.is_empty() {
                    String::new()
                } else {
                    format!(
                        "Interval {}: ",
                        error
                            .path
                            .iter()
                            .map(|n| (n + 1).to_string())
                            .collect::<Vec<_>>()
                            .join(".")
                    )
                };
                format!("{position}{label} {reason}.")
            }
        };
        AppError::new(ErrorCode::Protocol, message)
    })
}
#[tauri::command]
pub async fn preview_workout(document: String) -> Result<WorkoutPreview, AppError> {
    let workout = decode(&document)?;
    Ok(project_workout(&workout))
}
pub(super) fn interval_label(label: &str, index: usize) -> String {
    if label.is_empty() {
        format!("Interval {}", index + 1)
    } else {
        label.into()
    }
}

pub(super) fn project_workout(workout: &Workout) -> WorkoutPreview {
    let summary = workout.summary();
    let band = |value: Band, scale: f64, unit: &str| {
        if value.lower == value.upper {
            format!("{} {unit}", f64::from(value.lower) / scale)
        } else {
            format!(
                "{} to {} {unit}",
                f64::from(value.lower) / scale,
                f64::from(value.upper) / scale
            )
        }
    };
    let intervals = workout
        .steps()
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let (ending, mut target) = match &step.prescription {
                Prescription::Constant { end, target } => {
                    let ending = match end {
                        EndCondition::TimeMs(ms) => format!("{} seconds", *ms as f64 / 1000.0),
                        EndCondition::DistanceMm(mm) => format!("{} metres", *mm as f64 / 1000.0),
                        EndCondition::Manual => "Manual advance".into(),
                    };
                    let target = match target {
                        Target::Open => "Open / recovery".into(),
                        Target::Power(PowerTarget::Watts(value)) => {
                            format!("Power {}", band(*value, 1.0, "W"))
                        }
                        Target::Power(PowerTarget::FtpBasisPoints(value)) => {
                            format!("Power {}", band(*value, 100.0, "% FTP"))
                        }
                        Target::Power(PowerTarget::Zone(id)) => {
                            format!("Power zone {id} from athlete settings")
                        }
                        Target::HeartRate(HeartRateTarget::Bpm(value)) => {
                            format!("Heart-rate guidance {}", band(*value, 1.0, "bpm"))
                        }
                        Target::HeartRate(HeartRateTarget::MaxHrBasisPoints(value)) => {
                            format!("Heart-rate guidance {}", band(*value, 100.0, "% max HR"))
                        }
                        Target::HeartRate(HeartRateTarget::Zone(id)) => {
                            format!("Heart-rate zone {id} guidance from athlete settings")
                        }
                    };
                    (ending, target)
                }
                Prescription::TimedPowerRamp {
                    duration_ms,
                    endpoints,
                } => {
                    let (from, to, scale, unit) = match endpoints {
                        PowerEndpoints::Watts { from, to } => (*from, *to, 1.0, "W"),
                        PowerEndpoints::FtpBasisPoints { from, to } => (*from, *to, 100.0, "% FTP"),
                    };
                    (
                        format!("{} seconds", *duration_ms as f64 / 1000.0),
                        format!(
                            "Ramp {} to {} {unit}",
                            f64::from(from) / scale,
                            f64::from(to) / scale
                        ),
                    )
                }
            };
            if let Some(cadence) = step.cadence_rpm {
                target.push_str(&format!(" · cadence {}", band(cadence, 1.0, "rpm")));
            }
            WorkoutIntervalPreview {
                id: step.id.clone(),
                label: step.label.clone(),
                prescription: (&step.prescription).into(),
                name: interval_label(&step.label, index),
                ending,
                target,
            }
        })
        .collect();
    WorkoutPreview {
        occurrences: summary.occurrences.to_string(),
        timed_ms: summary.timed_ms.to_string(),
        distance_mm: summary.distance_mm.to_string(),
        manual_steps: summary.manual_occurrences.to_string(),
        intervals,
        sequence: workout
            .step_sequence()
            .into_iter()
            .map(|step| step.get())
            .collect(),
    }
}
#[tauri::command]
pub async fn saved_workouts(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    offset: u32,
) -> Result<Vec<WorkoutListing>, AppError> {
    store(&runtime)?
        .workout_revisions(offset)
        .await
        .map_err(|error| storage_error(error, StorageContext::Workout))
}
#[derive(Clone, Copy, Debug, Serialize, TS)]
pub enum WorkoutType {
    #[serde(rename = "VO2max")]
    Vo2max,
    Threshold,
    #[serde(rename = "Sweet Spot")]
    SweetSpot,
    Endurance,
    Test,
}

#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInWorkout<T> {
    workout_type: WorkoutType,
    heart_rate_zone_count: Option<usize>,
    pub(super) document: T,
    preview: WorkoutPreview,
}

#[tauri::command]
pub fn built_in_workouts() -> Result<Vec<BuiltInWorkout<WorkoutDocument>>, AppError> {
    Ok(predefined::catalog()?
        .iter()
        .map(|entry| BuiltInWorkout {
            workout_type: entry.workout_type,
            heart_rate_zone_count: entry
                .supports_heart_rate
                .then(|| entry.document.required_heart_rate_zones())
                .flatten(),
            document: WorkoutDocument::from(&entry.document),
            preview: project_workout(&entry.document),
        })
        .collect())
}

pub(super) fn built_in_workout(id: &str) -> Result<Option<&'static predefined::Entry>, AppError> {
    if !id.starts_with(BUILT_IN_WORKOUT_PREFIX) {
        return Ok(None);
    }
    Ok(predefined::catalog()?
        .iter()
        .find(|entry| entry.document.header().id == id))
}

#[tauri::command]
pub async fn saved_workout(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
) -> Result<Option<WorkoutDocument>, AppError> {
    if let Some(workout) = built_in_workout(&id)? {
        return Ok(Some(WorkoutDocument::from(&workout.document)));
    }
    Ok(store(&runtime)?
        .workout_revision(id)
        .await
        .map_err(|error| storage_error(error, StorageContext::Workout))?
        .as_ref()
        .map(WorkoutDocument::from))
}
pub(super) fn require_user_workout_id(id: &str) -> Result<(), AppError> {
    if id.starts_with(BUILT_IN_WORKOUT_PREFIX) {
        return Err(AppError::new(
            ErrorCode::Protocol,
            "Spinbert workouts are read-only. Copy a workout to edit it.",
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn delete_workout(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    id: String,
) -> Result<(), AppError> {
    require_user_workout_id(&id)?;
    store(&runtime)?
        .delete_workout(id, utc_ms()?)
        .await
        .map_err(|error| storage_error(error, StorageContext::Workout))
}
#[tauri::command]
pub async fn save_workout(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    document: String,
    replaces: Option<String>,
) -> Result<WorkoutDocument, AppError> {
    let workout = decode(&document)?;
    require_user_workout_id(&workout.header().id)?;
    if let Some(id) = &replaces {
        require_user_workout_id(id)?;
    }
    let saved = WorkoutDocument::from(&workout);
    store(&runtime)?
        .save_workout(workout, replaces)
        .await
        .map_err(|error| storage_error(error, StorageContext::Workout))?;
    Ok(saved)
}
#[cfg(test)]
mod tests;
