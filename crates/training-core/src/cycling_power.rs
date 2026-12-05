//! Pure CPS 1.1 Cycling Power Measurement subset (0x2A63).
//! See docs/protocols/cycling-power.md for reviewed and intentionally skipped fields.
use std::fmt;

// Presence bits and byte widths in wire order. Reference/source/indicator bits add no bytes.
const OPTIONAL_FIELDS: [(u16, usize); 10] = [
    (1 << 0, 1),
    (1 << 2, 2),
    (1 << 4, 6),
    (1 << 5, 4),
    (1 << 6, 4),
    (1 << 7, 4),
    (1 << 8, 3),
    (1 << 9, 2),
    (1 << 10, 2),
    (1 << 11, 2),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PedalBalance {
    pub half_percent: u8,
    pub left_reference: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccumulatedTorque {
    pub raw_32nds_nm: u16,
    pub crank_based: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WheelRevolutions {
    pub cumulative: u32,
    pub last_event_2048ths: u16,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrankRevolutions {
    pub cumulative: u16,
    pub last_event_1024ths: u16,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CyclingPowerMeasurement {
    pub flags: u16,
    pub watts: i16,
    pub pedal_balance: Option<PedalBalance>,
    pub accumulated_torque: Option<AccumulatedTorque>,
    pub wheel: Option<WheelRevolutions>,
    pub crank: Option<CrankRevolutions>,
    pub accumulated_energy_kj: Option<u16>,
    /// Calibration action requested by the sensor, not a command or a fabricated zero.
    pub offset_compensation_required: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CyclingPowerError {
    Truncated { expected: usize, actual: usize },
    UnexpectedLength { expected: usize, actual: usize },
    ReservedFlags(u16),
    ConflictingMeasurementContext,
}
impl fmt::Display for CyclingPowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { expected, actual } => write!(
                f,
                "truncated cycling power: expected {expected} bytes, received {actual}"
            ),
            Self::UnexpectedLength { expected, actual } => write!(
                f,
                "unsupported cycling power length: expected {expected} bytes, received {actual}"
            ),
            Self::ReservedFlags(flags) => {
                write!(f, "unsupported cycling power flags: {flags:#06x}")
            }
            Self::ConflictingMeasurementContext => {
                f.write_str("cycling power contains both force and torque magnitude contexts")
            }
        }
    }
}
impl std::error::Error for CyclingPowerError {}

pub fn decode_measurement(bytes: &[u8]) -> Result<CyclingPowerMeasurement, CyclingPowerError> {
    if bytes.len() < 4 {
        return Err(CyclingPowerError::Truncated {
            expected: 4,
            actual: bytes.len(),
        });
    }
    let flags = u16::from_le_bytes([bytes[0], bytes[1]]);
    if flags & 0xe000 != 0 {
        return Err(CyclingPowerError::ReservedFlags(flags));
    }
    if flags & 0xc0 == 0xc0 {
        return Err(CyclingPowerError::ConflictingMeasurementContext);
    }
    let mut offsets = [None; 10];
    let mut expected = 4;
    for (index, (flag, width)) in OPTIONAL_FIELDS.into_iter().enumerate() {
        if flags & flag != 0 {
            offsets[index] = Some(expected);
            expected += width;
        }
    }
    if bytes.len() < expected {
        return Err(CyclingPowerError::Truncated {
            expected,
            actual: bytes.len(),
        });
    }
    if bytes.len() != expected {
        return Err(CyclingPowerError::UnexpectedLength {
            expected,
            actual: bytes.len(),
        });
    }
    Ok(CyclingPowerMeasurement {
        flags,
        watts: i16::from_le_bytes([bytes[2], bytes[3]]),
        pedal_balance: offsets[0].map(|o| PedalBalance {
            half_percent: bytes[o],
            left_reference: flags & 2 != 0,
        }),
        accumulated_torque: offsets[1].map(|o| AccumulatedTorque {
            raw_32nds_nm: u16::from_le_bytes([bytes[o], bytes[o + 1]]),
            crank_based: flags & 8 != 0,
        }),
        wheel: offsets[2].map(|o| WheelRevolutions {
            cumulative: u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]),
            last_event_2048ths: u16::from_le_bytes([bytes[o + 4], bytes[o + 5]]),
        }),
        crank: offsets[3].map(|o| CrankRevolutions {
            cumulative: u16::from_le_bytes([bytes[o], bytes[o + 1]]),
            last_event_1024ths: u16::from_le_bytes([bytes[o + 2], bytes[o + 3]]),
        }),
        accumulated_energy_kj: offsets[9].map(|o| u16::from_le_bytes([bytes[o], bytes[o + 1]])),
        offset_compensation_required: flags & (1 << 12) != 0,
    })
}
