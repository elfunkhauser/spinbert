use training_core::ftms::{
    FtmsError, IndoorBikeNotification, IndoorBikeRecord, MetricSample, NotificationLayout,
    PowerSample, RecordAssembler, RecordOutcome, decode_indoor_bike_with_layout,
};

fn decode_indoor_bike(bytes: &[u8]) -> Result<IndoorBikeNotification, FtmsError> {
    decode_indoor_bike_with_layout(bytes, NotificationLayout::Standard)
}

// Independently authored vectors from the pinned project fixture plan.
#[test]
fn opt_in_declared_prefix_keeps_strict_defaults_and_exact_layout_bounds() {
    // Synthetic watts/speed; tail shape comes from the documented physical layout.
    let bytes = hex("40 00 B8 0B B7 00 66 08 00 00 00 00 1C 00 E8 03");
    let layout = NotificationLayout::DeclaredPrefix {
        flags: 0x40,
        packet_length: 16,
    };
    let declared = decode_indoor_bike_with_layout(&bytes, layout).unwrap();
    assert_eq!(declared.speed_mps, Some(3000.0 / 360.0));
    assert_eq!(declared.cadence_rpm, None);
    assert_eq!(declared.distance_m, None);

    assert!(matches!(
        decode_indoor_bike(&bytes),
        Err(FtmsError::LayoutMismatch {
            expected: 6,
            actual: 16
        })
    ));
    assert_eq!(
        decode_indoor_bike_with_layout(&bytes, layout)
            .unwrap()
            .power_watts,
        Some(183)
    );
    assert_eq!(
        decode_indoor_bike_with_layout(&bytes[..6], layout)
            .unwrap()
            .power_watts,
        Some(183)
    );
    for length in 0..16 {
        if length != 6 {
            assert!(decode_indoor_bike_with_layout(&bytes[..length], layout).is_err());
        }
    }
    let mut wrong = bytes.clone();
    wrong.push(0);
    assert!(decode_indoor_bike_with_layout(&wrong, layout).is_err());
    wrong = bytes.clone();
    wrong[0] = 0x60;
    assert!(decode_indoor_bike_with_layout(&wrong, layout).is_err());
    wrong = bytes.clone();
    wrong[1] = 0xe0;
    assert!(matches!(
        decode_indoor_bike_with_layout(&wrong, layout),
        Err(FtmsError::ReservedFlags(_))
    ));
    for watts in [i16::MIN, -20, 0, 183, i16::MAX] {
        let mut frame = bytes.clone();
        frame[4..6].copy_from_slice(&watts.to_le_bytes());
        assert_eq!(
            decode_indoor_bike_with_layout(&frame, layout)
                .unwrap()
                .power_watts,
            Some(watts)
        );
    }
}

fn hex(value: &str) -> Vec<u8> {
    value
        .split_whitespace()
        .map(|byte| u8::from_str_radix(byte, 16).unwrap())
        .collect()
}

#[test]
fn reference_vectors_preserve_signed_zero_and_missing_power() {
    for (id, bytes, expected, more) in [
        ("P01", "40 00 B8 0B B7 00", Some(183), false),
        ("P02", "00 00 B8 0B", None, false),
        ("P03", "40 00 B8 0B 00 00", Some(0), false),
        ("P04", "40 00 B8 0B EC FF", Some(-20), false),
        ("P05", "40 00 B8 0B 00 80", Some(-32768), false),
        ("P06", "40 00 B8 0B FF 7F", Some(32767), false),
        ("P07", "80 00 B8 0B B7 00", None, false),
        ("P08", "54 00 B8 0B B1 00 56 34 12 B7 00", Some(183), false),
        ("P09", "60 00 B8 0B 07 B7 00", Some(183), false),
        (
            "P10",
            "40 1F B8 0B B7 00 FF FF FF FF FF 8E 23 12 00 3C 00",
            Some(183),
            false,
        ),
        ("P11", "41 00 B7 00", Some(183), true),
    ] {
        let value = decode_indoor_bike(&hex(bytes)).unwrap();
        assert_eq!(value.power_watts, expected, "{id}");
        assert_eq!(value.more_data, more, "{id}");
    }
    assert_eq!(
        decode_indoor_bike(&hex("40 00 B8 0B FF FF"))
            .unwrap()
            .power_watts,
        Some(-1)
    );
}

#[test]
fn malformed_reference_vectors_reject_the_entire_notification() {
    for bytes in [
        "",
        "40",
        "40 00 B8",
        "40 00 B8 0B B7",
        "50 00 B8 0B 56 34",
        "40 01 B8 0B B7 00 01 00",
    ] {
        assert!(matches!(
            decode_indoor_bike(&hex(bytes)),
            Err(FtmsError::Truncated { .. })
        ));
    }
    for bytes in ["40 00 B8 0B B7 00 00", "60 00 B8 0B 07 00 B7 00"] {
        assert!(matches!(
            decode_indoor_bike(&hex(bytes)),
            Err(FtmsError::LayoutMismatch { .. })
        ));
    }
    for flags in [0x2000u16, 0x4000, 0x8000] {
        assert!(matches!(
            decode_indoor_bike(&flags.to_le_bytes()),
            Err(FtmsError::ReservedFlags(_))
        ));
    }
}

#[test]
fn split_records_keep_the_original_power_timestamp() {
    let mut assembler = RecordAssembler::default();
    assert_eq!(
        assembler.push(100, &hex("45 00 B1 00 B7 00")),
        RecordOutcome::Incomplete
    );
    assert_eq!(
        assembler.push(200, &hex("10 08 B8 0B 56 34 12 12 00")),
        RecordOutcome::Complete(IndoorBikeRecord {
            power: Some(PowerSample {
                watts: 183,
                received_at_ms: 100
            }),
            speed: Some(MetricSample {
                value: 3000.0 / 360.0,
                received_at_ms: 200,
                quality: training_core::activity::Quality::Estimated
            }),
            cadence: Some(MetricSample {
                value: 88.5,
                received_at_ms: 100,
                quality: training_core::activity::Quality::Measured
            }),
            distance: Some(MetricSample {
                value: 1193046.0,
                received_at_ms: 200,
                quality: training_core::activity::Quality::Estimated
            }),
        })
    );
    assert_eq!(
        assembler.push(300, &hex("05 00 B1 00")),
        RecordOutcome::Incomplete
    );
    assert_eq!(
        assembler.push(400, &hex("40 00 B8 0B B7 00")),
        RecordOutcome::Complete(IndoorBikeRecord {
            power: Some(PowerSample {
                watts: 183,
                received_at_ms: 400
            }),
            speed: Some(MetricSample {
                value: 3000.0 / 360.0,
                received_at_ms: 400,
                quality: training_core::activity::Quality::Estimated
            }),
            cadence: Some(MetricSample {
                value: 88.5,
                received_at_ms: 300,
                quality: training_core::activity::Quality::Measured
            }),
            distance: None,
        })
    );
    assert_eq!(
        assembler.push(500, &hex("00 00 B8 0B")),
        RecordOutcome::Complete(IndoorBikeRecord {
            speed: Some(MetricSample {
                value: 3000.0 / 360.0,
                received_at_ms: 500,
                quality: training_core::activity::Quality::Estimated
            }),
            ..IndoorBikeRecord::default()
        })
    );
}

#[test]
fn invalid_records_are_drained_and_next_record_recovers() {
    for cause in ["duplicate", "malformed", "timeout", "clock"] {
        let mut assembler = RecordAssembler::default();
        assembler.push(100, &hex("41 00 B7 00"));
        let outcome = match cause {
            "duplicate" => assembler.push(200, &hex("41 00 B7 00")),
            "malformed" => assembler.push(200, &hex("41")),
            "timeout" => {
                assert_eq!(assembler.expire(3_100), Some(FtmsError::RecordTimeout));
                RecordOutcome::Rejected(FtmsError::RecordTimeout)
            }
            _ => assembler.push(99, &hex("01 00")),
        };
        assert!(matches!(outcome, RecordOutcome::Rejected(_)), "{cause}");
        assert_eq!(
            assembler.push(3_200, &hex("00 00 B8 0B")),
            RecordOutcome::Ignored,
            "{cause}"
        );
        assert!(matches!(
            assembler.push(3_300, &hex("40 00 B8 0B B7 00")),
            RecordOutcome::Complete(IndoorBikeRecord { power: Some(_), .. })
        ));
    }
}

#[test]
fn record_limit_and_reset_are_bounded() {
    let mut assembler = RecordAssembler::default();
    for time in 0..16 {
        assert_eq!(
            assembler.push(time, &hex("01 00")),
            RecordOutcome::Incomplete
        );
    }
    assert_eq!(
        assembler.push(16, &hex("01 00")),
        RecordOutcome::Rejected(FtmsError::RecordLimit)
    );
    assembler.reset();
    assert_eq!(
        assembler.push(20, &hex("00 00 B8 0B")),
        RecordOutcome::Complete(IndoorBikeRecord {
            speed: Some(MetricSample {
                value: 3000.0 / 360.0,
                received_at_ms: 20,
                quality: training_core::activity::Quality::Estimated
            }),
            ..IndoorBikeRecord::default()
        })
    );
}

#[test]
fn every_flag_combination_and_truncation_is_safe() {
    // Independent table from the reviewed wire matrix, not imported implementation constants.
    let widths = [2, 2, 2, 3, 1, 2, 2, 5, 1, 1, 2, 2];
    for flags in 0u16..0x2000 {
        let size = 2
            + if flags & 1 == 0 { 2 } else { 0 }
            + widths
                .iter()
                .enumerate()
                .filter(|(i, _)| flags & (1 << (i + 1)) != 0)
                .map(|(_, w)| w)
                .sum::<usize>();
        let mut bytes = vec![0; size];
        bytes[..2].copy_from_slice(&flags.to_le_bytes());
        let value = decode_indoor_bike(&bytes).unwrap();
        assert_eq!(value.speed_mps, (flags & 1 == 0).then_some(0.0));
        assert_eq!(value.cadence_rpm, (flags & 4 != 0).then_some(0.0));
        assert_eq!(value.distance_m, (flags & 16 != 0).then_some(0));

        for end in 0..bytes.len() {
            assert!(decode_indoor_bike(&bytes[..end]).is_err());
        }
        bytes.push(0);
        assert!(decode_indoor_bike(&bytes).is_err());
    }
}

#[test]
fn arbitrary_bytes_never_panic() {
    let mut seed = 0x12345678u32;
    for length in 0..96 {
        for _ in 0..128 {
            let bytes: Vec<_> = (0..length)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect();
            let _ = decode_indoor_bike(&bytes);
            let _ = RecordAssembler::default().push(0, &bytes);
        }
    }
}

#[test]
fn secondary_fields_preserve_scales_boundaries_and_missing_values() {
    // Every declared field present: average/resistance fields must not shift current metrics.
    let all = decode_indoor_bike(&hex(
        "FE 1F B8 0B 34 12 B1 00 78 56 56 34 12 07 B7 00 01 00 02 00 03 00 04 8E 23 12 00 3C 00",
    ))
    .unwrap();
    assert_eq!(all.speed_mps, Some(3000.0 / 360.0));
    assert_eq!(all.cadence_rpm, Some(88.5));
    assert_eq!(all.distance_m, Some(0x123456));
    assert_eq!(all.power_watts, Some(183));

    let v = decode_indoor_bike(&hex("54 00 B8 0B B1 00 56 34 12 B7 00")).unwrap();
    assert_eq!(v.speed_mps, Some(3000.0 / 360.0));
    assert_eq!(v.cadence_rpm, Some(88.5));
    assert_eq!(v.distance_m, Some(0x123456));
    assert_eq!(v.power_watts, Some(183));
    for (bytes, speed, cadence, distance) in [
        ("14 00 00 00 00 00 00 00 00", 0, 0, 0),
        ("14 00 FF FF FF FF FF FF FF", 65535, 65535, 0xffffff),
    ] {
        let v = decode_indoor_bike(&hex(bytes)).unwrap();
        assert_eq!(v.speed_mps, Some(f64::from(speed) / 360.0));
        assert_eq!(v.cadence_rpm, Some(f64::from(cadence) / 2.0));
        assert_eq!(v.distance_m, Some(distance));
        assert_eq!(v.power_watts, None);
    }
    // Average fields have different flags; never substitute them for instantaneous values.
    let v = decode_indoor_bike(&hex("0B 00 B8 0B B1 00")).unwrap();
    assert_eq!(v.speed_mps, None);
    assert_eq!(v.cadence_rpm, None);
    assert_eq!(v.distance_m, None);
    let v = decode_indoor_bike(&hex("00 00 00 00")).unwrap();
    assert_eq!(v.speed_mps, Some(0.0));
    assert_eq!(v.cadence_rpm, None);
    assert_eq!(v.distance_m, None);
}

#[test]
fn multipart_secondary_fields_keep_independent_freshness_and_never_carry_over() {
    use training_core::activity::Quality;
    let mut assembler = RecordAssembler::default();
    assert_eq!(
        assembler.push(100, &hex("05 00 B1 00")),
        RecordOutcome::Incomplete
    );
    assert_eq!(
        assembler.push(200, &hex("11 00 56 34 12")),
        RecordOutcome::Incomplete
    );
    let RecordOutcome::Complete(record) = assembler.push(300, &hex("00 00 B8 0B")) else {
        panic!("complete record expected");
    };
    assert_eq!(record.cadence.unwrap().received_at_ms, 100);
    assert_eq!(record.distance.unwrap().received_at_ms, 200);
    assert_eq!(record.speed.unwrap().received_at_ms, 300);
    assert_eq!(record.cadence.unwrap().quality, Quality::Measured);
    assert_eq!(record.distance.unwrap().quality, Quality::Estimated);
    assert_eq!(record.speed.unwrap().quality, Quality::Estimated);
    let RecordOutcome::Complete(next) = assembler.push(400, &hex("00 00 00 00")) else {
        panic!("complete record expected");
    };
    assert_eq!(next.cadence, None);
    assert_eq!(next.distance, None);
    assert_eq!(next.power, None);
    assert_eq!(next.speed.unwrap().value, 0.0);
}

#[test]
fn rejected_secondary_records_cannot_leak_or_refresh_fields() {
    for cause in ["duplicate", "malformed", "clock"] {
        let mut assembler = RecordAssembler::default();
        assembler.push(100, &hex("05 00 B1 00"));
        let outcome = match cause {
            "duplicate" => assembler.push(200, &hex("05 00 B1 00")),
            "malformed" => assembler.push(200, &hex("11 00 00")),
            _ => {
                assembler.push(200, &hex("11 00 56 34 12"));
                assembler.push(150, &hex("01 00"))
            }
        };
        assert!(matches!(outcome, RecordOutcome::Rejected(_)));
        assert_eq!(
            assembler.push(250, &hex("00 00 00 00")),
            RecordOutcome::Ignored
        );
        let RecordOutcome::Complete(record) = assembler.push(300, &hex("00 00 00 00")) else {
            panic!("recovery expected");
        };
        assert_eq!(record.cadence, None);
        assert_eq!(record.distance, None);
    }
}
