//! Read-only projection of the live execution. It cannot recreate an execution.
use serde::Serialize;
use training_core::recording::RecordingState;
use training_core::workout::*;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkoutRunState {
    Running,
    Paused {
        reason: String,
        #[serde(rename = "requiresResume")]
        requires_resume: bool,
    },
    Completed,
    Stopped,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WorkoutMode {
    Guidance,
    Erg,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkoutEnding {
    Time { milliseconds: String },
    Distance { millimetres: String },
    Manual,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkoutTargetStatus {
    Open,
    Power {
        lower_watts: f64,
        upper_watts: f64,
        setpoint_watts: f64,
    },
    HeartRate {
        lower_bpm: f64,
        upper_bpm: f64,
    },
    Ramp {
        from_watts: f64,
        to_watts: f64,
        setpoint_watts: f64,
    },
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutIntervalStatus {
    pub step_id: String,
    pub name: String,
    pub notes: String,
    pub ending: WorkoutEnding,
    pub target: WorkoutTargetStatus,
    pub cadence: Option<crate::storage::athlete::BandDocument>,
    pub cues: Vec<String>,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkoutStatus {
    pub execution_id: String,
    pub activity_id: String,
    pub recording_start_active_ms: String,
    pub ramp_test: bool,
    pub can_finish_ramp: bool,
    pub twenty_minute_test: bool,
    pub test_block_average_watts: Option<u32>,
    pub planned_duration_ms: Option<String>,
    pub revision: String,
    pub name: String,
    pub state: WorkoutRunState,
    pub mode: WorkoutMode,
    pub ordinal: Option<usize>,
    pub total_intervals: usize,
    pub active_ms: String,
    pub step_elapsed_ms: String,
    pub active_cues: Vec<String>,
    pub distance_mm: String,
    pub calculated_distance: bool,
    pub override_watts: Option<f64>,
    pub interval: Option<WorkoutIntervalStatus>,
}
impl WorkoutStatus {
    pub fn project(
        snapshot: &ExecutionSnapshot,
        plan: &ResolvedWorkout,
        activity_id: &str,
        recording_start_active_ms: u64,
        recording_state: RecordingState,
    ) -> Self {
        let ramp_test = crate::storage::workouts::is_ramp_test(&plan.workout().header().id);
        let summary = plan.workout().summary();
        let interval = snapshot.ordinal.and_then(|ordinal| {
            let index = plan.occurrences().get(ordinal)?.get();
            WorkoutIntervalStatus::project(plan, index, ordinal, snapshot.step_elapsed_ms)
        });
        let active_cues = snapshot
            .active_cues
            .iter()
            .filter_map(|cue| {
                let step = plan.workout().steps().get(cue.step.get())?;
                Some(step.cues.get(cue.cue_index)?.text.clone())
            })
            .collect();
        Self {
            execution_id: snapshot.cursor.execution_id().into(),
            activity_id: activity_id.into(),
            recording_start_active_ms: recording_start_active_ms.to_string(),
            ramp_test,
            can_finish_ramp: snapshot.can_finish_ramp,
            twenty_minute_test: crate::storage::workouts::twenty_minute_block(plan).is_some(),
            test_block_average_watts: None,
            planned_duration_ms: (!ramp_test && summary.distance_mm == 0 && summary.manual_occurrences == 0)
                .then(|| summary.timed_ms.to_string()),
            revision: snapshot.cursor.revision().to_string(),
            name: plan.workout().header().name.clone(),
            state: match snapshot.state {
                ExecutionState::Running => WorkoutRunState::Running,
                ExecutionState::Paused(reason) => WorkoutRunState::Paused { reason: match reason {
                    PauseReason::User => "Paused by you.",
                    PauseReason::Recording | PauseReason::Sleep if recording_state == RecordingState::Recording => "Resuming workout…",
                    PauseReason::Recording => "Resume the ride to continue the workout.",
                    PauseReason::ManualMode => "Manual resistance or slope selected. Resume the workout explicitly.",
                    PauseReason::Sleep => "Computer slept. Check devices, then resume the ride.",
                    PauseReason::StorageFailure => "Recording storage failed. Resolve it before resuming.",
                    PauseReason::InputFailure => "Training input was interrupted. Check devices before resuming.",
                    PauseReason::ControlLoss => "Trainer control was lost. Wait for automatic control recovery before resuming; reconnect if the control link is unavailable.",
                    PauseReason::DistanceUnavailable => "Distance and speed are unavailable. Restore data and resume explicitly.",
                }.into(), requires_resume: recording_state == RecordingState::Recording && !reason.follows_ride() },
                ExecutionState::Completed { .. } => WorkoutRunState::Completed,
                ExecutionState::Stopped => WorkoutRunState::Stopped,
            },
            mode: match snapshot.mode { ExecutionMode::Guidance => WorkoutMode::Guidance, ExecutionMode::Erg => WorkoutMode::Erg },
            ordinal: snapshot.ordinal,
            total_intervals: plan.occurrences().len(),
            active_ms: snapshot.active_ms.to_string(),
            step_elapsed_ms: snapshot.step_elapsed_ms.to_string(),
            active_cues,
            distance_mm: snapshot.distance_mm.to_string(),
            calculated_distance: snapshot.calculated_distance,
            override_watts: snapshot.override_milliwatts.map(|mw| f64::from(mw) / 1000.0),
            interval,
        }
    }
}

impl WorkoutIntervalStatus {
    pub fn project(
        plan: &ResolvedWorkout,
        index: usize,
        ordinal: usize,
        elapsed_ms: u64,
    ) -> Option<Self> {
        let authored = plan.workout().steps().get(index)?;
        let prescription = *plan.steps().get(index)?;
        let (ending, target) = match prescription {
            ResolvedPrescription::Constant { end, target } => {
                let ending = match end {
                    EndCondition::TimeMs(ms) => WorkoutEnding::Time {
                        milliseconds: ms.to_string(),
                    },
                    EndCondition::DistanceMm(mm) => WorkoutEnding::Distance {
                        millimetres: mm.to_string(),
                    },
                    EndCondition::Manual => WorkoutEnding::Manual,
                };
                let target = match target {
                    ResolvedTarget::Open => WorkoutTargetStatus::Open,
                    ResolvedTarget::Power {
                        band_milliwatts,
                        setpoint_milliwatts,
                        ..
                    } => WorkoutTargetStatus::Power {
                        lower_watts: f64::from(band_milliwatts.lower) / 1000.0,
                        upper_watts: f64::from(band_milliwatts.upper) / 1000.0,
                        setpoint_watts: f64::from(setpoint_milliwatts) / 1000.0,
                    },
                    ResolvedTarget::HeartRate { band_millibpm } => WorkoutTargetStatus::HeartRate {
                        lower_bpm: f64::from(band_millibpm.lower) / 1000.0,
                        upper_bpm: f64::from(band_millibpm.upper) / 1000.0,
                    },
                };
                (ending, target)
            }
            ResolvedPrescription::TimedPowerRamp {
                duration_ms,
                from_milliwatts,
                to_milliwatts,
            } => (
                WorkoutEnding::Time {
                    milliseconds: duration_ms.to_string(),
                },
                WorkoutTargetStatus::Ramp {
                    from_watts: f64::from(from_milliwatts) / 1000.0,
                    to_watts: f64::from(to_milliwatts) / 1000.0,
                    setpoint_watts: f64::from(prescription.power_milliwatts_at(elapsed_ms)?)
                        / 1000.0,
                },
            ),
        };
        Some(WorkoutIntervalStatus {
            step_id: authored.id.clone(),
            name: if authored.label.is_empty() {
                format!("Interval {}", ordinal + 1)
            } else {
                authored.label.clone()
            },
            notes: authored.notes.clone(),
            ending,
            target,
            cadence: authored.cadence_rpm.map(Into::into),
            cues: authored
                .cues
                .iter()
                .filter(|cue| elapsed_ms >= cue.timing.offset_ms())
                .map(|cue| cue.text.clone())
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workout_cue_banner_uses_active_interval_time_through_pause_and_resume() {
        let mut step = crate::test_support::watts_step("work", 150);
        step.cues = vec![Cue {
            timing: CueTiming::AtMs(2000),
            text: "Lift cadence".into(),
        }];
        let plan = Workout::validate(WorkoutDraft {
            header: Header {
                version: 1,
                id: "recipe".into(),
                name: "Training".into(),
                sport: Sport::Cycling,
            },
            nodes: vec![
                NodeDraft::Step(step),
                NodeDraft::Step(crate::test_support::watts_step("next", 125)),
            ],
        })
        .unwrap()
        .resolve(
            AthleteSettings::validate(crate::test_support::athlete(None)).unwrap(),
            0,
            vec![],
        )
        .unwrap();
        let progress = |now_ms| Progress {
            now_ms,
            sources: None,
            control_ready: false,
        };
        let (mut run, _) =
            Execution::start(plan, "ride".into(), ExecutionMode::Guidance, progress(0)).unwrap();
        let cues = |run: &Execution| {
            WorkoutStatus::project(
                &run.snapshot(),
                run.plan(),
                "ride",
                0,
                RecordingState::Recording,
            )
            .active_cues
        };
        run.update(progress(1999), WorkoutIntent::Observe);
        assert!(cues(&run).is_empty());
        run.update(progress(2000), WorkoutIntent::Observe);
        assert_eq!(cues(&run), ["Lift cadence"]);
        run.update(progress(3000), WorkoutIntent::Pause(PauseReason::User));
        run.update(progress(63_000), WorkoutIntent::Observe);
        assert_eq!(cues(&run), ["Lift cadence"]);
        run.update(
            progress(63_000),
            WorkoutIntent::Resume(&run.snapshot().cursor),
        );
        run.update(
            progress(64_000),
            WorkoutIntent::Next(&run.snapshot().cursor),
        );
        assert_eq!(run.snapshot().ordinal, Some(1));
        assert_eq!(cues(&run), ["Lift cadence"]);
        run.update(progress(71_999), WorkoutIntent::Observe);
        assert_eq!(cues(&run), ["Lift cadence"]);
        run.update(progress(72_000), WorkoutIntent::Observe);
        assert!(cues(&run).is_empty());
    }
}
