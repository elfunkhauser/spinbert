//! FTMS v1.0.1 / pinned GSS Indoor Bike Data subset.
//! See docs/protocols/ftms-telemetry.md for layout and provenance.

pub mod control;
pub mod power_preview;
pub mod procedure;

use crate::activity::Quality;
use std::fmt;

const FIELD_WIDTHS: [usize; 12] = [2, 2, 2, 3, 1, 2, 2, 5, 1, 1, 2, 2];
const RECORD_TIMEOUT_MS: u64 = 3_000;
const MAX_NOTIFICATIONS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FtmsError {
    Truncated { expected: usize, actual: usize },
    LayoutMismatch { expected: usize, actual: usize },
    ReservedFlags(u16),
    InvalidRange,
    InvalidControlValue,
    UnsupportedStatus(u8),
    DuplicateFields(u16),
    RecordTimeout,
    RecordLimit,
    ClockWentBackwards,
}

impl fmt::Display for FtmsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { expected, actual } => write!(
                f,
                "truncated FTMS value: expected {expected} bytes, received {actual}"
            ),
            Self::LayoutMismatch { expected, actual } => write!(
                f,
                "unsupported FTMS length: expected {expected} bytes, received {actual}"
            ),
            Self::InvalidRange => f.write_str("invalid FTMS supported range"),
            Self::InvalidControlValue => f.write_str("invalid FTMS control value"),
            Self::UnsupportedStatus(opcode) => write!(f, "unsupported FTMS status: {opcode:#04x}"),
            Self::ReservedFlags(flags) => write!(f, "unsupported FTMS flags: {flags:#06x}"),
            Self::DuplicateFields(flags) => write!(f, "duplicate FTMS record fields: {flags:#06x}"),
            Self::RecordTimeout => f.write_str("incomplete FTMS record timed out"),
            Self::RecordLimit => f.write_str("FTMS record exceeded notification limit"),
            Self::ClockWentBackwards => f.write_str("FTMS receipt clock went backwards"),
        }
    }
}

impl std::error::Error for FtmsError {}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndoorBikeNotification {
    pub flags: u16,
    pub more_data: bool,
    pub power_watts: Option<i16>,
    pub speed_mps: Option<f64>,
    pub cadence_rpm: Option<f64>,
    pub distance_m: Option<u32>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum NotificationLayout {
    #[default]
    Standard,
    // An adapter must select this only from an evidenced identity/firmware profile.
    DeclaredPrefix {
        flags: u16,
        packet_length: usize,
    },
}

pub fn decode_indoor_bike_with_layout(
    bytes: &[u8],
    layout: NotificationLayout,
) -> Result<IndoorBikeNotification, FtmsError> {
    if bytes.len() < 2 {
        return Err(FtmsError::Truncated {
            expected: 2,
            actual: bytes.len(),
        });
    }
    let flags = u16::from_le_bytes([bytes[0], bytes[1]]);
    if flags & 0xe000 != 0 {
        return Err(FtmsError::ReservedFlags(flags));
    }
    let more_data = flags & 1 != 0;
    let mut expected = if more_data { 2 } else { 4 };
    let mut offsets = [None; 12];
    for (index, width) in FIELD_WIDTHS.iter().enumerate() {
        if flags & (1 << (index + 1)) != 0 {
            offsets[index] = Some(expected);
            expected += width;
        }
    }
    if bytes.len() < expected {
        return Err(FtmsError::Truncated {
            expected,
            actual: bytes.len(),
        });
    }
    let verified_tail = matches!(layout, NotificationLayout::DeclaredPrefix { flags: allowed_flags, packet_length } if flags == allowed_flags && bytes.len() == packet_length);
    if bytes.len() > expected && !verified_tail {
        return Err(FtmsError::LayoutMismatch {
            expected,
            actual: bytes.len(),
        });
    }
    let power_watts =
        offsets[5].map(|offset| i16::from_le_bytes([bytes[offset], bytes[offset + 1]]));
    let speed_mps =
        (!more_data).then(|| f64::from(u16::from_le_bytes([bytes[2], bytes[3]])) / 360.0);
    let cadence_rpm = offsets[1]
        .map(|offset| f64::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]])) / 2.0);
    let distance_m = offsets[3]
        .map(|offset| u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], 0]));
    Ok(IndoorBikeNotification {
        flags,
        more_data,
        power_watts,
        speed_mps,
        cadence_rpm,
        distance_m,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerSample {
    pub watts: i16,
    pub received_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricSample {
    pub value: f64,
    pub received_at_ms: u64,
    pub quality: Quality,
}
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct IndoorBikeRecord {
    pub power: Option<PowerSample>,
    /// Trainer-reported speed in m/s; an indoor estimate, not road/GPS speed.
    pub speed: Option<MetricSample>,
    /// Declared instantaneous cadence in rpm.
    pub cadence: Option<MetricSample>,
    /// Device cumulative meters, not the application's recorded-session total.
    pub distance: Option<MetricSample>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum RecordOutcome {
    Incomplete,
    Complete(IndoorBikeRecord),
    Rejected(FtmsError),
    Ignored,
}

#[derive(Debug)]
struct PendingRecord {
    started_at_ms: u64,
    count: usize,
    fields: u16,
    record: IndoorBikeRecord,
    last_received_at_ms: u64,
}

#[derive(Debug, Default)]
pub struct RecordAssembler {
    pending: Option<PendingRecord>,
    draining: bool,
    layout: NotificationLayout,
}

impl RecordAssembler {
    pub fn with_layout(layout: NotificationLayout) -> Self {
        Self {
            layout,
            ..Self::default()
        }
    }

    pub fn reset(&mut self) {
        self.pending = None;
        self.draining = false;
    }

    pub fn expire(&mut self, now_ms: u64) -> Option<FtmsError> {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| now_ms.saturating_sub(p.started_at_ms) >= RECORD_TIMEOUT_MS)
        {
            self.pending = None;
            self.draining = true;
            Some(FtmsError::RecordTimeout)
        } else {
            None
        }
    }

    pub fn push(&mut self, received_at_ms: u64, bytes: &[u8]) -> RecordOutcome {
        let decoded = decode_indoor_bike_with_layout(bytes, self.layout);
        let expired = self.expire(received_at_ms);
        if self.draining {
            if decoded.as_ref().is_ok_and(|value| !value.more_data) {
                self.draining = false;
            }
            return expired.map_or(RecordOutcome::Ignored, RecordOutcome::Rejected);
        }
        let value = match decoded {
            Ok(value) => value,
            Err(error) => {
                self.draining =
                    self.pending.is_some() || bytes.first().is_some_and(|flag| flag & 1 != 0);
                self.pending = None;
                return RecordOutcome::Rejected(error);
            }
        };
        // Speed appears when More Data is clear. Invert bit 0 for duplicate detection.
        let fields = (value.flags & !1) | u16::from(!value.more_data);
        let power = value.power_watts.map(|watts| PowerSample {
            watts,
            received_at_ms,
        });
        let record = IndoorBikeRecord {
            power,
            speed: value.speed_mps.map(|value| MetricSample {
                value,
                received_at_ms,
                quality: Quality::Estimated,
            }),
            cadence: value.cadence_rpm.map(|value| MetricSample {
                value,
                received_at_ms,
                quality: Quality::Measured,
            }),
            distance: value.distance_m.map(|value| MetricSample {
                value: f64::from(value),
                received_at_ms,
                quality: Quality::Estimated,
            }),
        };
        if let Some(pending) = &mut self.pending {
            let error = if received_at_ms < pending.last_received_at_ms {
                Some(FtmsError::ClockWentBackwards)
            } else if pending.count >= MAX_NOTIFICATIONS {
                Some(FtmsError::RecordLimit)
            } else if pending.fields & fields != 0 {
                Some(FtmsError::DuplicateFields(pending.fields & fields))
            } else {
                None
            };
            if let Some(error) = error {
                self.pending = None;
                self.draining = value.more_data;
                return RecordOutcome::Rejected(error);
            }
            pending.count += 1;
            pending.fields |= fields;
            pending.last_received_at_ms = received_at_ms;
            pending.record.power = record.power.or(pending.record.power);
            pending.record.speed = record.speed.or(pending.record.speed);
            pending.record.cadence = record.cadence.or(pending.record.cadence);
            pending.record.distance = record.distance.or(pending.record.distance);
            if !value.more_data {
                let record = pending.record;
                self.pending = None;
                return RecordOutcome::Complete(record);
            }
        } else if value.more_data {
            self.pending = Some(PendingRecord {
                started_at_ms: received_at_ms,
                count: 1,
                fields,
                record,
                last_received_at_ms: received_at_ms,
            });
        } else {
            return RecordOutcome::Complete(record);
        }
        RecordOutcome::Incomplete
    }
}

pub mod targets;
