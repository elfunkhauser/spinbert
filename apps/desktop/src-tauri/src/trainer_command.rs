//! Shared command codec for IPC and persisted procedure evidence.
use serde::{Deserialize, Serialize};
use training_core::ftms::procedure::Command;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrainerCommand {
    Acquire,
    Reset,
    Power {
        watts: i16,
    },
    Resistance {
        tenths_level: u8,
    },
    Inclination {
        tenths_percent: i16,
    },
    Simulation {
        wind_millimeters_per_second: i16,
        grade_hundredths_percent: i16,
        rolling_coefficient_ten_thousandths: u8,
        wind_coefficient_hundredths: u8,
    },
    Start,
    Stop,
    Pause,
}
impl From<TrainerCommand> for Command {
    fn from(value: TrainerCommand) -> Self {
        match value {
            TrainerCommand::Acquire => Self::Acquire,
            TrainerCommand::Reset => Self::Reset,
            TrainerCommand::Power { watts } => Self::Power(watts),
            TrainerCommand::Resistance { tenths_level } => Self::Resistance(tenths_level),
            TrainerCommand::Inclination { tenths_percent } => Self::Inclination(tenths_percent),
            TrainerCommand::Simulation {
                wind_millimeters_per_second,
                grade_hundredths_percent,
                rolling_coefficient_ten_thousandths,
                wind_coefficient_hundredths,
            } => Self::Simulation(training_core::ftms::targets::SimulationParameters {
                wind_millimeters_per_second,
                grade_hundredths_percent,
                rolling_coefficient_ten_thousandths,
                wind_coefficient_hundredths,
            }),
            TrainerCommand::Start => Self::Start,
            TrainerCommand::Stop => Self::Stop,
            TrainerCommand::Pause => Self::Pause,
        }
    }
}
impl From<Command> for TrainerCommand {
    fn from(value: Command) -> Self {
        match value {
            Command::Acquire => Self::Acquire,
            Command::Reset => Self::Reset,
            Command::Power(watts) => Self::Power { watts },
            Command::Resistance(tenths_level) => Self::Resistance { tenths_level },
            Command::Inclination(tenths_percent) => Self::Inclination { tenths_percent },
            Command::Simulation(parameters) => Self::Simulation {
                wind_millimeters_per_second: parameters.wind_millimeters_per_second,
                grade_hundredths_percent: parameters.grade_hundredths_percent,
                rolling_coefficient_ten_thousandths: parameters.rolling_coefficient_ten_thousandths,
                wind_coefficient_hundredths: parameters.wind_coefficient_hundredths,
            },
            Command::Start => Self::Start,
            Command::Stop => Self::Stop,
            Command::Pause => Self::Pause,
        }
    }
}

impl From<training_core::ftms::targets::Target> for TrainerCommand {
    fn from(value: training_core::ftms::targets::Target) -> Self {
        use training_core::ftms::targets::Target;
        let command = match value {
            Target::Power(value) => Command::Power(value),
            Target::Resistance(value) => Command::Resistance(value),
            Target::Inclination(value) => Command::Inclination(value),
            Target::Simulation(value) => Command::Simulation(value),
        };
        command.into()
    }
}

impl TrainerCommand {
    pub fn description(self) -> String {
        match self {
            Self::Acquire => "Acquire control".into(),
            Self::Reset => "Reset".into(),
            Self::Start => "Start".into(),
            Self::Stop => "Stop".into(),
            Self::Pause => "Pause".into(),
            Self::Power { watts } => format!("ERG {watts} W"),
            Self::Resistance {
                tenths_level: tenths,
            } => format!("Resistance {:.1} level", f64::from(tenths) / 10.0),
            Self::Inclination {
                tenths_percent: tenths,
            } => format!("Inclination {:.1}%", f64::from(tenths) / 10.0),
            Self::Simulation {
                wind_millimeters_per_second,
                grade_hundredths_percent,
                rolling_coefficient_ten_thousandths,
                wind_coefficient_hundredths,
            } => format!(
                "Simulation {:.2}% · wind {:.3} m/s · Crr {:.4} · Cw {:.2}",
                f64::from(grade_hundredths_percent) / 100.0,
                f64::from(wind_millimeters_per_second) / 1000.0,
                f64::from(rolling_coefficient_ten_thousandths) / 10000.0,
                f64::from(wind_coefficient_hundredths) / 100.0,
            ),
        }
    }
}
