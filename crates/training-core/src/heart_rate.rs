//! Pure BLE Heart Rate Service 1.0 measurement decoder (0x2A37).
//! Wire values are preserved; eligibility/freshness belongs to source selection.
use std::fmt;

const MAX_PAYLOAD_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorContact {
    Unsupported,
    NotDetected,
    Detected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartRateMeasurement {
    pub beats_per_minute: u16,
    pub sensor_contact: SensorContact,
    /// HRS 1.0 section 3.1.1.3: accumulated kilo joules, not instantaneous power.
    pub energy_expended_kj: Option<u16>,
    /// Oldest first, each tick is 1/1024 second; no milliseconds rounding.
    pub rr_intervals_1024ths: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartRateError {
    Truncated { expected: usize, actual: usize },
    ReservedFlags(u8),
    UnexpectedLength { expected: usize, actual: usize },
    IncompleteRrInterval,
    PayloadLimit,
}
impl fmt::Display for HeartRateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { expected, actual } => write!(
                f,
                "truncated HR value: expected {expected} bytes, received {actual}"
            ),
            Self::ReservedFlags(flags) => write!(f, "unsupported HR flags: {flags:#04x}"),
            Self::UnexpectedLength { expected, actual } => write!(
                f,
                "unsupported HR length: expected {expected} bytes, received {actual}"
            ),
            Self::IncompleteRrInterval => f.write_str("incomplete HR RR interval"),
            Self::PayloadLimit => f.write_str("HR value exceeds parser payload limit"),
        }
    }
}
impl std::error::Error for HeartRateError {}

pub fn decode_measurement(bytes: &[u8]) -> Result<HeartRateMeasurement, HeartRateError> {
    if bytes.len() > MAX_PAYLOAD_BYTES {
        return Err(HeartRateError::PayloadLimit);
    }
    let flags = *bytes.first().ok_or(HeartRateError::Truncated {
        expected: 1,
        actual: 0,
    })?;
    if flags & 0xe0 != 0 {
        return Err(HeartRateError::ReservedFlags(flags));
    }
    let hr_bytes = if flags & 1 == 0 { 1 } else { 2 };
    let energy_present = flags & 8 != 0;
    let rr_present = flags & 16 != 0;
    let fixed_size = 1 + hr_bytes + if energy_present { 2 } else { 0 };
    let minimum = fixed_size + if rr_present { 2 } else { 0 };
    if bytes.len() < minimum {
        return Err(HeartRateError::Truncated {
            expected: minimum,
            actual: bytes.len(),
        });
    }
    if !rr_present && bytes.len() != fixed_size {
        return Err(HeartRateError::UnexpectedLength {
            expected: fixed_size,
            actual: bytes.len(),
        });
    }
    let (rr_words, remainder) = bytes[fixed_size..].as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(HeartRateError::IncompleteRrInterval);
    }
    let beats_per_minute = if hr_bytes == 1 {
        u16::from(bytes[1])
    } else {
        u16::from_le_bytes([bytes[1], bytes[2]])
    };
    let sensor_contact = if flags & 4 == 0 {
        SensorContact::Unsupported
    } else if flags & 2 == 0 {
        SensorContact::NotDetected
    } else {
        SensorContact::Detected
    };
    let energy_expended_kj = if energy_present {
        Some(u16::from_le_bytes([
            bytes[1 + hr_bytes],
            bytes[2 + hr_bytes],
        ]))
    } else {
        None
    };
    let rr_intervals_1024ths = rr_words
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    Ok(HeartRateMeasurement {
        beats_per_minute,
        sensor_contact,
        energy_expended_kj,
        rr_intervals_1024ths,
    })
}
