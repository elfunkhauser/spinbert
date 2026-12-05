//! One power-nudge policy for on-screen and remote controls.
use crate::ftms::procedure::{Command, ControlError, Snapshot, State};
use crate::ftms::targets::Target;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerNudge {
    Down10,
    Down5,
    Up5,
    Up10,
}
impl TryFrom<i16> for PowerNudge {
    type Error = ControlError;
    fn try_from(value: i16) -> Result<Self, Self::Error> {
        match value {
            -10 => Ok(Self::Down10),
            -5 => Ok(Self::Down5),
            5 => Ok(Self::Up5),
            10 => Ok(Self::Up10),
            _ => Err(ControlError::InvalidTarget),
        }
    }
}
impl PowerNudge {
    /// Resolve inside the authoritative command owner, immediately before admission.
    /// Requested targets are deliberately excluded: a rejected request is not a base.
    pub fn base(snapshot: &Snapshot) -> Result<i16, ControlError> {
        if snapshot.state != State::Owned {
            return Err(ControlError::OwnershipRequired);
        }
        match snapshot
            .queued
            .or(snapshot.pending.map(|effect| effect.command))
        {
            Some(Command::Power(watts)) => Ok(watts),
            Some(_) => Err(ControlError::Busy),
            None => match snapshot.acknowledged_target {
                Some(Target::Power(watts)) => Ok(watts),
                _ => Err(ControlError::Unavailable),
            },
        }
    }

    pub fn target(
        self,
        snapshot: &Snapshot,
        seen_target: Option<i16>,
    ) -> Result<Command, ControlError> {
        let base = Self::base(snapshot)?;
        if seen_target.is_some_and(|seen| seen != base) {
            return Err(ControlError::StaleTarget);
        }
        let range = snapshot
            .capabilities
            .filter(|capabilities| capabilities.features.targets_power())
            .and_then(|capabilities| capabilities.power_range)
            .ok_or(ControlError::Unsupported)?;
        if !range.contains(base) {
            return Err(ControlError::InvalidTarget);
        }
        let delta = match self {
            Self::Down10 => -10,
            Self::Down5 => -5,
            Self::Up5 => 5,
            Self::Up10 => 10,
        };
        let next =
            i16::try_from(i32::from(base) + delta).map_err(|_| ControlError::InvalidTarget)?;
        if !range.contains(next) {
            return Err(ControlError::InvalidTarget);
        }
        Ok(Command::Power(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ftms::{
        control::{Features, PowerRange},
        procedure::{Capabilities, ControlSession, Effect},
    };
    fn snapshot() -> Snapshot {
        let mut snapshot = ControlSession::default().snapshot();
        snapshot.state = State::Owned;
        snapshot.capabilities = Some(Capabilities {
            features: Features::decode(&[0, 0x40, 0, 0, 8, 0, 0, 0]).unwrap(),
            power_range: Some(PowerRange {
                minimum_watts: 50,
                maximum_watts: 600,
                increment_watts: 1,
            }),
            resistance_limits: None,
            inclination_range: None,
            simulation_limits: None,
        });
        snapshot.acknowledged_target = Some(Target::Power(135));
        snapshot
    }
    #[test]
    fn nudges_use_queued_then_pending_then_confirmed_power_never_rejected_requested_power() {
        let mut snapshot = snapshot();
        snapshot.requested_target = Some(Target::Power(300));
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Ok(Command::Power(140))
        );
        snapshot.pending = Some(Effect {
            generation: 1,
            operation: 1,
            command: Command::Power(140),
        });
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Ok(Command::Power(145))
        );
        snapshot.queued = Some(Command::Power(145));
        assert_eq!(
            PowerNudge::Down5.target(&snapshot, None),
            Ok(Command::Power(140))
        );
        snapshot.queued = Some(Command::Resistance(20));
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Err(ControlError::Busy)
        );
    }
    #[test]
    fn phone_nudge_uses_the_override_and_rejects_the_old_prescription() {
        let mut snapshot = snapshot();
        snapshot.acknowledged_target = Some(Target::Power(150));
        snapshot.queued = Some(PowerNudge::Up5.target(&snapshot, Some(150)).unwrap());
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, Some(155)),
            Ok(Command::Power(160))
        );
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, Some(150)),
            Err(ControlError::StaleTarget)
        );
    }
    #[test]
    fn rejects_missing_targets_modes_bounds_and_off_grid_values_without_rounding_or_clamping() {
        let mut snapshot = snapshot();
        snapshot.acknowledged_target = None;
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Err(ControlError::Unavailable)
        );
        snapshot.acknowledged_target = Some(Target::Resistance(10));
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Err(ControlError::Unavailable)
        );
        snapshot.acknowledged_target = Some(Target::Power(600));
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Err(ControlError::InvalidTarget)
        );
        snapshot.acknowledged_target = Some(Target::Power(50));
        assert_eq!(
            PowerNudge::Down5.target(&snapshot, None),
            Err(ControlError::InvalidTarget)
        );
        snapshot
            .capabilities
            .as_mut()
            .unwrap()
            .power_range
            .as_mut()
            .unwrap()
            .increment_watts = 10;
        assert_eq!(
            PowerNudge::Up5.target(&snapshot, None),
            Err(ControlError::InvalidTarget)
        );
        assert_eq!(
            PowerNudge::Up10.target(&snapshot, None),
            Ok(Command::Power(60))
        );
        snapshot.state = State::Unowned;
        assert_eq!(
            PowerNudge::Up10.target(&snapshot, None),
            Err(ControlError::OwnershipRequired)
        );
        assert_eq!(PowerNudge::try_from(6), Err(ControlError::InvalidTarget));
    }
}
