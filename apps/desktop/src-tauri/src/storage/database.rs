use super::StoreError;
use rusqlite::{Connection, OpenFlags};
use std::{path::PathBuf, time::Duration};

pub(super) const SCHEMAS: [&str; 13] = [
    include_str!("migrations/001_activity-schema.sql"),
    include_str!("migrations/002_device-settings-schema.sql"),
    include_str!("migrations/003_athlete-settings-schema.sql"),
    include_str!("migrations/004_workout-schema.sql"),
    include_str!("migrations/005_workout-context-schema.sql"),
    include_str!("migrations/006_control-history-schema.sql"),
    include_str!("migrations/007_dashboard-sections-schema.sql"),
    include_str!("migrations/008_dashboard-tiles-schema.sql"),
    include_str!("migrations/009_deleted-workouts-schema.sql"),
    include_str!("migrations/010_workout-placement-schema.sql"),
    include_str!("migrations/011_phone-remote-schema.sql"),
    include_str!("migrations/012_laptop-remote-schema.sql"),
    include_str!("migrations/013_metric-sources-schema.sql"),
];

struct WriterLease(std::fs::File);
impl Drop for WriterLease {
    // Unlock explicitly: a forked child can briefly retain the same open file description.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
pub(crate) struct Database {
    pub(super) connection: Connection,
    pub(super) path: PathBuf,
    _lease: WriterLease,
}
impl Database {
    pub(super) fn open(path: PathBuf) -> Result<Self, StoreError> {
        Self::open_with(path, |_| Ok(()))
    }

    pub(super) fn open_with(
        path: PathBuf,
        configure: impl FnOnce(&mut Connection) -> Result<(), StoreError>,
    ) -> Result<Self, StoreError> {
        let lease = WriterLease(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))
                .map_err(|_| StoreError::Database)?,
        );
        lease.0.try_lock().map_err(|_| StoreError::Busy)?;
        // A recovery copy opened for inspection is not the live store; leave its folder alone.
        if !super::backup::is_recovery_copy(&path) {
            super::backup::recovery_directory(&path)?;
        }
        let mut connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&mut connection)?;
        // Inspect version before changing journal mode, so newer stores remain untouched.
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if !(0..=SCHEMAS.len() as i64).contains(&version) {
            return Err(StoreError::UnsupportedVersion(version));
        }
        connection.busy_timeout(Duration::from_millis(250))?;
        // secure_delete zeroes deleted rows and freed pages, so backups cannot carry them.
        connection.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;",
        )?;
        #[cfg(target_os = "macos")]
        connection.execute_batch("PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;")?;
        let tx = connection.transaction()?;
        // Version 0 needs the activity schema first. Version 1 already has it.
        for schema in &SCHEMAS[version as usize..] {
            tx.execute_batch(schema)?;
        }
        for (name, expected) in [
            ("foreign_keys", 1_i64),
            ("synchronous", 2),
            ("secure_delete", 1),
        ] {
            let actual: i64 = tx.pragma_query_value(None, name, |row| row.get(0))?;
            if actual != expected {
                return Err(StoreError::Database);
            }
        }
        let journal: String = tx.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if journal != "wal" {
            return Err(StoreError::Database);
        }
        tx.prepare("SELECT a.id,a.version,a.start_utc_ms,a.end_utc_ms,a.state,a.elapsed_ms,a.active_ms,a.sample_sequence,a.event_sequence,a.interruption_reason,s.sequence,s.start_ms,s.end_ms,s.power,s.heart_rate,s.cadence,s.speed,s.distance_m,s.metadata,e.sequence,e.elapsed_ms,e.payload,d.metadata FROM activities a LEFT JOIN activity_samples s ON s.activity_id=a.id LEFT JOIN activity_events e ON e.activity_id=a.id LEFT JOIN activity_sources d ON d.activity_id=a.id LIMIT 0")?;
        tx.prepare("SELECT device_id,wheel_circumference_mm FROM device_settings LIMIT 0")?;
        tx.prepare(
            "SELECT sequence,revision,effective_utc_ms,document FROM athlete_settings LIMIT 0",
        )?;
        tx.prepare("SELECT sequence,id,document FROM workout_revisions LIMIT 0")?;
        tx.prepare("SELECT sequence,execution_id,activity_id,workout_id,prepared_utc_ms,document FROM workout_contexts LIMIT 0")?;
        tx.prepare("SELECT sequence,activity_id,generation,operation,document FROM control_procedures LIMIT 0")?;
        tx.prepare("SELECT section FROM hidden_dashboard_sections LIMIT 0")?;
        tx.prepare("SELECT id,right_column FROM workout_placement LIMIT 0")?;
        tx.prepare("SELECT position,metric FROM dashboard_tiles LIMIT 0")?;
        tx.prepare("SELECT workout_id,deleted_utc_ms FROM deleted_workouts LIMIT 0")?;
        tx.prepare(
            "SELECT enabled,port,phone,paired_ms,key_fingerprint,laptop_name FROM phone_remote LIMIT 0",
        )?;
        tx.prepare("SELECT metric,device_id,channel FROM metric_sources LIMIT 0")?;
        tx.commit()?;
        Ok(Self {
            connection,
            path,
            _lease: lease,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Database, StoreError};

    #[test]
    fn explicit_lease_release_allows_reopen_with_inherited_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lease.sqlite");
        let db = Database::open(path.clone()).unwrap();
        let inherited = db._lease.0.try_clone().unwrap();
        assert!(matches!(
            Database::open(path.clone()),
            Err(StoreError::Busy)
        ));
        drop(db);
        let reopened = Database::open(path).unwrap();
        drop(inherited);
        drop(reopened);
    }
}
