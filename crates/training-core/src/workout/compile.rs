//! Bounded occurrence expansion of an already validated authoring tree.
use super::*;

pub(super) fn expand(nodes: &[Node]) -> Vec<StepIndex> {
    let mut result = Vec::new();
    for node in nodes {
        match node {
            Node::Step(step) => result.push(*step),
            Node::Repeat {
                count, children, ..
            } => {
                let body = expand(children);
                for _ in 0..*count {
                    result.extend_from_slice(&body);
                }
            }
        }
    }
    result
}

impl ResolvedPrescription {
    /// Returns the current unquantized power demand, never an expired ramp endpoint.
    /// Open and heart-rate guidance have no power demand. Zero watts remains Some(0).
    pub fn power_milliwatts_at(self, elapsed_ms: u64) -> Option<u32> {
        match self {
            Self::Constant { end, target } => {
                if matches!(end, EndCondition::TimeMs(duration) if elapsed_ms >= duration) {
                    return None;
                }
                match target {
                    ResolvedTarget::Power {
                        setpoint_milliwatts,
                        ..
                    } => Some(setpoint_milliwatts),
                    ResolvedTarget::Open | ResolvedTarget::HeartRate { .. } => None,
                }
            }
            Self::TimedPowerRamp {
                duration_ms,
                from_milliwatts,
                to_milliwatts,
            } => {
                if elapsed_ms >= duration_ms {
                    return None;
                }
                // A weighted sum retains direction and rounds exact halves upward in both directions.
                let duration = u128::from(duration_ms);
                let numerator = u128::from(from_milliwatts) * u128::from(duration_ms - elapsed_ms)
                    + u128::from(to_milliwatts) * u128::from(elapsed_ms);
                u32::try_from((numerator + duration / 2) / duration).ok()
            }
        }
    }
}
