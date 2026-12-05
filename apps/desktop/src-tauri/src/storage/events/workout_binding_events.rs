//! A reconnection keeps the immutable context's device and command envelope.
use super::parse_counter;
use serde::{Deserialize, Serialize};
use training_core::capture::WorkoutDeviceBinding;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    version: u8,
    kind: String,
    action: String,
    execution_id: String,
    device_id: String,
    generation: String,
}
pub(crate) fn payload(binding: &WorkoutDeviceBinding) -> serde_json::Value {
    serde_json::to_value(Document {
        version: 1,
        kind: "workout_binding".into(),
        action: "prepared".into(),
        execution_id: binding.execution_id().into(),
        device_id: binding.device_id().into(),
        generation: binding.generation().to_string(),
    })
    .expect("validated connection IDs and integer generation")
}
pub(crate) fn decode(value: &serde_json::Value) -> Option<WorkoutDeviceBinding> {
    let document = Document::deserialize(value).ok()?;
    if document.version != 1 || document.kind != "workout_binding" || document.action != "prepared"
    {
        return None;
    }
    let generation = parse_counter(&document.generation)?;
    WorkoutDeviceBinding::new(document.execution_id, document.device_id, generation).ok()
}

#[cfg(test)]
mod tests;
