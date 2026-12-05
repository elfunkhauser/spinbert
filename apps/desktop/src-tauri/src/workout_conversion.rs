//! Shared adapter inputs and loss descriptions; format rules stay in each codec.
use training_core::workout::{ResolvedWorkout, Workout};

pub enum WorkoutSource<'a> {
    Authored(&'a Workout),
    Resolved(&'a ResolvedWorkout),
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
pub struct ConversionNotice {
    pub field: String,
    pub message: String,
    pub step_id: Option<String>,
    pub occurrence: Option<usize>,
    /// Power error only, at the stated athlete snapshot. Other losses use explicit units in the message.
    pub maximum_error_milliwatts: Option<u32>,
}
impl ConversionNotice {
    /// A loss that applies to the whole document rather than one step.
    pub fn document(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
            step_id: None,
            occurrence: None,
            maximum_error_milliwatts: None,
        }
    }
    /// A loss at one occurrence of a step in execution order.
    pub fn step(
        step_id: String,
        occurrence: usize,
        field: impl Into<String>,
        message: impl Into<String>,
        maximum_error_milliwatts: Option<u32>,
    ) -> Self {
        Self {
            step_id: Some(step_id),
            occurrence: Some(occurrence),
            maximum_error_milliwatts,
            ..Self::document(field, message)
        }
    }
}
