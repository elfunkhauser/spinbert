mod common;

use training_core::ftms::{
    control::{Features, InclinationRange},
    procedure::{Capabilities, Command, ControlError, ControlSession, Outcome, WriteResult},
    targets::{SimulationLimits, SimulationParameters, Target},
};

fn simulation(grade: i16) -> SimulationParameters {
    SimulationParameters {
        wind_millimeters_per_second: 0,
        grade_hundredths_percent: grade,
        rolling_coefficient_ten_thousandths: 40,
        wind_coefficient_hundredths: 51,
    }
}
fn capabilities() -> Capabilities {
    Capabilities {
        features: Features {
            measurement_bits: 1 << 14,
            target_bits: (1 << 1) | (1 << 3) | (1 << 13),
        },
        inclination_range: Some(InclinationRange {
            minimum_tenths_percent: -50,
            maximum_tenths_percent: 150,
            increment_tenths_percent: 5,
        }),
        simulation_limits: Some(SimulationLimits {
            minimum_grade_hundredths_percent: -500,
            maximum_grade_hundredths_percent: 1500,
        }),
        ..common::capabilities()
    }
}
fn owned(capabilities: Capabilities) -> ControlSession {
    let mut session = ControlSession::default();
    session.connected(1, capabilities, 0).unwrap();
    common::owned(session, 0, 0)
}
fn complete(session: &mut ControlSession, now: u64, result: u8) -> Outcome {
    let effect = session.next_effect(now).unwrap().unwrap();
    assert_eq!(
        session.write_result(effect, WriteResult::Written, now),
        Outcome::Pending
    );
    session.receive_response(1, &[0x80, effect.command.bytes()[0], result], now)
}

#[test]
fn target_wire_bytes_preserve_signed_units_and_explicit_simulation_parameters() {
    assert_eq!(Command::Inclination(-15).bytes(), [3, 0xf1, 0xff]);
    assert_eq!(Command::Inclination(150).bytes(), [3, 150, 0]);
    assert_eq!(
        Command::Simulation(simulation(-250)).bytes(),
        [0x11, 0, 0, 6, 0xff, 40, 51]
    );
    assert_eq!(
        Command::Simulation(simulation(1500)).bytes(),
        [0x11, 0, 0, 0xdc, 5, 40, 51]
    );
}

#[test]
fn mode_switch_acknowledgement_is_atomic_and_rejection_preserves_the_previous_target() {
    let mut session = owned(capabilities());
    session.request(Command::Power(183), 1).unwrap();
    complete(&mut session, 1, 1);
    session.request(Command::Inclination(-15), 2).unwrap();
    assert_eq!(
        session.snapshot().requested_target,
        Some(Target::Inclination(-15))
    );
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    complete(&mut session, 2, 4);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    session.request(Command::Inclination(15), 3).unwrap();
    complete(&mut session, 3, 1);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Inclination(15))
    );
    session
        .request(Command::Simulation(simulation(250)), 4)
        .unwrap();
    complete(&mut session, 4, 1);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Simulation(simulation(250)))
    );
    session.request(Command::Stop, 5).unwrap();
    complete(&mut session, 5, 1);
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert!(!session.snapshot().stop_required);
}

#[test]
fn features_ranges_and_simulation_operating_limits_are_separate_required_gates() {
    let mut session = owned(capabilities());
    assert_eq!(
        session.request(
            Command::Simulation(SimulationParameters {
                wind_millimeters_per_second: i16::MAX,
                ..simulation(0)
            }),
            1
        ),
        Err(ControlError::InvalidTarget)
    );
    for tenths in [-51, 151, 1] {
        assert_eq!(
            session.request(Command::Inclination(tenths), 1),
            Err(ControlError::InvalidTarget)
        );
    }
    for grade in [-501, 1501] {
        assert_eq!(
            session.request(Command::Simulation(simulation(grade)), 1),
            Err(ControlError::InvalidTarget)
        );
    }
    assert_eq!(session.snapshot().requested_target, None);
    assert_eq!(session.snapshot().queued, None);
    let mut caps = capabilities();
    caps.features.target_bits &= !(1 << 1);
    let mut session = owned(caps);
    assert_eq!(
        session.request(Command::Inclination(0), 1),
        Err(ControlError::Unsupported)
    );
    caps = capabilities();
    caps.simulation_limits = None;
    let mut session = owned(caps);
    // A readable inclination range must not authorize simulation on the D100.
    assert_eq!(
        session.request(Command::Simulation(simulation(0)), 1),
        Err(ControlError::Unsupported)
    );
    caps = capabilities();
    caps.inclination_range = None;
    let mut session = owned(caps);
    assert_eq!(
        session.request(Command::Inclination(0), 1),
        Err(ControlError::Unsupported)
    );
}

#[test]
fn only_the_latest_target_mode_is_queued_and_stop_supersedes_all_modes() {
    let mut session = owned(capabilities());
    session.request(Command::Power(100), 1).unwrap();
    let power = session.next_effect(1).unwrap().unwrap();
    session.request(Command::Power(200), 2).unwrap();
    session.request(Command::Inclination(15), 3).unwrap();
    session
        .request(Command::Simulation(simulation(500)), 4)
        .unwrap();
    assert_eq!(
        session.snapshot().queued,
        Some(Command::Simulation(simulation(500)))
    );
    session.write_result(power, WriteResult::Written, 5);
    session.receive_response(1, &[0x80, 5, 1], 5);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Power(100))
    );
    session.request(Command::Stop, 6).unwrap();
    assert_eq!(session.snapshot().queued, Some(Command::Stop));
    assert_eq!(
        session.request(Command::Inclination(0), 7),
        Err(ControlError::Busy)
    );
    complete(&mut session, 8, 1);
    assert_eq!(session.next_effect(9).unwrap(), None);
    assert_eq!(session.snapshot().requested_target, None);
    assert_eq!(session.snapshot().acknowledged_target, None);
}

#[test]
fn resistance_requires_proven_units_limits_and_its_own_feature() {
    use training_core::ftms::targets::ResistanceLimits;
    assert_eq!(Command::Resistance(125).bytes(), [4, 125]);
    assert_eq!(Command::Resistance(255).bytes(), [4, 255]);
    let limits = ResistanceLimits {
        minimum_tenths: 10,
        maximum_tenths: 200,
        increment_tenths: 5,
    };
    let mut caps = capabilities();
    caps.features.target_bits |= 1 << 2;
    let mut session = owned(caps);
    assert_eq!(
        session.request(Command::Resistance(125), 1),
        Err(ControlError::Unsupported)
    );
    caps.resistance_limits = Some(limits);
    caps.features.target_bits &= !(1 << 2);
    assert_eq!(
        owned(caps).request(Command::Resistance(125), 1),
        Err(ControlError::Unsupported)
    );
    caps.features.target_bits |= 1 << 2;
    let mut session = owned(caps);
    for value in [0, 9, 11, 199, 201, 255] {
        assert_eq!(
            session.request(Command::Resistance(value), 1),
            Err(ControlError::InvalidTarget)
        );
        assert_eq!(session.snapshot().queued, None);
    }
    for value in [10, 125, 200] {
        session.request(Command::Resistance(value), 1).unwrap();
        assert_eq!(
            complete(&mut session, 1, 1),
            Outcome::Acknowledged(Command::Resistance(value))
        );
    }
    for invalid in [
        ResistanceLimits {
            increment_tenths: 0,
            ..limits
        },
        ResistanceLimits {
            minimum_tenths: 200,
            maximum_tenths: 10,
            ..limits
        },
    ] {
        caps.resistance_limits = Some(invalid);
        assert_eq!(
            owned(caps).request(Command::Resistance(125), 1),
            Err(ControlError::InvalidTarget)
        );
    }
}

#[test]
fn resistance_mode_uses_the_shared_acknowledgement_queue_and_stop_policy() {
    use training_core::ftms::targets::ResistanceLimits;
    let mut caps = capabilities();
    caps.features.target_bits |= 1 << 2;
    caps.resistance_limits = Some(ResistanceLimits {
        minimum_tenths: 10,
        maximum_tenths: 200,
        increment_tenths: 5,
    });
    let mut session = owned(caps);
    session.request(Command::Power(183), 1).unwrap();
    complete(&mut session, 1, 1);
    session.request(Command::Resistance(125), 2).unwrap();
    assert_eq!(
        session.snapshot().requested_target,
        Some(Target::Resistance(125))
    );
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    complete(&mut session, 2, 4);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Power(183))
    );
    session.request(Command::Resistance(125), 3).unwrap();
    complete(&mut session, 3, 1);
    assert_eq!(
        session.snapshot().acknowledged_target,
        Some(Target::Resistance(125))
    );
    session.request(Command::Resistance(150), 4).unwrap();
    let effect = session.next_effect(4).unwrap().unwrap();
    session.request(Command::Power(200), 5).unwrap();
    session.request(Command::Resistance(200), 6).unwrap();
    assert_eq!(session.snapshot().queued, Some(Command::Resistance(200)));
    session.request(Command::Stop, 7).unwrap();
    session.write_result(effect, WriteResult::Written, 7);
    session.receive_response(1, &[0x80, 4, 1], 7);
    assert_eq!(session.snapshot().queued, Some(Command::Stop));
    complete(&mut session, 8, 1);
    assert_eq!(session.snapshot().acknowledged_target, None);
    assert_eq!(session.next_effect(9).unwrap(), None);
    assert!(!session.snapshot().stop_required);
}
