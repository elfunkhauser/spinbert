//! Explicit preparation and execution boundary over the existing recording owner.
use super::*;
use serde::{Deserialize, Serialize};
use training_core::workout::*;
use training_desktop::{
    storage::workout_contexts::ActivityAssociation,
    workout_context::{BoundErgPreview, ContextMode, PreparedContext, TrainerBinding},
    workout_preflight::{ErgChoiceDocument, ErgPreview},
    workout_status::{WorkoutIntervalStatus, WorkoutMode, WorkoutStatus},
};
use ts_rs::TS;

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkoutSelection {
    step_id: String,
    choice: ErgChoiceDocument,
}
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrepareWorkout {
    workout_id: String,
    execution_id: String,
    activity_id: String,
    erg: bool,
    #[serde(default)]
    heart_rate: bool,
    selections: Vec<WorkoutSelection>,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutPreparation {
    pub execution_id: String,
    pub activity_id: String,
    pub prepared_at_utc_ms: String,
    pub settings: training_desktop::storage::athlete::SettingsDocument,
    pub name: String,
    pub mode: WorkoutMode,
    pub total_intervals: usize,
    pub intervals: Vec<WorkoutIntervalStatus>,
    pub erg: Option<ErgPreview>,
    pub approximation_required: bool,
}
pub(super) struct Preparation {
    context: PreparedContext,
    association: ActivityAssociation,
    approximation_required: bool,
}
fn error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::TrainerControl, message)
}
fn service(runtime: &SessionRuntime) -> Result<Arc<RecordingService>, AppError> {
    runtime
        .service()?
        .ok_or_else(|| error("Recording is not ready."))
}
pub(super) async fn resolve_saved_workout(
    runtime: &SessionRuntime,
    workout_id: String,
    empty_revision: String,
    heart_rate: bool,
    selections: Vec<WorkoutSelection>,
    trainer_maximum: Option<i16>,
) -> Result<ResolvedWorkout, AppError> {
    let store = workouts::store(runtime)?;
    let now = utc_ms()?;
    let built_in = workouts::built_in_workout(&workout_id)?;
    if heart_rate && !built_in.is_some_and(|entry| entry.supports_heart_rate) {
        return Err(error("Heart-rate mode is unavailable for this workout."));
    }
    let workout = if let Some(entry) = built_in {
        let document = if workout_id == training_desktop::storage::workouts::RAMP_TEST_ID
            && let Some(maximum) = trainer_maximum
        {
            if maximum < 100 {
                return Err(error("The trainer cannot reach the first 100 W ramp step."));
            }
            workouts::ramp_test(maximum as u32)
                .map_err(|_| AppError::internal())?
                .document
        } else {
            entry.document.clone()
        };
        store
            .save_workout(document.clone(), None)
            .await
            .map_err(|_| error("The Spinbert workout could not be saved for preparation."))?;
        document
    } else {
        store
            .workout_revision(workout_id)
            .await
            .map_err(|_| error("The saved workout could not be loaded."))?
            .ok_or_else(|| error("This workout is no longer saved. Reload the library."))?
    };
    let settings = store
        .athlete_settings_at(now)
        .await
        .map_err(|_| error("Athlete settings could not be loaded."))?
        .unwrap_or(
            AthleteSettings::validate(AthleteSettingsDraft {
                revision: empty_revision,
                effective_utc_ms: now,
                ftp_watts: None,
                body_weight_kg: None,
                maximum_heart_rate_bpm: None,
                power_zones: vec![],
                heart_rate_zones: vec![],
            })
            .map_err(|_| error("Athlete settings are invalid."))?,
        );
    let resolved = if heart_rate {
        workout.resolve_by_heart_rate(settings, now)
    } else {
        workout.resolve(
            settings,
            now,
            selections
                .into_iter()
                .map(|selection| ErgSelection {
                    step_id: selection.step_id,
                    choice: selection.choice.into(),
                })
                .collect(),
        )
    };
    resolved.map_err(|cause| {
        error(match cause.kind {
            ResolveErrorKind::MissingFtp => "Set FTP in Athlete settings to resolve this workout.",
            ResolveErrorKind::MissingMaximumHeartRate => {
                "Set maximum heart rate in Athlete settings to resolve this workout."
            }
            ResolveErrorKind::UnknownZone => {
                "A workout zone is missing from Athlete settings. Edit the workout or its zones."
            }
            ResolveErrorKind::SelectionOutsideBand => {
                "The selected watt target must lie within its resolved power band."
            }
            ResolveErrorKind::UnknownSelection
            | ResolveErrorKind::DuplicateSelection
            | ResolveErrorKind::SelectionNotPowerBand => {
                "Choose one ERG selection for each applicable power interval."
            }
            _ => "Workout targets could not be resolved with the current athlete settings.",
        })
    })
}

#[tauri::command]
pub async fn prepare_workout(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    document: String,
) -> Result<WorkoutPreparation, AppError> {
    // A newer attempt invalidates the preceding preview even when validation fails.
    runtime.lock()?.prepared_workout = None;
    if document.len() > training_desktop::storage::athlete::MAX_SETTINGS_BYTES {
        return Err(error("Workout preparation is too large."));
    }
    let request: PrepareWorkout = serde_json::from_str(&document)
        .map_err(|_| error("Workout preparation contains unsupported values."))?;
    if request.heart_rate && (request.erg || !request.selections.is_empty()) {
        return Err(error(
            "Heart-rate mode uses guidance without ERG or watt selections.",
        ));
    }
    if request.erg
        && request.workout_id == training_desktop::storage::workouts::TWENTY_MINUTE_TEST_ID
    {
        return Err(error(
            "The 20-minute test uses self-paced guidance. Select resistance or slope.",
        ));
    }
    for id in [&request.execution_id, &request.activity_id] {
        Execution::validate_id(id)
            .map_err(|_| error("Workout and activity identifiers are invalid."))?;
    }
    let service = service(&runtime)?;
    let trainer_maximum = service
        .control_snapshot()
        .and_then(|snapshot| snapshot.capabilities?.power_range)
        .map(|range| range.maximum_watts);
    let plan = resolve_saved_workout(
        &runtime,
        request.workout_id,
        request.execution_id.clone(),
        request.heart_rate,
        request.selections,
        trainer_maximum,
    )
    .await?;
    let now = plan.prepared_at_utc_ms();
    let status = service.status();
    let (activity_id, association) = match status.state.as_str() {
        "recording" => (
            status
                .activity_id
                .ok_or_else(|| error("Recording identity is unavailable."))?,
            ActivityAssociation::Existing,
        ),
        "idle" | "completed" => (
            request.activity_id,
            ActivityAssociation::Create { start_utc_ms: now },
        ),
        _ => {
            return Err(error(
                "Resume or finish saving the current ride before preparing a workout.",
            ));
        }
    };
    let (mode, erg) = if request.erg {
        let control = service
            .control_state()
            .filter(|status| status.ready)
            .ok_or_else(|| error("Connect a compatible trainer before preparing ERG."))?;
        let trainer = TrainerBinding {
            device_id: runtime
                .lock()?
                .primary_device
                .clone()
                .ok_or_else(|| error("Connect a trainer before preparing ERG."))?,
            generation: control.snapshot.generation,
            capabilities: control
                .snapshot
                .capabilities
                .ok_or_else(|| error("Trainer capabilities are unavailable."))?,
        };
        let bound = BoundErgPreview::prepare(&plan, &trainer)
            .map_err(|_| error("This workout is outside the trainer's supported power range or ERG is unavailable."))?;
        let preview = bound.preview().clone();
        (
            ContextMode::Erg {
                trainer,
                accepted_preview: preview.requires_approximation().then_some(bound),
            },
            Some(preview),
        )
    } else {
        (ContextMode::Guidance, None)
    };
    let settings = training_desktop::storage::athlete::SettingsDocument::from(plan.settings());
    let intervals = (0..plan.steps().len())
        .map(|index| WorkoutIntervalStatus::project(&plan, index, index, 0))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| error("Workout preview is unavailable."))?;
    let name = plan.workout().header().name.clone();
    let total_intervals = plan.occurrences().len();
    let context = PreparedContext::new(
        activity_id.clone(),
        request.execution_id.clone(),
        plan,
        mode,
    )
    .map_err(|_| error("Workout preparation is invalid or exceeds supported limits."))?;
    let approximation_required = erg.as_ref().is_some_and(ErgPreview::requires_approximation);
    let response = WorkoutPreparation {
        execution_id: request.execution_id,
        activity_id,
        prepared_at_utc_ms: now.to_string(),
        settings,
        name,
        mode: if request.erg {
            WorkoutMode::Erg
        } else {
            WorkoutMode::Guidance
        },
        total_intervals,
        intervals,
        erg,
        approximation_required,
    };
    runtime.lock()?.prepared_workout = Some(Preparation {
        context,
        association,
        approximation_required,
    });
    Ok(response)
}
#[tauri::command]
pub async fn start_workout(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    execution_id: String,
    accept_approximation: bool,
) -> Result<WorkoutStatus, AppError> {
    #[cfg(mobile)]
    let _admission = runtime.admit_local_ride().await?;
    let preparation = {
        let mut state = runtime.lock()?;
        let pending = state
            .prepared_workout
            .as_ref()
            .filter(|pending| pending.context.execution_id() == execution_id)
            .ok_or_else(|| {
                error("Workout preparation changed. Review a new preview before starting.")
            })?;
        if pending.approximation_required && !accept_approximation {
            return Err(error(
                "Review and accept the displayed trainer rounding before starting.",
            ));
        }
        state
            .prepared_workout
            .take()
            .ok_or_else(AppError::internal)?
    };
    let service = service(&runtime)?;
    let association = match preparation.association {
        ActivityAssociation::Existing => ActivityAssociation::Existing,
        ActivityAssociation::Create { .. } => ActivityAssociation::Create {
            start_utc_ms: utc_ms()?,
        },
    };
    service
        .start_workout(preparation.context, association)
        .await
        .map_err(error)?;
    runtime.lock()?.publish();
    service
        .workout_status()
        .ok_or_else(|| error("Workout status is unavailable."))
}
#[derive(Debug, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkoutCommand {
    Pause {},
    Stop {},
    Resume {
        execution_id: String,
        revision: String,
    },
    Next {
        #[serde(default)]
        #[ts(optional)]
        seen_interval: Option<usize>,
        execution_id: String,
        revision: String,
    },
}
#[tauri::command]
pub async fn workout_action(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    command: WorkoutCommand,
) -> Result<WorkoutStatus, AppError> {
    use crate::recording_service::WorkoutAction;
    let service = service(&runtime)?;
    let resume = matches!(command, WorkoutCommand::Resume { .. });
    let seen_interval = match &command {
        WorkoutCommand::Next { seen_interval, .. } => *seen_interval,
        _ => None,
    };
    let action = match command {
        WorkoutCommand::Pause {} => WorkoutAction::Pause,
        WorkoutCommand::Stop {} => WorkoutAction::Stop,
        WorkoutCommand::Resume {
            execution_id,
            revision,
        }
        | WorkoutCommand::Next {
            seen_interval: _,
            execution_id,
            revision,
        } => {
            let snapshot = service
                .workout_snapshot()
                .filter(|snapshot| {
                    seen_interval.is_none_or(|seen| snapshot.ordinal == Some(seen))
                        && snapshot.cursor.execution_id() == execution_id
                        && snapshot.cursor.revision().to_string() == revision
                })
                .ok_or_else(|| {
                    error("Workout progress changed. Review its current state and try again.")
                })?;
            if resume {
                WorkoutAction::Resume(snapshot.cursor)
            } else {
                WorkoutAction::Next(snapshot.cursor)
            }
        }
    };
    service.workout_action(action).await.map_err(error)?;
    runtime.lock()?.publish();
    service
        .workout_status()
        .ok_or_else(|| error("There is no active workout."))
}

#[cfg(test)]
mod tests;
