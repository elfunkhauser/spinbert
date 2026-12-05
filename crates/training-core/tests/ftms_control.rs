use training_core::ftms::{
    FtmsError,
    control::{
        ControlResponse, Features, InclinationRange, MachineStatus, PowerRange, ProcedureResult,
    },
};

#[test]
fn measurement_and_control_capabilities_are_independent() {
    let measurement = Features::decode(&[0, 0x40, 0, 0, 0, 0, 0, 0]).unwrap();
    assert!(measurement.measures_power());
    assert!(!measurement.targets_power());
    let control = Features::decode(&[0, 0, 0, 0, 0x0e, 0x20, 0, 0]).unwrap();
    assert!(!control.measures_power());
    assert!(control.targets_power());
    assert!(control.targets_resistance());
    assert!(control.targets_inclination());
    assert!(control.simulates_indoor_bike());
    for bit in 0..32 {
        let mut bytes = [0; 8];
        bytes[4..].copy_from_slice(&(1_u32 << bit).to_le_bytes());
        let value = Features::decode(&bytes).unwrap();
        assert_eq!(value.targets_power(), bit == 3);
        assert_eq!(value.targets_resistance(), bit == 2);
        assert_eq!(value.targets_inclination(), bit == 1);
        assert_eq!(value.simulates_indoor_bike(), bit == 13);
    }
    for len in 0..=10 {
        assert_eq!(Features::decode(&vec![0; len]).is_ok(), len == 8);
    }
}

#[test]
fn ranges_preserve_units_signedness_and_unsigned_increments() {
    // Independently authored vectors, not physical D100 evidence.
    let power = PowerRange::decode(&[50, 0, 0x58, 2, 5, 0]).unwrap();
    assert_eq!(
        power,
        PowerRange {
            minimum_watts: 50,
            maximum_watts: 600,
            increment_watts: 5
        }
    );
    assert!(power.contains(50));
    assert!(power.contains(600));
    assert!(!power.contains(49));
    assert!(!power.contains(601));
    assert!(!power.contains(183));
    let incline = InclinationRange::decode(&[0x9c, 0xff, 0xc8, 0, 5, 0]).unwrap();
    assert_eq!(incline.minimum_tenths_percent, -100);
    assert_eq!(incline.maximum_tenths_percent, 200);
    assert_eq!(incline.increment_tenths_percent, 5);
    assert!(incline.contains(-95));
    assert!(!incline.contains(-94));
    let full = PowerRange::decode(&[0, 0x80, 0xff, 0x7f, 0xff, 0xff]).unwrap();
    assert_eq!(full.increment_watts, 65535);
    assert!(full.contains(i16::MIN));
    assert!(full.contains(i16::MAX));
    assert!(!full.contains(0));
}

#[test]
fn malformed_ranges_never_become_control_limits() {
    for bytes in [[10, 0, 5, 0, 1, 0], [0, 0, 100, 0, 0, 0]] {
        assert_eq!(PowerRange::decode(&bytes), Err(FtmsError::InvalidRange));
        assert_eq!(
            InclinationRange::decode(&bytes),
            Err(FtmsError::InvalidRange)
        );
    }
    for len in 0..=8 {
        if len != 6 {
            assert!(PowerRange::decode(&vec![1; len]).is_err());
            assert!(InclinationRange::decode(&vec![1; len]).is_err());
        }
    }
}

#[test]
fn status_distinguishes_loss_pause_stop_and_reported_target() {
    for (bytes, expected) in [
        (&[1][..], MachineStatus::Reset),
        (&[2, 1], MachineStatus::Stopped),
        (&[2, 2], MachineStatus::Paused),
        (&[3], MachineStatus::SafetyStop),
        (&[4], MachineStatus::Started),
        (&[0xff], MachineStatus::ControlLost),
        (
            &[6, 0xce, 0xff],
            MachineStatus::InclinationChanged {
                tenths_percent: -50,
            },
        ),
        (
            &[7, 0x7b, 0],
            MachineStatus::ResistanceChanged { tenths_level: 123 },
        ),
        (&[8, 0xb7, 0], MachineStatus::PowerChanged { watts: 183 }),
    ] {
        assert_eq!(MachineStatus::decode(bytes), Ok(expected));
        for len in 0..bytes.len() {
            assert!(MachineStatus::decode(&bytes[..len]).is_err());
        }
        let mut extra = bytes.to_vec();
        extra.push(0);
        assert!(MachineStatus::decode(&extra).is_err());
    }
    assert_eq!(
        MachineStatus::decode(&[2, 0]),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        MachineStatus::decode(&[2, 3]),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        MachineStatus::decode(&[0x16]),
        Err(FtmsError::UnsupportedStatus(0x16))
    );
    assert_eq!(
        MachineStatus::decode(&[5, 0, 0]),
        Err(FtmsError::UnsupportedStatus(5))
    );
}

#[test]
fn control_responses_preserve_rejection_reasons_and_request_opcode() {
    for (code, expected) in [
        (1, ProcedureResult::Success),
        (2, ProcedureResult::UnsupportedOpcode),
        (3, ProcedureResult::InvalidParameter),
        (4, ProcedureResult::Failed),
        (5, ProcedureResult::ControlNotPermitted),
    ] {
        let response = ControlResponse::decode(&[0x80, 5, code]).unwrap();
        assert_eq!(response.request_opcode, 5);
        assert_eq!(response.result, expected);
    }
    for code in [0, 6, 255] {
        assert_eq!(
            ControlResponse::decode(&[0x80, 5, code]),
            Err(FtmsError::InvalidControlValue)
        );
    }
    assert_eq!(
        ControlResponse::decode(&[0x81, 5, 1]),
        Err(FtmsError::InvalidControlValue)
    );
    for bytes in [&[][..], &[0x80], &[0x80, 5], &[0x80, 5, 1, 0]] {
        assert!(ControlResponse::decode(bytes).is_err());
    }
}
