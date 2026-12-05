//! Platform-independent training protocol and session logic.
//!
//! Device I/O, scheduling, storage and UI bindings belong to the native host.

pub mod activity;
pub mod analysis;
pub mod capture;
pub mod csc;
pub mod cycling_power;
pub mod ftms;
pub mod heart_rate;
pub mod input;
pub mod recording;
pub mod revolutions;
pub mod session;
pub mod sources;
pub mod virtual_speed;
pub mod workout;
