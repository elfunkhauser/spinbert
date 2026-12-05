use training_core::cycling_power::{CyclingPowerError, decode_measurement};

#[test]
fn signed_power_zero_and_indicator_do_not_fabricate_other_values() {
    for watts in [i16::MIN, -1, 0, 183, i16::MAX] {
        let [a, b] = watts.to_le_bytes();
        let sample = decode_measurement(&[0, 0, a, b]).unwrap();
        assert_eq!(sample.watts, watts);
        assert!(sample.wheel.is_none());
        assert!(sample.crank.is_none());
    }
    let d100_shaped = decode_measurement(&[1, 0, 183, 0, 100]).unwrap();
    assert_eq!(d100_shaped.pedal_balance.unwrap().half_percent, 100);
    let indicator = decode_measurement(&[0, 0x10, 183, 0]).unwrap();
    assert!(indicator.offset_compensation_required);
    assert_eq!(indicator.watts, 183);
    // Reference bits have no field to describe when their presence bits are clear.
    let references = decode_measurement(&[0x0a, 0, 183, 0]).unwrap();
    assert!(references.pedal_balance.is_none());
    assert!(references.accumulated_torque.is_none());
}

#[test]
fn counters_and_scaled_metadata_keep_their_wire_units_and_boundaries() {
    // 0x083f: pedal/ref + torque/source + wheel + crank + energy.
    let bytes = [
        0x3f, 0x08, 0xf6, 0xff, 100, 32, 0, 0xff, 0xff, 0xff, 0xff, 0, 8, 0xff, 0xff, 0, 4, 0xff,
        0xff,
    ];
    let m = decode_measurement(&bytes).unwrap();
    assert_eq!(m.watts, -10);
    assert_eq!(m.pedal_balance.unwrap().half_percent, 100);
    assert!(m.pedal_balance.unwrap().left_reference);
    assert_eq!(m.accumulated_torque.unwrap().raw_32nds_nm, 32);
    assert!(m.accumulated_torque.unwrap().crank_based);
    assert_eq!(m.wheel.unwrap().cumulative, u32::MAX);
    assert_eq!(m.wheel.unwrap().last_event_2048ths, 2048);
    assert_eq!(m.crank.unwrap().cumulative, u16::MAX);
    assert_eq!(m.crank.unwrap().last_event_1024ths, 1024);
    assert_eq!(m.accumulated_energy_kj, Some(u16::MAX));
    let next = decode_measurement(&[0, 0, 1, 0]).unwrap();
    assert!(next.wheel.is_none());
    assert!(next.accumulated_energy_kj.is_none());
}

#[test]
fn skipped_magnitudes_and_angles_still_validate_energy_offset() {
    for flag in [0x40_u16, 0x80] {
        // magnitudes + packed angles + both dead spots + energy.
        let flags = flag | 0x0f00;
        let [a, b] = flags.to_le_bytes();
        let bytes = [
            a, b, 200, 0, 1, 0, 2, 0, 0xbc, 0x3a, 0x12, 90, 0, 180, 0, 42, 0,
        ];
        let m = decode_measurement(&bytes).unwrap();
        assert_eq!(m.accumulated_energy_kj, Some(42));
        assert_eq!(m.watts, 200);
        for end in 0..bytes.len() {
            assert!(matches!(
                decode_measurement(&bytes[..end]),
                Err(CyclingPowerError::Truncated { .. })
            ));
        }
    }
    assert_eq!(
        decode_measurement(&[0xc0, 0, 0, 0]),
        Err(CyclingPowerError::ConflictingMeasurementContext)
    );
    assert!(matches!(
        decode_measurement(&[0, 0, 0, 0, 0]),
        Err(CyclingPowerError::UnexpectedLength { .. })
    ));
    for flag in [0x20, 0x40, 0x80] {
        assert!(matches!(
            decode_measurement(&[0, flag, 0, 0]),
            Err(CyclingPowerError::ReservedFlags(_))
        ));
    }
}

#[test]
fn every_flag_layout_and_truncation_is_bounded_and_safe() {
    // Independent fixture lengths, matching the pinned field definition; no decoder helpers.
    let fields = [
        (0, 1),
        (2, 2),
        (4, 6),
        (5, 4),
        (6, 4),
        (7, 4),
        (8, 3),
        (9, 2),
        (10, 2),
        (11, 2),
    ];
    for flags in 0_u16..0x2000 {
        let len = 4 + fields
            .iter()
            .filter(|(bit, _)| flags & (1 << bit) != 0)
            .map(|(_, size)| size)
            .sum::<usize>();
        let mut bytes = vec![0; len];
        bytes[..2].copy_from_slice(&flags.to_le_bytes());
        if flags & 0xc0 == 0xc0 {
            assert_eq!(
                decode_measurement(&bytes),
                Err(CyclingPowerError::ConflictingMeasurementContext)
            );
            continue;
        }
        assert_eq!(decode_measurement(&bytes).unwrap().watts, 0);
        for end in 0..len {
            assert!(matches!(
                decode_measurement(&bytes[..end]),
                Err(CyclingPowerError::Truncated { .. })
            ));
        }
    }
    let mut seed = 19_u32;
    for len in 0..=512 {
        let bytes: Vec<_> = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let _ = decode_measurement(&bytes);
    }
}
