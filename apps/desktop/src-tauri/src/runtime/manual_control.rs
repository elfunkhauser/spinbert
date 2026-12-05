use super::*;
use serde::Serialize;
use training_core::ftms::control::ProcedureResult;
use training_core::ftms::procedure::{Capabilities, Command, ControlError, Fault, Outcome, State};
use ts_rs::TS;

pub use training_desktop::trainer_command::TrainerCommand;
pub use training_desktop::workout_preflight::TargetPowerRange;
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SlopeRange {
    pub minimum_percent: f64,
    pub maximum_percent: f64,
    pub increment_percent: f64,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlopeControl {
    Inclination { range: SlopeRange },
    Simulation { range: SlopeRange },
    Unavailable { reason: String },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResistanceControl {
    Available {
        minimum_level: f64,
        maximum_level: f64,
        increment_level: f64,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TrainerControl {
    pub generation: String,
    pub nudge_base_watts: Option<i16>,
    pub edit_revision: Option<String>,
    pub ready: bool,
    pub owned: bool,
    pub can_acquire: bool,
    pub confirmation_required: bool,
    pub control_failed: bool,
    pub warning_operation: Option<String>,
    pub stop_notice: Option<String>,
    pub pending: Option<TrainerCommand>,
    pub queued: Option<TrainerCommand>,
    pub requested_setting: Option<String>,
    pub acknowledged_setting: Option<String>,
    pub acknowledged: Option<TrainerCommand>,
    pub slope_control: SlopeControl,
    pub simulation_control: SlopeControl,
    pub resistance_control: ResistanceControl,
    pub stop_required: bool,
    pub erg_stop_required: bool,
    pub power_range: Option<TargetPowerRange>,
    pub message: String,
}
impl TrainerControl {
    pub fn project(status: crate::recording_service::ControlStatus) -> Self {
        let core = status.snapshot;
        let rejected_stop = matches!(
            status.outcome,
            Some(
                Outcome::Rejected {
                    command: Command::Stop,
                    ..
                } | Outcome::NotSubmitted(Command::Stop)
                    | Outcome::AttRejected(Command::Stop)
            )
        );
        let stop_unconfirmed = status.stop_unconfirmed
            || rejected_stop
            || (!status.transport_ready && core.stop_required);
        let message = match (core.state, status.outcome) {
            _ if rejected_stop => crate::recording_service::STOP_UNCONFIRMED.into(),
            (State::Uncertain(fault), _) => control_error(ControlError::Fault(fault)).message,
            (
                _,
                Some(
                    Outcome::Rejected {
                        command: Command::Reset,
                        ..
                    }
                    | Outcome::NotSubmitted(Command::Reset)
                    | Outcome::AttRejected(Command::Reset),
                ),
            ) => "Trainer Reset was not confirmed. Disconnect and reconnect the trainer.".into(),
            (
                _,
                Some(Outcome::Rejected {
                    command: Command::Resistance(_),
                    result: ProcedureResult::InvalidParameter | ProcedureResult::Failed,
                }),
            ) => "The trainer rejected this resistance level. Choose another level.".into(),
            (_, Some(Outcome::Rejected { result, .. })) => match result {
                ProcedureResult::ControlNotPermitted => {
                    "Trainer control denied. Close any other trainer app and retry."
                }
                ProcedureResult::UnsupportedOpcode => {
                    "The trainer does not support this command. Choose another control mode."
                }
                ProcedureResult::InvalidParameter => {
                    "The trainer rejected the value. Choose a value within its supported range."
                }
                ProcedureResult::Failed | ProcedureResult::Success => {
                    "The trainer rejected the command. Check the trainer and retry."
                }
            }
            .into(),
            (_, Some(Outcome::NotSubmitted(_))) => "The command was not sent. Try again.".into(),
            (_, Some(Outcome::AttRejected(_))) => {
                "The trainer refused the command. Check the trainer and retry.".into()
            }
            _ if status.confirmation_required && status.transport_ready => {
                "Trainer telemetry reconnected. Retry trainer control when ready.".into()
            }
            _ if stop_unconfirmed => crate::recording_service::STOP_UNCONFIRMED.into(),
            (_, _) if core.pending.is_some() || core.queued.is_some() => {
                "Waiting for trainer confirmation.".into()
            }
            (State::Unowned, Some(Outcome::Invalidated(_))) => {
                "Trainer control released. Waiting to regain control.".into()
            }
            (State::Unowned, _) => "Requesting trainer control automatically.".into(),
            (_, _) if !status.ready => "Connect a compatible trainer in Trainer settings.".into(),
            (_, Some(Outcome::Acknowledged(Command::Stop))) => {
                "Trainer confirmed Stop. Measured power may continue while the flywheel coasts."
                    .into()
            }
            _ => "Control acquired. Only confirmed settings are shown as applied.".into(),
        };
        let resistance_control = match core.capabilities {
            Some(Capabilities { features, resistance_limits: Some(limits), .. })
                if features.targets_resistance() && limits.contains(limits.minimum_tenths) =>
                ResistanceControl::Available {
                    minimum_level: f64::from(limits.minimum_tenths) / 10.0,
                    maximum_level: f64::from(limits.maximum_tenths) / 10.0,
                    increment_level: f64::from(limits.increment_tenths) / 10.0,
                },
            Some(caps) if caps.features.targets_resistance() => ResistanceControl::Unavailable {
                reason: "The resistance range must be readable, 3 or 6 bytes, and fit the one-byte target with a valid increment.".into(),
            },
            _ => ResistanceControl::Unavailable {
                reason: "The trainer does not advertise target-resistance control.".into(),
            },
        };
        let slope_control = match core.capabilities {
            Some(Capabilities {
                features,
                inclination_range: Some(range),
                ..
            }) if features.targets_inclination() => SlopeControl::Inclination {
                range: SlopeRange {
                    minimum_percent: f64::from(range.minimum_tenths_percent) / 10.0,
                    maximum_percent: f64::from(range.maximum_tenths_percent) / 10.0,
                    increment_percent: f64::from(range.increment_tenths_percent) / 10.0,
                },
            },
            Some(caps) if caps.features.targets_inclination() => SlopeControl::Unavailable {
                reason: "Inclination needs a readable range within ±25% with zero on its grid."
                    .into(),
            },
            _ => SlopeControl::Unavailable {
                reason: "The trainer does not advertise direct inclination.".into(),
            },
        };
        let simulation_control = match core.capabilities {
            Some(Capabilities {
                features,
                simulation_limits: Some(limits),
                ..
            }) if features.simulates_indoor_bike() => SlopeControl::Simulation {
                range: SlopeRange {
                    minimum_percent: f64::from(limits.minimum_grade_hundredths_percent) / 100.0,
                    maximum_percent: f64::from(limits.maximum_grade_hundredths_percent) / 100.0,
                    increment_percent: 0.01,
                },
            },
            Some(caps) if caps.features.simulates_indoor_bike() => SlopeControl::Unavailable {
                reason: "The advertised incline capability needs a readable range within ±25% with zero on its grid."
                    .into(),
            },
            _ => SlopeControl::Unavailable {
                reason: "The trainer does not advertise indoor-bike simulation.".into(),
            },
        };
        let acknowledged = core.acknowledged_target.map(TrainerCommand::from);
        Self {
            nudge_base_watts: training_core::input::PowerNudge::base(&core).ok(),
            generation: core.generation.to_string(),
            edit_revision: status.edit_revision.map(|rev| rev.0.to_string()),
            ready: status.ready,
            owned: status.ready && core.state == State::Owned,
            can_acquire: status.can_acquire,
            confirmation_required: status.confirmation_required,
            warning_operation: status
                .write_observation
                .map(|(effect, _)| effect.operation.to_string()),
            stop_notice: stop_unconfirmed
                .then(|| crate::recording_service::STOP_UNCONFIRMED.into()),
            control_failed: matches!(core.state, State::Uncertain(_))
                || matches!(
                    status.outcome,
                    Some(
                        Outcome::Rejected { .. }
                            | Outcome::AttRejected(_)
                            | Outcome::NotSubmitted(_)
                    )
                ),

            pending: core.pending.map(|p| p.command.into()),
            queued: core.queued.map(Into::into),
            requested_setting: core
                .requested_target
                .map(|target| TrainerCommand::from(target).description()),
            acknowledged_setting: acknowledged.map(TrainerCommand::description),
            acknowledged,
            slope_control,
            simulation_control,
            resistance_control,
            stop_required: core.stop_required,
            erg_stop_required: core.erg_stop_required,
            power_range: core
                .capabilities
                .filter(|c| c.features.targets_power())
                .and_then(|c| c.power_range)
                .map(TargetPowerRange::from),
            message,
        }
    }
}
fn control_error(error: ControlError) -> AppError {
    AppError::new(
        ErrorCode::TrainerControl,
        match error {
            ControlError::StaleTarget => {
                "Trainer target changed. Check the current watts and retry.".into()
            }
            ControlError::StaleGeneration => {
                "Trainer connection changed. Review the current trainer before retrying.".into()
            }
            ControlError::OwnershipRequired => "Acquire trainer control first.".into(),
            ControlError::AlreadyOwned => "Trainer control is already acquired.".into(),
            ControlError::StopRequired => {
                "Stop ERG and wait for trainer confirmation before changing mode.".into()
            }
            ControlError::Busy => {
                "Trainer cleanup or another operation is pending. Wait before retrying.".into()
            }
            ControlError::Unsupported => {
                "The requested control mode has no verified capabilities or operating range.".into()
            }
            ControlError::InvalidTarget => {
                "Choose a value within the validated range and increment for this control mode."
                    .into()
            }
            ControlError::Unavailable => {
                "Trainer control is unavailable. Reconnect before retrying.".into()
            }
            ControlError::Fault(fault) => {
                let reason = match fault {
                    Fault::Interrupted => "Trainer control was interrupted.",
                    Fault::Timeout => "The trainer did not respond in time.",
                    Fault::AmbiguousWrite => "Command delivery is uncertain.",
                    Fault::InvalidResponse => "The trainer sent an invalid response.",
                    Fault::ControlLost => "The trainer revoked control.",
                    Fault::ClockInvalid => "Trainer command timing failed.",
                    Fault::CounterExhausted => "The trainer session reached its command limit.",
                };
                format!("{reason} Reconnect in Trainer settings.")
            }
        },
    )
}

// Simulation wind and coefficients are set by the native adapter.
#[derive(Debug, Clone, Copy, serde::Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrainerIntent {
    Acquire,
    Power { watts: i16 },
    Resistance { tenths_level: u8 },
    Inclination { tenths_percent: i16 },
    Simulation { grade_hundredths_percent: i16 },
    Start { target: TrainerCommand },
    Stop,
}

impl TrainerIntent {
    pub(crate) fn command(self) -> Command {
        match self {
            Self::Acquire => Command::Acquire,
            Self::Power { watts } => Command::Power(watts),
            Self::Resistance { tenths_level } => Command::Resistance(tenths_level),
            Self::Inclination { tenths_percent } => Command::Inclination(tenths_percent),
            Self::Simulation {
                grade_hundredths_percent,
            } => Command::Simulation(
                training_core::ftms::targets::SimulationParameters::for_grade(
                    grade_hundredths_percent,
                ),
            ),
            Self::Start { .. } => Command::Start,
            Self::Stop => Command::Stop,
        }
    }
}

#[tauri::command]
pub async fn control_trainer(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    generation: String,
    command: TrainerIntent,
    edit_revision: Option<String>,
) -> Result<TrainerControl, AppError> {
    let generation = generation
        .parse::<u64>()
        .map_err(|_| control_error(ControlError::StaleGeneration))?;
    let service = runtime
        .service()?
        .ok_or_else(|| control_error(ControlError::Unavailable))?;
    let expected_target = match command {
        TrainerIntent::Start { target } => Command::from(target).target(),
        _ => None,
    };
    let command = command.command();
    let revision = if command.target().is_some() || command == Command::Start {
        Some(
            edit_revision
                .as_deref()
                .and_then(|r| r.parse().ok())
                .map(training_desktop::control_dispatch::Revision)
                .ok_or_else(|| control_error(ControlError::Busy))?,
        )
    } else {
        None
    };
    let status = service
        .trainer_command_at(generation, command, revision, expected_target)
        .await
        .map_err(control_error)?;
    Ok(TrainerControl::project(status))
}

#[tauri::command]
pub async fn nudge_power(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    generation: String,
    delta: i16,
    seen_target: Option<i16>,
    edit_revision: String,
) -> Result<TrainerControl, AppError> {
    let generation = generation
        .parse::<u64>()
        .map_err(|_| control_error(ControlError::StaleGeneration))?;
    let nudge = training_core::input::PowerNudge::try_from(delta).map_err(control_error)?;
    let service = runtime
        .service()?
        .ok_or_else(|| control_error(ControlError::Unavailable))?;
    let status = service
        .nudge_power(
            generation,
            nudge,
            seen_target,
            training_desktop::control_dispatch::Revision(
                edit_revision
                    .parse()
                    .map_err(|_| control_error(ControlError::Busy))?,
            ),
        )
        .await
        .map_err(|cause| {
            if cause == ControlError::Unavailable
                && service.control_snapshot().is_some_and(|snapshot| {
                    snapshot.state == State::Owned
                        && !matches!(
                            snapshot.acknowledged_target,
                            Some(training_core::ftms::targets::Target::Power(_))
                        )
                })
            {
                AppError::new(
                    ErrorCode::TrainerControl,
                    "Set an ERG power target first, then use the watt shortcuts.",
                )
            } else {
                control_error(cause)
            }
        })?;
    Ok(TrainerControl::project(status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::Manager;
    use training_core::ftms::targets::Target;

    #[tokio::test]
    async fn native_manual_control_validates_scope_range_and_confirmation_without_recording() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime.connect("simulated-ftms", None).await.unwrap();
        let service = runtime.lock().unwrap().recording.clone().unwrap();
        let app = tauri::test::mock_builder()
            .manage(runtime.clone())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while service.control_snapshot().unwrap().state != State::Owned {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let generation = service.control_snapshot().unwrap().generation.to_string();
            let revision = || {
                service
                    .control_state()
                    .unwrap()
                    .edit_revision
                    .map(|r| r.0.to_string())
            };
            let before = TrainerControl::project(service.control_state().unwrap());
            assert!(before.ready);
            assert!(before.owned);
            assert_eq!(before.acknowledged_setting, None);
            assert!(
                nudge_power(
                    app.state(),
                    generation.clone(),
                    5,
                    None,
                    revision().unwrap()
                )
                .await
                .unwrap_err()
                .message
                .contains("Set an ERG power target first")
            );
            assert_eq!(before.power_range.unwrap().minimum_watts, 50);
            for watts in [49, 601] {
                assert!(
                    control_trainer(
                        app.state(),
                        generation.clone(),
                        TrainerIntent::Power { watts },
                        revision()
                    )
                    .await
                    .unwrap_err()
                    .message
                    .contains("validated range")
                );
            }
            let original_revision = service.control_fence().revision();
            assert!(
                control_trainer(app.state(), "0".into(), TrainerIntent::Stop, None)
                    .await
                    .unwrap_err()
                    .message
                    .contains("connection changed")
            );
            assert_eq!(service.control_fence().revision(), original_revision);
            let accepted = control_trainer(
                app.state(),
                generation.clone(),
                TrainerIntent::Power { watts: 183 },
                revision(),
            )
            .await
            .unwrap();
            assert_eq!(accepted.requested_setting.as_deref(), Some("ERG 183 W"));
            assert_eq!(accepted.acknowledged_setting, None);
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Power(183))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            control_trainer(app.state(), generation.clone(), TrainerIntent::Stop, None)
                .await
                .unwrap();
            while service.control_snapshot().unwrap().stop_required {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let stopped = TrainerControl::project(service.control_state().unwrap());
            assert_eq!(stopped.acknowledged_setting, None);
            assert!(stopped.message.contains("confirmed Stop"));
            use training_core::ftms::targets::SimulationParameters;
            for tenths_level in [101, 201] {
                assert!(
                    control_trainer(
                        app.state(),
                        generation.clone(),
                        TrainerIntent::Resistance { tenths_level },
                        revision()
                    )
                    .await
                    .is_err()
                );
            }
            control_trainer(
                app.state(),
                generation.clone(),
                TrainerIntent::Resistance { tenths_level: 125 },
                revision(),
            )
            .await
            .unwrap();
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Resistance(125))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(
                TrainerControl::project(service.control_state().unwrap())
                    .acknowledged_setting
                    .as_deref(),
                Some("Resistance 12.5 level")
            );
            control_trainer(
                app.state(),
                generation.clone(),
                TrainerIntent::Inclination {
                    tenths_percent: -15,
                },
                revision(),
            )
            .await
            .unwrap();
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Inclination(-15))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(
                TrainerControl::project(service.control_state().unwrap())
                    .acknowledged_setting
                    .as_deref(),
                Some("Inclination -1.5%")
            );
            let parameters = SimulationParameters {
                wind_millimeters_per_second: 0,
                grade_hundredths_percent: 250,
                rolling_coefficient_ten_thousandths: 40,
                wind_coefficient_hundredths: 51,
            };
            control_trainer(
                app.state(),
                generation,
                TrainerIntent::Simulation {
                    grade_hundredths_percent: parameters.grade_hundredths_percent,
                },
                revision(),
            )
            .await
            .unwrap();
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Simulation(parameters))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(service.status().state, "idle");
            runtime.finish_for_exit().await.unwrap();
            assert_eq!(
                service.control_snapshot().unwrap().acknowledged_target,
                None
            );
            runtime.disconnect().await.unwrap();
        })
        .await
        .expect("manual control did not converge");
        for value in [
            serde_json::json!({"kind":"power","watts":183.5}),
            serde_json::json!({"kind":"power","watts":40000}),
            serde_json::json!({"kind":"resistance","tenths_level":12.5}),
            serde_json::json!({"kind":"resistance","tenths_level":-1}),
            serde_json::json!({"kind":"resistance","tenths_level":256}),
            serde_json::json!({"kind":"bogus"}),
            serde_json::json!({"kind":"simulation","grade_hundredths_percent":0,"wind_millimeters_per_second":32767}),
        ] {
            assert!(serde_json::from_value::<TrainerIntent>(value).is_err());
        }
    }
    fn project(caps: Capabilities) -> TrainerControl {
        use training_core::ftms::procedure::ControlSession;
        let mut session = ControlSession::default();
        session.connected(1, caps, 0).unwrap();
        TrainerControl::project(crate::recording_service::ControlStatus {
            confirmation_required: false,
            stop_unconfirmed: false,
            edit_revision: None,
            snapshot: session.snapshot(),
            outcome: None,
            ready: true,
            transport_ready: true,
            can_acquire: session.can_acquire(),
            write_observation: None,
        })
    }

    #[test]
    fn rejected_stop_has_its_own_instruction_even_when_control_was_denied() {
        use training_core::ftms::procedure::ControlSession;
        for (command, expected) in [
            (
                Command::Acquire,
                "Trainer control denied. Close any other trainer app and retry.",
            ),
            (Command::Stop, crate::recording_service::STOP_UNCONFIRMED),
        ] {
            let status = crate::recording_service::ControlStatus {
                confirmation_required: false,
                stop_unconfirmed: false,
                edit_revision: None,
                snapshot: ControlSession::default().snapshot(),
                outcome: Some(Outcome::Rejected {
                    command,
                    result: ProcedureResult::ControlNotPermitted,
                }),
                ready: true,
                transport_ready: true,
                can_acquire: false,
                write_observation: None,
            };
            let control = TrainerControl::project(status);
            assert_eq!(control.message, expected);
            assert_eq!(control.stop_notice.is_some(), command == Command::Stop);
        }
    }

    #[test]
    fn a_rejected_resistance_level_preserves_control_and_the_last_confirmed_target() {
        use training_core::ftms::{
            procedure::{ControlSession, WriteResult},
            targets::ResistanceLimits,
        };
        for result_code in [0x03, 0x04] {
            let mut session = ControlSession::default();
            let mut caps = training_desktop::control_io::simulator::CAPABILITIES;
            caps.resistance_limits = ResistanceLimits::from_supported_range(&[0, 0, 100, 0, 1, 0]);
            session.connected(1, caps, 0).unwrap();
            for (time, command, response) in [
                (1, Command::Acquire, [0x80, 0x00, 0x01]),
                (2, Command::Resistance(1), [0x80, 0x04, 0x01]),
            ] {
                session.request(command, time).unwrap();
                let effect = session.next_effect(time).unwrap().unwrap();
                session.write_result(effect, WriteResult::Written, time);
                assert_eq!(
                    session.receive_response(1, &response, time),
                    Outcome::Acknowledged(command)
                );
            }

            session.request(Command::Resistance(0), 3).unwrap();
            let effect = session.next_effect(3).unwrap().unwrap();
            session.write_result(effect, WriteResult::Written, 3);
            let outcome = session.receive_response(1, &[0x80, 0x04, result_code], 3);
            let control = TrainerControl::project(crate::recording_service::ControlStatus {
                confirmation_required: false,
                stop_unconfirmed: false,
                edit_revision: None,
                snapshot: session.snapshot(),
                outcome: Some(outcome),
                ready: true,
                transport_ready: true,
                can_acquire: session.can_acquire(),
                write_observation: None,
            });
            assert!(control.owned && control.stop_required);
            assert_eq!(
                control.acknowledged,
                Some(TrainerCommand::Resistance { tenths_level: 1 })
            );
            assert_eq!(
                control.message,
                "The trainer rejected this resistance level. Choose another level."
            );

            session.request(Command::Stop, 4).unwrap();
            let effect = session.next_effect(4).unwrap().unwrap();
            session.write_result(effect, WriteResult::Written, 4);
            assert_eq!(
                session.receive_response(1, &[0x80, 0x08, 0x01], 4),
                Outcome::Acknowledged(Command::Stop)
            );
            assert!(!session.snapshot().stop_required);
        }
    }

    #[test]
    fn slope_projection_does_not_invent_simulation_limits_from_inclination_metadata() {
        use training_core::ftms::{
            control::{Features, InclinationRange},
            targets::SimulationLimits,
        };
        let mut caps = training_desktop::control_io::simulator::CAPABILITIES;
        caps.features = Features::decode(&[1, 0x40, 0, 0, 0x0c, 0xa0, 0, 0]).unwrap();
        caps.inclination_range = Some(InclinationRange {
            minimum_tenths_percent: 0,
            maximum_tenths_percent: 60,
            increment_tenths_percent: 1,
        });
        caps.simulation_limits = None;
        assert!(matches!(
            project(caps).simulation_control,
            SlopeControl::Unavailable { .. }
        ));
        caps.simulation_limits = Some(SimulationLimits {
            minimum_grade_hundredths_percent: 0,
            maximum_grade_hundredths_percent: 600,
        });
        assert!(
            matches!(project(caps).simulation_control, SlopeControl::Simulation { range } if range.minimum_percent == 0.0 && range.maximum_percent == 6.0 && range.increment_percent == 0.01)
        );
        caps.features.target_bits |= 1 << 1;
        assert!(
            matches!(project(caps).slope_control, SlopeControl::Inclination { range } if range.minimum_percent == 0.0 && range.maximum_percent == 6.0 && range.increment_percent == 0.1)
        );
    }
    #[test]
    fn resistance_projection_requires_both_feature_and_valid_proven_limits() {
        use training_core::ftms::targets::ResistanceLimits;
        let mut caps = training_desktop::control_io::simulator::CAPABILITIES;
        assert!(matches!(
            project(caps).resistance_control,
            ResistanceControl::Available {
                minimum_level: 1.0,
                maximum_level: 20.0,
                increment_level: 0.5
            }
        ));
        caps.resistance_limits = None;
        assert!(
            matches!(project(caps).resistance_control, ResistanceControl::Unavailable { reason } if reason.contains("3 or 6 bytes"))
        );
        caps.resistance_limits = Some(ResistanceLimits {
            minimum_tenths: 10,
            maximum_tenths: 200,
            increment_tenths: 0,
        });
        assert!(matches!(
            project(caps).resistance_control,
            ResistanceControl::Unavailable { .. }
        ));
        caps = training_desktop::control_io::simulator::CAPABILITIES;
        caps.features.target_bits &= !(1 << 2);
        assert!(
            matches!(project(caps).resistance_control, ResistanceControl::Unavailable { reason } if reason.contains("does not advertise"))
        );
    }
    #[tokio::test]
    async fn rapid_relative_targets_accumulate_in_the_recording_owner_without_starting_a_ride() {
        use training_core::ftms::procedure::Command;
        use training_core::input::PowerNudge;
        let dir = tempfile::tempdir().unwrap();
        let runtime = SessionRuntime::new(true);
        runtime.initialize_recording(dir.path().into()).await;
        runtime.connect("simulated-ftms", None).await.unwrap();
        let service = runtime.lock().unwrap().recording.clone().unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while service.control_snapshot().unwrap().state != State::Owned {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let generation = service.control_snapshot().unwrap().generation;
            service
                .trainer_command(generation, Command::Power(135))
                .await
                .unwrap();
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Power(135))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let (first, second) = tokio::join!(
                service.nudge_power(
                    generation,
                    PowerNudge::Up5,
                    None,
                    service.control_state().unwrap().edit_revision.unwrap()
                ),
                service.nudge_power(
                    generation,
                    PowerNudge::Up5,
                    None,
                    service.control_state().unwrap().edit_revision.unwrap()
                )
            );
            first.unwrap();
            second.unwrap();
            while service.control_snapshot().unwrap().acknowledged_target
                != Some(Target::Power(145))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(service.status().state, "idle");
            assert_eq!(
                service
                    .nudge_power(
                        generation + 1,
                        PowerNudge::Up5,
                        None,
                        service.control_state().unwrap().edit_revision.unwrap()
                    )
                    .await
                    .unwrap_err(),
                ControlError::StaleGeneration
            );
        })
        .await
        .unwrap();
        runtime.disconnect().await.unwrap();
    }
}
