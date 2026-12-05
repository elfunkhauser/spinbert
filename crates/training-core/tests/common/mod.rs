#![allow(dead_code)]

use training_core::{
    ftms::{
        control::{Features, PowerRange},
        procedure::{Capabilities, Command, ControlSession, Outcome, State, WriteResult},
    },
    workout::{Band, EndCondition, NodeDraft, PowerTarget, Prescription, Step, Target},
};

pub fn step(id: &str, prescription: Prescription) -> Step {
    Step {
        id: id.into(),
        prescription,
        label: String::new(),
        notes: String::new(),
        cadence_rpm: None,
        cues: vec![],
    }
}

pub fn constant(id: &str, end: EndCondition, target: Target) -> NodeDraft {
    NodeDraft::Step(step(id, Prescription::Constant { end, target }))
}

pub fn power(watts: u32) -> Target {
    Target::Power(PowerTarget::Watts(Band {
        lower: watts,
        upper: watts,
    }))
}

pub fn capabilities() -> Capabilities {
    Capabilities {
        resistance_limits: None,
        inclination_range: None,
        simulation_limits: None,
        features: Features::decode(&[0, 0x40, 0, 0, 8, 0, 0, 0]).unwrap(),
        power_range: Some(PowerRange::decode(&[50, 0, 0x58, 2, 1, 0]).unwrap()),
    }
}

pub fn owned(mut session: ControlSession, written_ms: u64, indicated_ms: u64) -> ControlSession {
    session.request(Command::Acquire, 0).unwrap();
    let effect = session.next_effect(0).unwrap().unwrap();
    assert_eq!(effect.command.bytes(), [0]);
    assert_eq!(
        session.write_result(effect, WriteResult::Written, written_ms),
        Outcome::Pending
    );
    assert_eq!(session.snapshot().state, State::Unowned);
    assert_eq!(
        session.receive_response(1, &[0x80, 0, 1], indicated_ms),
        Outcome::Acknowledged(Command::Acquire)
    );
    session
}
