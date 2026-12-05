//! Adapter for explicit accepted requests on the canonical activity event stream.
use super::parse_counter;
use crate::trainer_command::TrainerCommand;
use serde::{Deserialize, Serialize};
use training_core::ftms::procedure::Command;
use training_core::workout::check_id;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Document {
    pub(crate) version: u8,
    pub(crate) kind: String,
    pub(crate) device_id: String,
    pub(crate) generation: String,
    pub(crate) command: TrainerCommand,
}
pub(crate) fn payload(device_id: &str, generation: u64, command: Command) -> serde_json::Value {
    serde_json::to_value(Document {
        version: 1,
        kind: "trainer_request".into(),
        device_id: device_id.into(),
        generation: generation.to_string(),
        command: command.into(),
    })
    .expect("bounded validated request identity and integer command")
}
pub(crate) fn decode(value: &serde_json::Value) -> Option<Document> {
    let document = Document::deserialize(value).ok()?;
    let valid = document.version == 1
        && document.kind == "trainer_request"
        && check_id(&document.device_id).is_ok()
        && parse_counter(&document.generation).is_some()
        && serde_json::to_value(&document).is_ok_and(|canonical| canonical == *value);
    valid.then_some(document)
}

pub(crate) fn valid(value: &serde_json::Value) -> bool {
    decode(value).is_some()
}
#[cfg(test)]
mod tests {
    use super::{Command, payload, valid};
    #[test]
    fn wire_format_reuses_the_command_codec_and_rejects_unknown_or_noncanonical_values() {
        let event = payload("trainer", u64::MAX, Command::Power(183));
        assert_eq!(
            event,
            serde_json::json!({"version":1,"kind":"trainer_request","deviceId":"trainer","generation":"18446744073709551615","command":{"kind":"power","watts":183}})
        );
        assert!(valid(&event));
        for field in ["extra", "generation", "deviceId", "version", "command"] {
            let mut changed = event.clone();
            match field {
                "extra" => changed[field] = true.into(),
                "generation" => changed[field] = "01".into(),
                "deviceId" => changed[field] = " ".into(),
                "version" => changed[field] = 2.into(),
                _ => changed[field] = serde_json::json!({"kind":"stop","watts":183}),
            }
            assert!(!valid(&changed), "{field}");
        }
    }
}
