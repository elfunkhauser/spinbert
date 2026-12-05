//! Bounded ZWO adapter. XML names and FTP fractions never enter the core model.
use crate::workout_conversion::ConversionNotice;
use training_core::workout::{ValidationError, Workout};

mod export;
mod import;
pub use export::{ExportedZwo, encode};
pub use import::decode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZwoError {
    TooLarge,
    ResolutionRequired,
    Malformed,
    Unsupported { field: String },
    Precision { field: String },
    InvalidWorkout(ValidationError),
}
#[derive(Debug)]
pub struct ImportedZwo {
    pub workout: Workout,
    pub notices: Vec<ConversionNotice>,
}
#[cfg(test)]
mod tests;
