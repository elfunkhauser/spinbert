//! Read-only FTMS control metadata. Wire contract: docs/protocols/ftms-control.md.
use super::FtmsError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features {
    pub measurement_bits: u32,
    pub target_bits: u32,
}

impl Features {
    pub fn decode(bytes: &[u8]) -> Result<Self, FtmsError> {
        let [a, b, c, d, e, f, g, h] = exact::<8>(bytes)?;
        Ok(Self {
            measurement_bits: u32::from_le_bytes([a, b, c, d]),
            target_bits: u32::from_le_bytes([e, f, g, h]),
        })
    }

    pub fn measures_power(self) -> bool {
        self.measurement_bits & (1 << 14) != 0
    }

    pub fn targets_power(self) -> bool {
        self.target_bits & (1 << 3) != 0
    }

    pub fn targets_resistance(self) -> bool {
        self.target_bits & (1 << 2) != 0
    }

    pub fn targets_inclination(self) -> bool {
        self.target_bits & (1 << 1) != 0
    }

    pub fn simulates_indoor_bike(self) -> bool {
        self.target_bits & (1 << 13) != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerRange {
    pub minimum_watts: i16,
    pub maximum_watts: i16,
    pub increment_watts: u16,
}

impl PowerRange {
    pub fn decode(bytes: &[u8]) -> Result<Self, FtmsError> {
        let (minimum_watts, maximum_watts, increment_watts) = signed_range(bytes)?;
        Ok(Self {
            minimum_watts,
            maximum_watts,
            increment_watts,
        })
    }

    pub fn contains(self, watts: i16) -> bool {
        on_grid(
            watts,
            self.minimum_watts,
            self.maximum_watts,
            self.increment_watts,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InclinationRange {
    pub minimum_tenths_percent: i16,
    pub maximum_tenths_percent: i16,
    pub increment_tenths_percent: u16,
}

impl InclinationRange {
    pub fn decode(bytes: &[u8]) -> Result<Self, FtmsError> {
        let (minimum_tenths_percent, maximum_tenths_percent, increment_tenths_percent) =
            signed_range(bytes)?;
        Ok(Self {
            minimum_tenths_percent,
            maximum_tenths_percent,
            increment_tenths_percent,
        })
    }

    pub fn contains(self, tenths_percent: i16) -> bool {
        on_grid(
            tenths_percent,
            self.minimum_tenths_percent,
            self.maximum_tenths_percent,
            self.increment_tenths_percent,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcedureResult {
    Success,
    UnsupportedOpcode,
    InvalidParameter,
    Failed,
    ControlNotPermitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlResponse {
    pub request_opcode: u8,
    pub result: ProcedureResult,
}

impl ControlResponse {
    /// Common three-byte response. Spin-down response parameters are outside this subset.
    pub fn decode(bytes: &[u8]) -> Result<Self, FtmsError> {
        let [opcode, request_opcode, result] = exact::<3>(bytes)?;
        if opcode != 0x80 {
            return Err(FtmsError::InvalidControlValue);
        }
        let result = match result {
            1 => ProcedureResult::Success,
            2 => ProcedureResult::UnsupportedOpcode,
            3 => ProcedureResult::InvalidParameter,
            4 => ProcedureResult::Failed,
            5 => ProcedureResult::ControlNotPermitted,
            _ => return Err(FtmsError::InvalidControlValue),
        };
        Ok(Self {
            request_opcode,
            result,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineStatus {
    Reset,
    Stopped,
    Paused,
    SafetyStop,
    Started,
    InclinationChanged { tenths_percent: i16 },
    ResistanceChanged { tenths_level: i16 },
    PowerChanged { watts: i16 },
    ControlLost,
}

impl MachineStatus {
    /// Decode the control-relevant subset. Other opcodes are explicitly unsupported.
    /// A status update is not a Control Point response or proof of our ownership.
    pub fn decode(bytes: &[u8]) -> Result<Self, FtmsError> {
        let Some(&opcode) = bytes.first() else {
            return Err(FtmsError::Truncated {
                expected: 1,
                actual: 0,
            });
        };
        match opcode {
            0x01 | 0x03 | 0x04 | 0xff => {
                exact::<1>(bytes)?;
                Ok(match opcode {
                    0x01 => Self::Reset,
                    0x03 => Self::SafetyStop,
                    0x04 => Self::Started,
                    _ => Self::ControlLost,
                })
            }
            0x02 => {
                let [_, action] = exact::<2>(bytes)?;
                match action {
                    1 => Ok(Self::Stopped),
                    2 => Ok(Self::Paused),
                    _ => Err(FtmsError::InvalidControlValue),
                }
            }
            0x06..=0x08 => {
                let [_, lo, hi] = exact::<3>(bytes)?;
                let value = i16::from_le_bytes([lo, hi]);
                Ok(match opcode {
                    0x06 => Self::InclinationChanged {
                        tenths_percent: value,
                    },
                    0x07 => Self::ResistanceChanged {
                        tenths_level: value,
                    },
                    _ => Self::PowerChanged { watts: value },
                })
            }
            _ => Err(FtmsError::UnsupportedStatus(opcode)),
        }
    }
}

pub(super) fn signed_range(bytes: &[u8]) -> Result<(i16, i16, u16), FtmsError> {
    let [a, b, c, d, e, f] = exact::<6>(bytes)?;
    let minimum = i16::from_le_bytes([a, b]);
    let maximum = i16::from_le_bytes([c, d]);
    let increment = u16::from_le_bytes([e, f]);
    if minimum > maximum || increment == 0 {
        return Err(FtmsError::InvalidRange);
    }
    Ok((minimum, maximum, increment))
}

pub(super) fn on_grid(value: i16, minimum: i16, maximum: i16, increment: u16) -> bool {
    increment != 0
        && value >= minimum
        && value <= maximum
        && (i32::from(value) - i32::from(minimum)) % i32::from(increment) == 0
}

fn exact<const N: usize>(bytes: &[u8]) -> Result<[u8; N], FtmsError> {
    bytes.try_into().map_err(|_| {
        if bytes.len() < N {
            FtmsError::Truncated {
                expected: N,
                actual: bytes.len(),
            }
        } else {
            FtmsError::LayoutMismatch {
                expected: N,
                actual: bytes.len(),
            }
        }
    })
}
