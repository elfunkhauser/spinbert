//! Pure CSC 1.0 measurement decoder (0x2A5B).
use crate::revolutions::CounterReading;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CscMeasurement {
    pub wheel: Option<CounterReading>,
    pub crank: Option<CounterReading>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CscError {
    Truncated { expected: usize, actual: usize },
    UnexpectedLength { expected: usize, actual: usize },
    ReservedFlags(u8),
}
pub fn decode_measurement(bytes: &[u8]) -> Result<CscMeasurement, CscError> {
    let flags = *bytes.first().ok_or(CscError::Truncated {
        expected: 1,
        actual: 0,
    })?;
    if flags & 0xfc != 0 {
        return Err(CscError::ReservedFlags(flags));
    }
    let wheel_present = flags & 1 != 0;
    let crank_present = flags & 2 != 0;
    let expected = 1 + if wheel_present { 6 } else { 0 } + if crank_present { 4 } else { 0 };
    if bytes.len() < expected {
        return Err(CscError::Truncated {
            expected,
            actual: bytes.len(),
        });
    }
    if bytes.len() != expected {
        return Err(CscError::UnexpectedLength {
            expected,
            actual: bytes.len(),
        });
    }
    let wheel = wheel_present.then(|| CounterReading {
        revolutions: u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]),
        event_time: u16::from_le_bytes([bytes[5], bytes[6]]),
    });
    let offset = if wheel_present { 7 } else { 1 };
    let crank = crank_present.then(|| CounterReading {
        revolutions: u32::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]])),
        event_time: u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]),
    });
    Ok(CscMeasurement { wheel, crank })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layouts_lengths_and_reserved_flags() {
        for flags in 0..=3 {
            let mut bytes = vec![flags];
            if flags & 1 != 0 {
                bytes.extend([0xff; 6]);
            }
            if flags & 2 != 0 {
                bytes.extend([0xff; 4]);
            }
            let value = decode_measurement(&bytes).unwrap();
            assert_eq!(
                value.wheel.map(|r| r.revolutions),
                (flags & 1 != 0).then_some(u32::MAX)
            );
            assert_eq!(
                value.crank.map(|r| r.revolutions),
                (flags & 2 != 0).then_some(65535)
            );
            for length in 0..bytes.len() {
                assert!(decode_measurement(&bytes[..length]).is_err());
            }
            bytes.push(0);
            assert!(matches!(
                decode_measurement(&bytes),
                Err(CscError::UnexpectedLength { .. })
            ));
        }
        for flags in 4..=255 {
            assert!(matches!(
                decode_measurement(&[flags]),
                Err(CscError::ReservedFlags(_))
            ));
        }
    }
    #[test]
    fn little_endian_wheel_and_crank_offsets() {
        let value = decode_measurement(&[3, 4, 3, 2, 1, 6, 5, 8, 7, 10, 9]).unwrap();
        assert_eq!(
            value.wheel,
            Some(CounterReading {
                revolutions: 0x01020304,
                event_time: 0x0506
            })
        );
        assert_eq!(
            value.crank,
            Some(CounterReading {
                revolutions: 0x0708,
                event_time: 0x090a
            })
        );
    }
}
