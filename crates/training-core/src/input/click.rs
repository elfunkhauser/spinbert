//! Click keypad wire adapter. Provenance and observed firmware: docs/protocols/click-v2.md.
//! No transport, activation, trainer targets or button-to-action policy lives here.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Unsupported,
    Malformed,
}

/// Decode the active-low uint32 keypad field, retaining its physical button bits.
pub fn decode(bytes: &[u8]) -> Result<u16, DecodeError> {
    if bytes.first() != Some(&0x23) {
        return Err(DecodeError::Unsupported);
    }
    if bytes.len() > 64 {
        return Err(DecodeError::Malformed);
    }
    let mut remaining = &bytes[1..];
    let mut state = None;
    while !remaining.is_empty() {
        let key = varint(&mut remaining)?;
        let field = key >> 3;
        let wire = key & 7;
        if field == 0 || field > 0x1fff_ffff {
            return Err(DecodeError::Malformed);
        }
        if field == 1 {
            if wire != 0 || state.is_some() {
                return Err(DecodeError::Malformed);
            }
            let raw = u32::try_from(varint(&mut remaining)?).map_err(|_| DecodeError::Malformed)?;
            let pressed = !raw;
            if pressed & !0x11ff != 0 {
                return Err(DecodeError::Unsupported);
            }
            state = Some(pressed as u16);
        } else {
            let length = match wire {
                0 => {
                    varint(&mut remaining)?;
                    0
                }
                1 => 8,
                2 => {
                    usize::try_from(varint(&mut remaining)?).map_err(|_| DecodeError::Malformed)?
                }
                5 => 4,
                _ => return Err(DecodeError::Malformed),
            };
            remaining = remaining.get(length..).ok_or(DecodeError::Malformed)?;
        }
    }
    state.ok_or(DecodeError::Malformed)
}

fn varint(bytes: &mut &[u8]) -> Result<u64, DecodeError> {
    let mut result = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, rest) = bytes.split_first().ok_or(DecodeError::Malformed)?;
        *bytes = rest;
        if shift == 63 && byte > 1 {
            return Err(DecodeError::Malformed);
        }
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
    }
    Err(DecodeError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ButtonEdges;

    #[test]
    fn captured_firmware_1_1_states_decode_and_repeat_once_per_press() {
        // Identifier-free keypad frames from both physical pods, 2026-10-26.
        let released = [35, 8, 255, 255, 255, 255, 15];
        let plus = [35, 8, 255, 223, 255, 255, 15];
        let minus = [35, 8, 255, 253, 255, 255, 15];
        assert_eq!(decode(&released), Ok(0));
        assert_eq!(decode(&plus), Ok(0x1000));
        assert_eq!(decode(&minus), Ok(0x100));
        let mut edges = ButtonEdges::default();
        let inputs: Vec<_> = [&plus, &released, &plus, &plus, &released, &minus]
            .into_iter()
            .filter_map(|frame| edges.receive(decode(frame).ok()))
            .collect();
        assert_eq!(inputs, [0x1000, 0x100]);
    }

    #[test]
    fn validates_unknown_fields_and_the_entire_frame() {
        let mut frame = vec![35, 8, 255, 255, 255, 255, 15];
        frame.extend([18, 2, 0, 0]); // Synthetic bounded unknown field.
        assert_eq!(decode(&frame), Ok(0));
        frame.push(128); // Truncated trailing field must not validate a prior bitmap.
        assert_eq!(decode(&frame), Err(DecodeError::Malformed));
        assert_eq!(
            decode(&[35, 8, 255, 255, 255, 255, 31]),
            Err(DecodeError::Malformed)
        );
        assert_eq!(decode(&[35, 8, 0, 8, 0]), Err(DecodeError::Unsupported));
        assert_eq!(
            decode(&[35, 8, 255, 255, 255, 255, 15, 8, 0]),
            Err(DecodeError::Malformed)
        );
        assert_eq!(decode(&[35, 18, 127]), Err(DecodeError::Malformed));
        assert_eq!(decode(&[255, 4, 0]), Err(DecodeError::Unsupported));
    }

    #[test]
    fn malformed_prefixes_and_oversized_packets_never_produce_a_press() {
        let valid = [35, 8, 255, 223, 255, 255, 15];
        for end in 0..valid.len() {
            assert!(decode(&valid[..end]).is_err());
        }
        assert_eq!(decode(&[35; 65]), Err(DecodeError::Malformed));
        for payload in [[35, 0, 0], [35, 15, 0], [35, 10, 0]] {
            assert_eq!(decode(&payload), Err(DecodeError::Malformed));
        }
        let mut overflow = vec![35, 8];
        overflow.extend([255; 10]);
        assert_eq!(decode(&overflow), Err(DecodeError::Malformed));
    }
}
