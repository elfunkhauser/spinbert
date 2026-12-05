use training_core::heart_rate::{HeartRateError, SensorContact, decode_measurement};

#[test]
fn eight_and_sixteen_bit_values_and_contact_are_preserved() {
    assert_eq!(decode_measurement(&[0, 123]).unwrap().beats_per_minute, 123);
    assert_eq!(
        decode_measurement(&[1, 0x2c, 1]).unwrap().beats_per_minute,
        300
    );
    assert_eq!(
        decode_measurement(&[1, 0xff, 0xff])
            .unwrap()
            .beats_per_minute,
        65535
    );
    for (flags, contact) in [
        (0, SensorContact::Unsupported),
        (2, SensorContact::Unsupported),
        (4, SensorContact::NotDetected),
        (6, SensorContact::Detected),
    ] {
        let value = decode_measurement(&[flags, 140]).unwrap();
        assert_eq!(value.sensor_contact, contact);
        assert_eq!(value.beats_per_minute, 140); // Poor contact never rewrites raw HR to zero.
    }
    assert_eq!(decode_measurement(&[0, 0]).unwrap().beats_per_minute, 0);
}

#[test]
fn optional_energy_rr_units_and_notification_changes_do_not_leak_state() {
    let full = decode_measurement(&[0x1f, 0x2c, 1, 0xff, 0xff, 0, 4, 0, 2]).unwrap();
    assert_eq!(full.energy_expended_kj, Some(65535));
    assert_eq!(full.rr_intervals_1024ths, vec![1024, 512]);
    let plain = decode_measurement(&[0, 123]).unwrap();
    assert!(plain.energy_expended_kj.is_none());
    assert!(plain.rr_intervals_1024ths.is_empty());
    assert_eq!(
        decode_measurement(&[8, 80, 42, 0])
            .unwrap()
            .energy_expended_kj,
        Some(42)
    );
    assert_eq!(
        decode_measurement(&[16, 80, 0, 4])
            .unwrap()
            .rr_intervals_1024ths,
        vec![1024]
    );
}

#[test]
fn malformed_optional_fields_reserved_bits_and_limits_are_rejected() {
    for bytes in [
        &[][..],
        &[0][..],
        &[1, 70][..],
        &[8, 70, 0][..],
        &[16, 70][..],
        &[16, 70, 0][..],
    ] {
        assert!(matches!(
            decode_measurement(bytes),
            Err(HeartRateError::Truncated { .. })
        ));
    }
    assert!(matches!(
        decode_measurement(&[0, 70, 0]),
        Err(HeartRateError::UnexpectedLength { .. })
    ));
    assert_eq!(
        decode_measurement(&[16, 70, 0, 4, 0]),
        Err(HeartRateError::IncompleteRrInterval)
    );
    for flag in [0x20, 0x40, 0x80] {
        assert_eq!(
            decode_measurement(&[flag, 70]),
            Err(HeartRateError::ReservedFlags(flag))
        );
    }
    assert_eq!(
        decode_measurement(&vec![0; 513]),
        Err(HeartRateError::PayloadLimit)
    );
    let mut max = vec![0; 512];
    max[0] = 0x10;
    assert_eq!(
        decode_measurement(&max).unwrap().rr_intervals_1024ths.len(),
        255
    );
}

#[test]
fn every_supported_layout_truncation_and_arbitrary_payload_is_safe() {
    for flags in 0_u8..32 {
        let mut bytes = vec![flags, 80];
        if flags & 1 != 0 {
            bytes.push(0);
        }
        if flags & 8 != 0 {
            bytes.extend([42, 0]);
        }
        if flags & 16 != 0 {
            bytes.extend([0, 4, 0, 2]);
        }
        let decoded = decode_measurement(&bytes).unwrap();
        assert_eq!(decoded.beats_per_minute, 80);
        // A complete earlier RR prefix is itself a valid notification, unlike fixed-field truncation.
        for end in 0..bytes.len() {
            let _ = decode_measurement(&bytes[..end]);
        }
    }
    let mut seed = 17_u32;
    for len in 0..=513 {
        let bytes: Vec<_> = (0..len)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let _ = decode_measurement(&bytes);
    }
}
