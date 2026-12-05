//! Immutable prepared execution context. Loading data never creates a running execution.
use crate::{
    storage::athlete::{SettingsDocument, SettingsError},
    workout_document::{DocumentError, WorkoutDocument},
    workout_preflight::{ErgPreview, PreflightError, preview_workout},
};
use training_core::{
    ftms::{
        control::{Features, PowerRange},
        procedure::Capabilities,
    },
    workout::{
        ErgSelection, Execution, ExecutionMode, MAX_CONTEXT_BYTES, RESOLUTION_VERSION,
        ResolveError, ResolvedWorkout, check_id,
    },
};
mod document;
use document::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainerBinding {
    pub device_id: String,
    pub generation: u64,
    pub capabilities: Capabilities,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundErgPreview {
    binding: BindingDocument,
    preview: ErgPreview,
}
impl BoundErgPreview {
    pub fn prepare(plan: &ResolvedWorkout, trainer: &TrainerBinding) -> Result<Self, ContextError> {
        if plan.heart_rate_mode()
            || check_id(&trainer.device_id).is_err()
            || trainer.generation == 0
        {
            return Err(ContextError::InvalidBinding);
        }
        let preview =
            preview_workout(plan, trainer.capabilities).map_err(ContextError::Preflight)?;
        let binding = BindingDocument {
            device_id: trainer.device_id.clone(),
            generation: trainer.generation.to_string(),
            target_feature_bits: trainer.capabilities.features.target_bits,
            range: preview.range(),
        };
        Ok(Self { binding, preview })
    }
    pub fn preview(&self) -> &ErgPreview {
        &self.preview
    }
    pub fn device_id(&self) -> &str {
        &self.binding.device_id
    }
    pub(crate) fn matches(
        &self,
        device_id: Option<&str>,
        generation: u64,
        capabilities: Option<Capabilities>,
    ) -> bool {
        device_id == Some(self.device_id())
            && generation == self.generation()
            && capabilities.is_some_and(|caps| {
                caps.features.target_bits == self.binding.target_feature_bits
                    && caps.power_range.is_some_and(|range| {
                        range.minimum_watts == self.binding.range.minimum_watts
                            && range.maximum_watts == self.binding.range.maximum_watts
                            && range.increment_watts == self.binding.range.increment_watts
                    })
            })
    }
    pub(crate) fn reconnected(
        &self,
        device_id: Option<&str>,
        generation: u64,
        capabilities: Option<Capabilities>,
    ) -> Option<Self> {
        if generation <= self.generation() {
            return None;
        }
        let mut candidate = self.clone();
        candidate.binding.generation = generation.to_string();
        candidate
            .matches(device_id, generation, capabilities)
            .then_some(candidate)
    }
    pub fn generation(&self) -> u64 {
        self.binding
            .generation
            .parse()
            .expect("validated generation")
    }
}
#[derive(Debug)]
pub enum ContextMode {
    Guidance,
    Erg {
        trainer: TrainerBinding,
        accepted_preview: Option<BoundErgPreview>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Setup {
    Guidance,
    Erg {
        bound: BoundErgPreview,
        approximation_accepted: bool,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedContext {
    activity_id: String,
    execution_id: String,
    plan: ResolvedWorkout,
    setup: Setup,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextError {
    TooLarge,
    MalformedDocument,
    UnsupportedVersion,
    UnsupportedResolutionVersion,
    InvalidId,
    InvalidTimestamp,
    InvalidBinding,
    PreviewChanged,
    ApproximationRequired,
    ResolvedMismatch,
    Workout(DocumentError),
    Athlete(SettingsError),
    Resolution(ResolveError),
    Preflight(PreflightError),
}
impl PreparedContext {
    pub fn new(
        activity_id: String,
        execution_id: String,
        plan: ResolvedWorkout,
        mode: ContextMode,
    ) -> Result<Self, ContextError> {
        let setup = match mode {
            ContextMode::Guidance => Setup::Guidance,
            ContextMode::Erg {
                trainer,
                accepted_preview,
            } => {
                let bound = BoundErgPreview::prepare(&plan, &trainer)?;
                if accepted_preview
                    .as_ref()
                    .is_some_and(|accepted| accepted != &bound)
                {
                    return Err(ContextError::PreviewChanged);
                }
                if bound.preview.requires_approximation() && accepted_preview.is_none() {
                    return Err(ContextError::ApproximationRequired);
                }
                Setup::Erg {
                    bound,
                    approximation_accepted: accepted_preview.is_some(),
                }
            }
        };
        Self::finish(activity_id, execution_id, plan, setup)
    }
    fn finish(
        activity_id: String,
        execution_id: String,
        plan: ResolvedWorkout,
        setup: Setup,
    ) -> Result<Self, ContextError> {
        Execution::validate_id(&execution_id).map_err(|_| ContextError::InvalidId)?;
        check_id(&activity_id).map_err(|_| ContextError::InvalidId)?;
        // The nested author's 1 MiB limit also applies inside the larger context envelope.
        WorkoutDocument::encode_json(plan.workout()).map_err(ContextError::Workout)?;
        let context = Self {
            activity_id,
            execution_id,
            plan,
            setup,
        };
        context.encode_json()?;
        Ok(context)
    }
    pub fn activity_id(&self) -> &str {
        &self.activity_id
    }
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
    pub fn plan(&self) -> &ResolvedWorkout {
        &self.plan
    }
    pub fn mode(&self) -> ExecutionMode {
        match self.setup {
            Setup::Guidance => ExecutionMode::Guidance,
            Setup::Erg { .. } => ExecutionMode::Erg,
        }
    }
    pub fn erg_preview(&self) -> Option<&BoundErgPreview> {
        match &self.setup {
            Setup::Guidance => None,
            Setup::Erg { bound, .. } => Some(bound),
        }
    }
    pub(crate) fn into_execution(
        self,
    ) -> (
        String,
        ResolvedWorkout,
        ExecutionMode,
        Option<BoundErgPreview>,
    ) {
        let mode = self.mode();
        let binding = match self.setup {
            Setup::Guidance => None,
            Setup::Erg { bound, .. } => Some(bound),
        };
        (self.execution_id, self.plan, mode, binding)
    }
    pub fn encode_json(&self) -> Result<String, ContextError> {
        let document = serde_json::to_string(&ContextDocument::from(self))
            .map_err(|_| ContextError::MalformedDocument)?;
        if document.len() > MAX_CONTEXT_BYTES {
            return Err(ContextError::TooLarge);
        }
        Ok(document)
    }
    pub fn decode_json(json: &str) -> Result<Self, ContextError> {
        if json.len() > MAX_CONTEXT_BYTES {
            return Err(ContextError::TooLarge);
        }
        let document: ContextDocument =
            serde_json::from_str(json).map_err(|_| ContextError::MalformedDocument)?;
        if document.version != 1 {
            return Err(ContextError::UnsupportedVersion);
        }
        if document.resolution_version != RESOLUTION_VERSION {
            return Err(ContextError::UnsupportedResolutionVersion);
        }
        let prepared = document
            .prepared_at_utc_ms
            .parse::<i64>()
            .map_err(|_| ContextError::InvalidTimestamp)?;
        if prepared.to_string() != document.prepared_at_utc_ms {
            return Err(ContextError::InvalidTimestamp);
        }
        let workout = WorkoutDocument::decode_json(
            &serde_json::to_string(&document.workout)
                .map_err(|_| ContextError::MalformedDocument)?,
        )
        .map_err(ContextError::Workout)?;
        let athlete = SettingsDocument::decode_json(
            &serde_json::to_string(&document.athlete)
                .map_err(|_| ContextError::MalformedDocument)?,
        )
        .map_err(ContextError::Athlete)?;
        if workout.steps().len() != document.steps.len() {
            return Err(ContextError::ResolvedMismatch);
        }
        let selections = document
            .steps
            .iter()
            .zip(workout.steps())
            .filter_map(|(resolved, authored)| match resolved {
                ResolvedStepDocument::Constant(ConstantDocument {
                    target: ResolvedTargetDocument::Power(power),
                    ..
                }) => Some(ErgSelection {
                    step_id: authored.id.clone(),
                    choice: power.choice.into(),
                }),
                _ => None,
            })
            .collect();
        let plan = if document.heart_rate_mode {
            workout.resolve_by_heart_rate(athlete, prepared)
        } else {
            workout.resolve(athlete, prepared, selections)
        }
        .map_err(ContextError::Resolution)?;
        if plan
            .steps()
            .iter()
            .map(ResolvedStepDocument::from)
            .collect::<Vec<_>>()
            != document.steps
            || plan
                .occurrences()
                .iter()
                .map(|occurrence| occurrence.get())
                .collect::<Vec<_>>()
                != document.occurrences
        {
            return Err(ContextError::ResolvedMismatch);
        }
        let setup = match document.setup {
            SetupDocument::Guidance => Setup::Guidance,
            SetupDocument::Erg(saved) => {
                let generation = saved
                    .binding
                    .generation
                    .parse::<u64>()
                    .map_err(|_| ContextError::InvalidBinding)?;
                if generation.to_string() != saved.binding.generation {
                    return Err(ContextError::InvalidBinding);
                }
                let range = saved.binding.range;
                let trainer = TrainerBinding {
                    device_id: saved.binding.device_id.clone(),
                    generation,
                    capabilities: Capabilities {
                        features: Features {
                            measurement_bits: 0,
                            target_bits: saved.binding.target_feature_bits,
                        },
                        power_range: Some(PowerRange {
                            minimum_watts: range.minimum_watts,
                            maximum_watts: range.maximum_watts,
                            increment_watts: range.increment_watts,
                        }),
                        inclination_range: None,
                        simulation_limits: None,
                        resistance_limits: None,
                    },
                };
                let bound = BoundErgPreview::prepare(&plan, &trainer)?;
                if bound.binding != saved.binding
                    || PreviewDocument::from(&bound.preview) != saved.preview
                {
                    return Err(ContextError::PreviewChanged);
                }
                if bound.preview.requires_approximation() && !saved.approximation_accepted {
                    return Err(ContextError::ApproximationRequired);
                }
                Setup::Erg {
                    bound,
                    approximation_accepted: saved.approximation_accepted,
                }
            }
        };
        Self::finish(document.activity_id, document.execution_id, plan, setup)
    }
}
#[cfg(test)]
mod tests;
