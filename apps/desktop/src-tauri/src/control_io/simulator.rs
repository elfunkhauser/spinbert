//! Synthetic trainer endpoint. No Bluetooth operations or physical-response claims.
use super::{ControlEvent, ControlWriter};
use crate::{ElapsedClock, control_dispatch::DispatchFence};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use training_core::ftms::{
    control::{Features, InclinationRange, PowerRange},
    procedure::{Capabilities, Command},
    targets::{SimulationLimits, SimulationParameters, Target},
};

pub const CAPABILITIES: Capabilities = Capabilities {
    resistance_limits: Some(training_core::ftms::targets::ResistanceLimits {
        minimum_tenths: 10,
        maximum_tenths: 200,
        increment_tenths: 5,
    }),
    inclination_range: Some(InclinationRange {
        minimum_tenths_percent: -50,
        maximum_tenths_percent: 150,
        increment_tenths_percent: 1,
    }),
    simulation_limits: Some(SimulationLimits {
        minimum_grade_hundredths_percent: -500,
        maximum_grade_hundredths_percent: 1500,
    }),
    features: Features {
        measurement_bits: (1 << 1) | (1 << 2) | (1 << 14), // Cadence, total distance, power.
        target_bits: (1 << 1) | (1 << 2) | (1 << 3) | (1 << 13),
    },
    power_range: Some(PowerRange {
        minimum_watts: 50,
        maximum_watts: 600,
        increment_watts: 1,
    }),
};

#[derive(Debug, Clone, Copy, Default)]
pub enum Scenario {
    #[default]
    Acknowledge,
    RejectPower,
    #[cfg(test)]
    RejectReset,
    DropPowerResponse,
    DropStopResponse,
    MalformedPowerResponse,
    LoseControlOnPower,
    DisconnectOnPower,
}

// The simulated rider is already pedalling in free ride when the link opens.
#[derive(PartialEq)]
enum Motion {
    FreeRide,
    Started,
    Stopped,
}

pub fn connection(
    generation: u64,
    fence: Arc<DispatchFence>,
    origin: ElapsedClock,
    scenario: Scenario,
) -> (
    ControlWriter,
    mpsc::Receiver<ControlEvent>,
    watch::Receiver<Option<Target>>,
) {
    let (events, received) = mpsc::channel(8);
    let (target, targets) = watch::channel(None);
    let mut owned = false;
    let mut motion = Motion::FreeRide;
    let writer = ControlWriter::spawn(
        generation,
        fence,
        move || origin.elapsed_ms(),
        move |bytes| {
            let opcode = bytes[0];
            let command = match bytes.as_slice() {
                [0] => Some(Command::Acquire),
                [1] => Some(Command::Reset),
                [3, low, high] => Some(Command::Inclination(i16::from_le_bytes([*low, *high]))),
                [4, tenths] => Some(Command::Resistance(*tenths)),
                [5, low, high] => Some(Command::Power(i16::from_le_bytes([*low, *high]))),
                [7] => Some(Command::Start),
                [8, 1] => Some(Command::Stop),
                [8, 2] => Some(Command::Pause),
                [0x11, wind_lo, wind_hi, grade_lo, grade_hi, rolling, wind] => {
                    Some(Command::Simulation(SimulationParameters {
                        wind_millimeters_per_second: i16::from_le_bytes([*wind_lo, *wind_hi]),
                        grade_hundredths_percent: i16::from_le_bytes([*grade_lo, *grade_hi]),
                        rolling_coefficient_ten_thousandths: *rolling,
                        wind_coefficient_hundredths: *wind,
                    }))
                }
                _ => None,
            };
            let result = match command {
                Some(Command::Acquire) => {
                    owned = true;
                    1
                }
                _ if !owned => 5,
                Some(Command::Start) if motion == Motion::Started => 4,
                Some(Command::Stop | Command::Pause) if motion == Motion::Stopped => 4,
                Some(Command::Power(watts))
                    if !CAPABILITIES.power_range.unwrap().contains(watts) =>
                {
                    3
                }
                Some(Command::Resistance(level))
                    if !CAPABILITIES.resistance_limits.unwrap().contains(level) =>
                {
                    3
                }
                Some(Command::Inclination(grade))
                    if !CAPABILITIES.inclination_range.unwrap().contains(grade) =>
                {
                    3
                }
                Some(Command::Simulation(parameters))
                    if !CAPABILITIES.simulation_limits.unwrap().contains(parameters) =>
                {
                    3
                }
                Some(Command::Power(_)) if matches!(scenario, Scenario::RejectPower) => 4,
                #[cfg(test)]
                Some(Command::Reset) if matches!(scenario, Scenario::RejectReset) => 4,
                Some(_) => 1,
                None => 2,
            };
            let at_ms = origin.elapsed_ms();
            let mut acknowledged = false;
            let event = match (opcode, scenario) {
                (5, Scenario::DropPowerResponse) => None,
                (8, Scenario::DropStopResponse) if command == Some(Command::Stop) => None,
                (5, Scenario::DisconnectOnPower) => Some(ControlEvent::Disconnected { generation }),
                (5, Scenario::LoseControlOnPower) => {
                    owned = false;
                    Some(ControlEvent::Status {
                        generation,
                        received_at_ms: at_ms,
                        bytes: vec![0xff],
                    })
                }
                (5, Scenario::MalformedPowerResponse) => Some(ControlEvent::Indication {
                    generation,
                    received_at_ms: at_ms,
                    bytes: vec![0x80, 5],
                }),
                _ => {
                    acknowledged = result == 1;
                    Some(ControlEvent::Indication {
                        generation,
                        received_at_ms: at_ms,
                        bytes: vec![0x80, opcode, result],
                    })
                }
            };
            // A successful synthetic GATT write is distinct from the FTMS response.
            let sent = event.map_or(Ok(()), |event| {
                events
                    .try_send(event)
                    .map_err(|_| btleplug::Error::NotConnected)
            });
            if sent.is_ok()
                && acknowledged
                && let Some(command) = command
            {
                match command {
                    Command::Reset => {
                        owned = false;
                        motion = Motion::FreeRide;
                        target.send_replace(None);
                    }
                    Command::Start => motion = Motion::Started,
                    Command::Stop | Command::Pause => {
                        motion = Motion::Stopped;
                        target.send_replace(None);
                    }
                    _ if let Some(setting) = command.target() => {
                        if motion == Motion::Stopped {
                            motion = Motion::FreeRide;
                        }
                        target.send_replace(Some(setting));
                    }
                    _ => {}
                }
            }
            async move { sent }
        },
    );
    (writer, received, targets)
}
