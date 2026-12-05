//! Paired LAN remote protocol shared by the desktop server and mobile client.
use crate::storage::{ActivityStore, phone_remote::Pairing};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    path::Path,
    time::Duration,
};
use ts_rs::TS;
use wire::Key;

const STATUS_MAX_AGE: Duration = Duration::from_secs(3);

#[cfg(any(mobile, test))]
mod client;
#[cfg(mobile)]
pub(crate) mod mobile;
#[cfg(any(desktop, test))]
mod network;
#[cfg(any(desktop, test))]
pub(crate) mod server;
mod wire;

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 80 && !name.chars().any(char::is_control)
}

fn key_fingerprint(key: &Key) -> [u8; 32] {
    // Change this tag only when the pairing key derivation changes.
    Sha256::new()
        .chain_update([3u8])
        .chain_update(key)
        .finalize()
        .into()
}

fn read_pairing_key(path: &Path, fingerprint: Option<[u8; 32]>) -> io::Result<Option<Key>> {
    let bytes = match std::fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    // A crash around the SQLite commit can leave both keys on disk.
    let (keys, _) = bytes.as_chunks::<{ size_of::<Key>() }>();
    Ok(keys
        .iter()
        .copied()
        .find(|key| Some(key_fingerprint(key)) == fingerprint))
}

fn write_pairing_keys(
    path: &Path,
    old: Option<Key>,
    key: Key,
) -> Result<(), crate::file_export::AtomicWriteError<io::Error>> {
    crate::file_export::write_atomic_with(path, |f| {
        if let Some(old) = old {
            f.write_all(&old)?;
        }
        f.write_all(&key)
    })
}

async fn commit_pairing(
    store: &ActivityStore,
    path: &Path,
    old: Option<Key>,
    key: Key,
    pairing: &mut Pairing,
    storage_error: &'static str,
) -> Result<bool, &'static str> {
    pairing.key_fingerprint = Some(key_fingerprint(&key));
    pairing.paired_ms = Some(crate::runtime::utc_ms().map_err(|_| "Check the system clock.")?);
    // A crash on either side of the SQLite commit must leave its selected key readable.
    write_pairing_keys(path, old, key).map_err(|_| storage_error)?;
    store
        .save_phone_pairing(pairing)
        .await
        .map_err(|_| storage_error)?;
    // The committed fingerprint already revokes the old key if pruning fails.
    Ok(write_pairing_keys(path, None, key).is_ok())
}

fn forget_pairing(
    path: &Path,
    pairing: &mut Pairing,
    storage_error: &'static str,
) -> Result<(), &'static str> {
    match std::fs::remove_file(path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err("Could not remove the phone remote key."),
    }
    pairing.phone = None;
    pairing.laptop_name = None;
    pairing.paired_ms = None;
    pairing.key_fingerprint = None;
    crate::file_export::sync_directory(path.parent().ok_or(storage_error)?)
        .map_err(|_| storage_error)
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeenInterval {
    pub execution_id: String,
    pub revision: String,
    pub ordinal: usize,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PhoneCommand {
    Pause {
        seen_ride: String,
    },
    Resume {
        seen_ride: String,
    },
    Power {
        #[ts(type = "-10 | -5 | 5 | 10")]
        delta: i16,
        seen_target: i16,
    },
    NextInterval {
        seen_interval: SeenInterval,
    },
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhoneWorkout {
    pub name: String,
    pub interval: String,
    pub seen_interval: SeenInterval,
    pub total_intervals: usize,
    pub next_interval: Option<String>,
    pub remaining_ms: Option<f64>,
    pub remaining_mm: Option<f64>,
    pub progress: Option<f64>,
    pub finish_ramp: bool,
    pub can_advance: bool,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStatus {
    pub age_ms: u32,
    pub ride_id: Option<String>,
    pub ride_state: String,
    pub active_ms: String,
    pub watts: Option<f64>,
    pub heart_rate: Option<f64>,
    pub prescribed_watts: Option<f64>,
    pub trainer_watts: Option<i16>,
    pub workout: Option<PhoneWorkout>,
    pub error: Option<String>,
}

#[cfg(any(mobile, test))]
impl PhoneStatus {
    fn age_after(&self, elapsed: Duration) -> Duration {
        Duration::from_millis(u64::from(self.age_ms)).saturating_add(elapsed)
    }
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PhoneResult {
    Ok,
    Refused { reason: String },
}

impl PhoneResult {
    fn refused(reason: &str) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }
}

#[cfg(any(desktop, test))]
#[derive(Serialize, TS)]
pub struct PhoneRequest {
    pub id: String,
    pub command: PhoneCommand,
}

#[cfg(any(desktop, test))]
#[derive(Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSettings {
    pub enabled: bool,
    pub connected: bool,
    pub lock_state_unavailable: bool,
    pub address: Option<String>,
    pub qr_svg: Option<String>,
    pub qr_expired: bool,
    pub phone: Option<String>,
    pub error: Option<String>,
}

#[cfg(desktop)]
pub(crate) mod host;

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum PhoneMessage {
    Status { status: Box<PhoneStatus> },
    Result { reply_to: u32, result: PhoneResult },
}

#[cfg(any(mobile, test))]
#[cfg_attr(not(mobile), allow(dead_code))] // Desktop tests only export the IPC type.
#[derive(Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum LaptopState {
    Local,
    Pairing,
    Remote {
        laptop: String,
        connected: bool,
        status: Option<Box<PhoneStatus>>,
        error: Option<String>,
    },
}

#[cfg(any(mobile, test))]
#[derive(Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LaptopMode {
    Enter,
    Leave,
    Forget,
}
