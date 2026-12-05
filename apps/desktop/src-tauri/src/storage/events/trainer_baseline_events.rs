//! Observation at recording activation, never a request, measurement or control permission.
use super::parse_counter;
use crate::{storage::control_history::FaultDocument, trainer_command::TrainerCommand};
use serde::{Deserialize, Serialize};
use training_core::ftms::procedure::{Command, Fault, Snapshot, State};
use training_core::workout::check_id;

#[derive(Serialize, Deserialize)]
#[serde(remote = "State", rename_all = "snake_case")]
enum StateDocument {
    Disconnected,
    Unowned,
    Owned,
    Uncertain(#[serde(with = "FaultDocument")] Fault),
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Pending {
    pub(crate) operation: String,
    pub(crate) command: TrainerCommand,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Document {
    pub(crate) version: u8,
    pub(crate) kind: String,
    pub(crate) device_id: String,
    pub(crate) generation: String,
    #[serde(with = "StateDocument")]
    pub(crate) state: State,
    pub(crate) ready: bool,
    pub(crate) requested: Option<TrainerCommand>,
    pub(crate) acknowledged: Option<TrainerCommand>,
    pub(crate) pending: Option<Pending>,
    pub(crate) queued: Option<TrainerCommand>,
    pub(crate) stop_required: bool,
}
pub(crate) fn payload(device_id: &str, snapshot: Snapshot, ready: bool) -> serde_json::Value {
    serde_json::to_value(Document {
        version: 1,
        kind: "trainer_baseline".into(),
        device_id: device_id.into(),
        generation: snapshot.generation.to_string(),
        state: snapshot.state,
        ready,
        requested: snapshot.requested_target.map(Into::into),
        acknowledged: snapshot.acknowledged_target.map(Into::into),
        pending: snapshot.pending.map(|effect| Pending {
            operation: effect.operation.to_string(),
            command: effect.command.into(),
        }),
        queued: snapshot.queued.map(Into::into),
        stop_required: snapshot.stop_required,
    })
    .expect("bounded observed identity and integer protocol values")
}
pub(crate) fn decode(value: &serde_json::Value) -> Option<Document> {
    let document = Document::deserialize(value).ok()?;
    let valid = document.version == 1
        && document.kind == "trainer_baseline"
        && check_id(&document.device_id).is_ok()
        && parse_counter(&document.generation).is_some()
        && (!document.ready || matches!(document.state, State::Owned | State::Unowned))
        && [document.requested, document.acknowledged]
            .into_iter()
            .flatten()
            .all(|target| Command::from(target).target().is_some())
        && document
            .pending
            .as_ref()
            .is_none_or(|pending| parse_counter(&pending.operation).is_some())
        && serde_json::to_value(&document).is_ok_and(|canonical| canonical == *value);
    valid.then_some(document)
}
pub(crate) fn valid(value: &serde_json::Value) -> bool {
    decode(value).is_some()
}
#[cfg(test)]
mod tests {
    use super::{Command, Fault, Snapshot, State, payload, valid};
    use training_core::ftms::{
        control::{Features, PowerRange},
        procedure::{Capabilities, ControlSession},
        targets::Target,
    };
    fn snapshot() -> Snapshot {
        let mut session = ControlSession::default();
        session
            .connected(
                7,
                Capabilities {
                    features: Features {
                        measurement_bits: 0,
                        target_bits: 1 << 3,
                    },
                    power_range: Some(PowerRange {
                        minimum_watts: 50,
                        maximum_watts: 600,
                        increment_watts: 1,
                    }),
                    inclination_range: None,
                    simulation_limits: None,
                    resistance_limits: None,
                },
                0,
            )
            .unwrap();
        let mut snapshot = session.snapshot();
        snapshot.state = State::Owned;
        snapshot.requested_target = Some(Target::Power(200));
        snapshot.acknowledged_target = Some(Target::Power(180));
        snapshot
    }
    #[test]
    fn observations_keep_requested_acknowledged_and_pending_values_separate() {
        let mut snapshot = snapshot();
        snapshot.pending = Some(training_core::ftms::procedure::Effect {
            generation: 7,
            operation: u64::MAX,
            command: Command::Power(200),
        });
        snapshot.queued = Some(Command::Power(210));
        snapshot.stop_required = true;
        let event = payload("trainer", snapshot, true);
        assert_eq!(
            event,
            serde_json::json!({"version":1,"kind":"trainer_baseline","deviceId":"trainer","generation":"7","state":"owned","ready":true,"requested":{"kind":"power","watts":200},"acknowledged":{"kind":"power","watts":180},"pending":{"operation":"18446744073709551615","command":{"kind":"power","watts":200}},"queued":{"kind":"power","watts":210},"stopRequired":true})
        );
        assert!(valid(&event));
        for field in [
            "generation",
            "extra",
            "pending",
            "requested",
            "state",
            "deviceId",
        ] {
            let mut changed = event.clone();
            changed[field] = match field {
                "generation" => "07".into(),
                "pending" => serde_json::json!({"operation":"0","command":{"kind":"stop"}}),
                "requested" => serde_json::json!({"kind":"stop"}),
                "state" => serde_json::json!({"uncertain":"control_lost"}),
                "deviceId" => " ".into(),
                _ => true.into(),
            };
            assert!(!valid(&changed), "{field}");
        }
        snapshot.state = State::Uncertain(Fault::ControlLost);
        assert!(valid(&payload("trainer", snapshot, false)));
    }
}
