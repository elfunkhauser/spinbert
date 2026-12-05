//! Consistent snapshots and validated, transactional replacement of local data.
use super::{
    ActivityStore, Database, StoreError, check_table_bounds,
    database::SCHEMAS,
    recording::{MAX_ACTIVITIES, valid_event},
    unsigned,
};
use crate::file_export::{AtomicWriteError, sync_directory, write_atomic_with};
use rusqlite::{Connection, OpenFlags, Row, limits::Limit};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Duration,
};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    time::Instant,
};
use tokio::sync::OwnedSemaphorePermit;

pub(crate) const CANDIDATE_FILE: &str = "candidate.sqlite";
pub(crate) const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(60);
// The largest supported document is a workout context. Leave room for its other row fields.
const MAX_SQLITE_LENGTH: i32 = training_core::workout::MAX_CONTEXT_BYTES as i32 + 4096;
const SCHEMA_QUERY: &str = "SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL";
// Referenced tables precede their dependents. Phone pairing and metric choices tied to local BLE identities stay on this installation.
const RESTORE_TABLES: &[&str] = &[
    "activities",
    "activity_sources",
    "activity_samples",
    "activity_events",
    "device_settings",
    "athlete_settings",
    "workout_revisions",
    "workout_contexts",
    "control_procedures",
    "hidden_dashboard_sections",
    "dashboard_tiles",
    "workout_placement",
    "deleted_workouts",
];

pub struct RestoreCandidate {
    directory: tempfile::TempDir,
    _permit: OwnedSemaphorePermit,
    pub recovered: usize,
}
impl ActivityStore {
    pub async fn backup(&self, destination: PathBuf) -> Result<(), StoreError> {
        reject_live_path(&destination, &self.path)?;
        let source = self.run_with_maintenance_permit(|db| db.snapshot()).await?;
        tokio::task::spawn_blocking(move || {
            write_atomic_with(&destination, |file| {
                drop(copy_snapshot(&source, file.path())?);
                drop(source);
                // Restore recovers unfinished rides in place. Inspect a private copy
                // so the published backup still contains the original checkpoint.
                let parent = file.path().parent().ok_or(StoreError::InvalidData)?;
                let directory = tempfile::tempdir_in(parent).map_err(|_| StoreError::Database)?;
                let staged = directory.path().join(CANDIDATE_FILE);
                std::fs::copy(file.path(), &staged).map_err(|_| StoreError::Database)?;
                validate_restore(staged, |error| error)?;
                reject_sidecars(&destination)
            }).map_err(
                |error| match error {
                    AtomicWriteError::Create => {
                        StoreError::Transfer("Could not create a backup file in that folder.")
                    }
                    AtomicWriteError::Write(StoreError::Database | StoreError::Corrupt)
                    | AtomicWriteError::Sync => {
                        StoreError::Transfer("Could not write the backup. The existing destination was preserved.")
                    }
                    AtomicWriteError::Write(error) => error,
                    AtomicWriteError::Replace => {
                        StoreError::Transfer("Could not replace the backup destination. The existing destination was preserved.")
                    }
                    AtomicWriteError::SyncDirectory => {
                        StoreError::Transfer("The backup file was saved, but its folder could not be synced.")
                    }
                },
            )
        })
        .await
        .map_err(|_| StoreError::Closed)?
    }
    pub async fn prepare_restore(&self, path: PathBuf) -> Result<RestoreCandidate, StoreError> {
        reject_live_path(&path, &self.path)?;
        self.prepare_restore_with(move || {
            reject_sidecars(&path)?;
            // Reject special files and symlinks before opening; opening a FIFO can block.
            let invalid_file =
                StoreError::Transfer("Choose a regular SQLite backup file to restore.");
            if !std::fs::symlink_metadata(&path)
                .map_err(|_| invalid_file)?
                .is_file()
            {
                return Err(invalid_file);
            }
            let file = File::open(path).map_err(|_| invalid_file)?;
            let metadata = file.metadata().map_err(|_| invalid_file)?;
            if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_BYTES {
                return Err(StoreError::Transfer(
                    "Choose a SQLite backup no larger than 1 GiB.",
                ));
            }
            let directory = tempfile::tempdir().map_err(|_| StoreError::Database)?;
            let staged = directory.path().join(CANDIDATE_FILE);
            let mut target = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&staged)
                .map_err(|_| StoreError::Database)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                target
                    .set_permissions(std::fs::Permissions::from_mode(0o600))
                    .map_err(|_| StoreError::Database)?;
            }
            let start = Instant::now();
            let mut input = file.take(MAX_BYTES + 1);
            let mut copied = 0;
            let mut buffer = [0; 64 * 1024];
            loop {
                if start.elapsed() > DEADLINE {
                    return Err(StoreError::Busy);
                }
                let count = input
                    .read(&mut buffer)
                    .map_err(|_| StoreError::InvalidData)?;
                if count == 0 {
                    break;
                }
                copied += count as u64;
                if copied > MAX_BYTES {
                    return Err(StoreError::InvalidData);
                }
                target
                    .write_all(&buffer[..count])
                    .map_err(|_| StoreError::Database)?;
            }
            target.sync_all().map_err(|_| StoreError::Database)?;
            Ok(directory)
        })
        .await
    }

    pub(crate) async fn prepare_restore_with(
        &self,
        stage: impl FnOnce() -> Result<tempfile::TempDir, StoreError> + Send + 'static,
    ) -> Result<RestoreCandidate, StoreError> {
        let permit = self.maintenance_permit()?;
        tokio::task::spawn_blocking(move || {
            let directory = stage()?;
            let recovered = validate_restore(directory.path().join(CANDIDATE_FILE), |error| match error {
                StoreError::Corrupt => StoreError::Transfer(
                    "This file is not a readable SQLite backup. Choose another backup to restore.",
                ),
                error => error,
            })?;
            Ok(RestoreCandidate {
                directory,
                _permit: permit,
                recovered,
            })
        })
        .await
        .map_err(|_| StoreError::Closed)?
    }
    pub async fn restore(&self, candidate: RestoreCandidate) -> Result<PathBuf, StoreError> {
        self.run(move |db| db.restore(candidate)).await
    }
}
/// `unreadable` maps only SQLite-level failures; content validation errors pass through.
fn validate_restore(
    staged: PathBuf,
    unreadable: impl FnOnce(StoreError) -> StoreError,
) -> Result<usize, StoreError> {
    Connection::open_with_flags(&staged, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(StoreError::from)
        .and_then(|mut input| {
            configure_restore_connection(&mut input)?;
            validate_schema(&input)?;
            // Bound the IDs recovery will collect, allowing for UTF-16 SQLite files.
            check_table_bounds(&input, "activities", "id", u64::from(MAX_ACTIVITIES), 256)?;
            // Recovery may overwrite the old reason without reading its contents.
            check_table_bounds(
                &input,
                "activities",
                "interruption_reason",
                u64::MAX,
                MAX_SQLITE_LENGTH as usize,
            )?;
            validate_integrity(&mut input)
        })
        .map_err(unreadable)?;
    // Only an exact known schema reaches application-owned migration/recovery SQL.
    let mut db = Database::open_with(staged, configure_restore_connection)?;
    install_deadline(&mut db.connection)?;
    let recovered = db.recover()?.len();
    validate_contents(&db)?;
    db.connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")?;
    Ok(recovered)
}
fn configure_restore_connection(connection: &mut Connection) -> Result<(), StoreError> {
    connection.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_SQLITE_LENGTH)?;
    connection.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 64 * 1024)?;
    connection.set_limit(Limit::SQLITE_LIMIT_SCHEMA, 128)?;
    connection.execute_batch("PRAGMA trusted_schema=OFF;")?;
    install_deadline(connection)
}
fn reject_sidecars(path: &Path) -> Result<(), StoreError> {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if Path::new(&sidecar).exists() {
            return Err(StoreError::Transfer(
                "Choose a completed single-file backup, not a live SQLite database.",
            ));
        }
    }
    Ok(())
}
fn reject_live_path(path: &Path, live: &Path) -> Result<(), StoreError> {
    let mut protected = vec![live.to_path_buf(), live.with_extension("lock")];
    protected.extend(
        ["-wal", "-shm"].map(|suffix| PathBuf::from(format!("{}{suffix}", live.display()))),
    );
    let invalid_path =
        StoreError::Transfer("Choose a separate backup file outside the live database files.");
    for protected in protected {
        if path == protected
            || path
                .canonicalize()
                .ok()
                .zip(protected.canonicalize().ok())
                .is_some_and(|(a, b)| a == b)
        {
            return Err(invalid_path);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if std::fs::metadata(path)
                .ok()
                .zip(std::fs::metadata(&protected).ok())
                .is_some_and(|(a, b)| a.dev() == b.dev() && a.ino() == b.ino())
            {
                return Err(invalid_path);
            }
        }
        #[cfg(windows)]
        if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
            && std::fs::symlink_metadata(&protected).is_ok_and(|metadata| metadata.is_file())
            && same_file::is_same_file(path, &protected).unwrap_or(false)
        {
            return Err(invalid_path);
        }
    }
    Ok(())
}
fn install_deadline(connection: &mut Connection) -> Result<(), StoreError> {
    let start = Instant::now();
    connection.progress_handler(1000, Some(move || start.elapsed() > DEADLINE))?;
    Ok(())
}
fn copy_snapshot(source: &Connection, path: &Path) -> Result<Connection, StoreError> {
    let pages: u64 = source.pragma_query_value(None, "page_count", |r| unsigned(r, 0))?;
    let size: u64 = source.pragma_query_value(None, "page_size", |r| unsigned(r, 0))?;
    if pages.saturating_mul(size) > MAX_BYTES {
        return Err(StoreError::Transfer(
            "This database exceeds the 1 GiB backup limit.",
        ));
    }
    let mut target = Connection::open(path)?;
    let start = Instant::now();
    {
        let backup = rusqlite::backup::Backup::new(source, &mut target)?;
        loop {
            if start.elapsed() > DEADLINE {
                return Err(StoreError::Busy);
            }
            match backup.step(256)? {
                rusqlite::backup::StepResult::Done => break,
                rusqlite::backup::StepResult::More => {}
                _ => return Err(StoreError::Busy),
            }
        }
    }
    target.execute_batch("PRAGMA journal_mode=DELETE;")?;
    Ok(target)
}
fn schema_entry(row: &Row<'_>) -> rusqlite::Result<(String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}
fn schema(connection: &Connection) -> Result<BTreeSet<(String, String, String)>, StoreError> {
    let mut statement = connection.prepare(SCHEMA_QUERY)?;
    Ok(statement
        .query_map([], schema_entry)?
        .collect::<Result<_, _>>()?)
}
fn validate_schema(connection: &Connection) -> Result<(), StoreError> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !(1..=SCHEMAS.len() as i64).contains(&version) {
        return Err(StoreError::UnsupportedVersion(version));
    }
    let expected = Connection::open_in_memory()?;
    for schema in &SCHEMAS[..version as usize] {
        expected.execute_batch(schema)?;
    }
    let mismatch =
        StoreError::Transfer("This file does not have a supported training database schema.");
    let mut remaining = schema(&expected)?;
    let mut statement = connection.prepare(SCHEMA_QUERY)?;
    for entry in statement.query_map([], schema_entry)? {
        if !remaining.remove(&entry?) {
            return Err(mismatch);
        }
    }
    if !remaining.is_empty() {
        return Err(mismatch);
    }
    Ok(())
}
fn validate_integrity(connection: &mut Connection) -> Result<(), StoreError> {
    install_deadline(connection)?;
    let integrity: String = connection.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" || connection.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(StoreError::Corrupt);
    }
    Ok(())
}
fn validate_contents(db: &Database) -> Result<(), StoreError> {
    db.validate_athlete_settings()?;
    db.validate_workout_revisions()?;
    db.validate_workout_contexts()?;
    db.validate_control_procedures()?;
    db.hidden_dashboard_sections()?;
    db.dashboard_tiles()?;
    db.metric_sources()?;
    db.workout_placement()?;
    check_table_bounds(
        &db.connection,
        "deleted_workouts",
        "workout_id",
        100_000,
        128,
    )?;
    for (table, column) in [
        ("activity_sources", "metadata"),
        ("activity_samples", "metadata"),
        ("activity_events", "payload"),
    ] {
        check_table_bounds(&db.connection, table, column, u64::MAX, 4096)?;
    }
    let mut statement = db
        .connection
        .prepare("SELECT id,event_sequence,elapsed_ms FROM activities ORDER BY id")?;
    let rides = statement
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, unsigned(r, 1)?, unsigned(r, 2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let start = Instant::now();
    for (id, expected, elapsed) in rides {
        if start.elapsed() > DEADLINE {
            return Err(StoreError::Busy);
        }
        let samples: u64 = db.connection.query_row(
            "SELECT count(*) FROM activity_samples WHERE activity_id=?1",
            [&id],
            |r| unsigned(r, 0),
        )?;
        let sources: u64 = db.connection.query_row(
            "SELECT count(*) FROM activity_sources WHERE activity_id=?1",
            [&id],
            |r| unsigned(r, 0),
        )?;
        // Reuse the canonical history validator; bound its in-memory collections first.
        if samples > 100_000 || sources > 4096 {
            return Err(StoreError::Transfer(
                "This backup exceeds the per-activity validation limit.",
            ));
        }
        db.activity(&id)?;
        let mut events = db.connection.prepare("SELECT sequence,elapsed_ms,payload FROM activity_events WHERE activity_id=?1 ORDER BY sequence")?;
        let mut rows = events.query([&id])?;
        let mut sequence = 0;
        let mut last_time = 0;
        let mut binding_contexts = BTreeMap::new();
        while let Some(row) = rows.next()? {
            sequence += 1;
            let time = unsigned(row, 1)?;
            if unsigned(row, 0)? != sequence || time < last_time || time > elapsed {
                return Err(StoreError::InvalidData);
            }
            last_time = time;
            let json: String = row.get(2)?;
            let value: serde_json::Value =
                serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
            if !valid_event(
                &db.connection,
                &mut binding_contexts,
                &id,
                sequence,
                time,
                &value,
            )? {
                return Err(StoreError::InvalidData);
            }
        }
        if sequence != expected {
            return Err(StoreError::InvalidData);
        }
    }
    Ok(())
}
impl Database {
    pub(super) fn snapshot(&self) -> Result<Connection, StoreError> {
        let connection = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.execute_batch("BEGIN;")?;
        let _: i64 =
            connection.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
        Ok(connection)
    }
    pub(super) fn restore(&mut self, candidate: RestoreCandidate) -> Result<PathBuf, StoreError> {
        let active: bool = self.connection.query_row("SELECT EXISTS(SELECT 1 FROM activities WHERE state IN ('recording','paused','finishing'))", [], |r| r.get(0))?;
        if active {
            return Err(StoreError::Transfer(
                "Finish saving all active recordings before restoring.",
            ));
        }

        let directory = recovery_directory(&self.path)?;
        let recovery = tempfile::Builder::new()
            .prefix("activities-before-restore-")
            .suffix(".sqlite")
            .tempfile_in(&directory)
            .map_err(|_| StoreError::Database)?;
        validate_integrity(&mut copy_snapshot(&self.connection, recovery.path())?)?;
        recovery
            .as_file()
            .sync_all()
            .map_err(|_| StoreError::Database)?;
        let (_, recovery_path) = recovery.keep().map_err(|_| StoreError::Database)?;
        sync_directory(&directory).map_err(|_| StoreError::Database)?;
        let staged = candidate.directory.path().join(CANDIDATE_FILE);
        self.connection.execute(
            "ATTACH DATABASE ?1 AS restored",
            [staged.to_str().ok_or(StoreError::InvalidData)?],
        )?;
        install_deadline(&mut self.connection)?;
        let result = (|| {
            let tx = self
                .connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for table in RESTORE_TABLES.iter().rev() {
                tx.execute_batch(&format!("DELETE FROM main.{table};"))?;
            }
            for table in RESTORE_TABLES {
                tx.execute_batch(&format!(
                    "INSERT INTO main.{table} SELECT * FROM restored.{table};"
                ))?;
            }
            tx.commit()?;
            Ok(recovery_path)
        })();
        let cleanup = self.connection.progress_handler(0, None::<fn() -> bool>);
        let detach = self
            .connection
            .execute_batch("DETACH DATABASE restored;")
            .map_err(StoreError::from);
        match result {
            Err(error) => Err(error),
            Ok(path) => {
                if detach.is_err() || cleanup.is_err() {
                    eprintln!("Storage restore committed; staged database cleanup failed.");
                }
                // Keep only the newest pre-restore copy; older ones are stale full data copies.
                let stale = path
                    .parent()
                    .map(std::fs::read_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|old| *old != path && is_recovery_copy(old))
                    .collect::<Vec<_>>();
                for old in stale {
                    if std::fs::remove_file(old).is_err() {
                        eprintln!("Storage restore committed; an older recovery copy remains.");
                    }
                }
                Ok(path)
            }
        }
    }
}

pub(super) fn is_recovery_copy(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "sqlite")
        && path.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .starts_with("activities-before-restore-")
        })
}

/// Pre-restore copies are full health-data copies, so they live in a directory that
/// mobile backups exclude (Android backup rules, the iOS flag below).
pub(super) fn recovery_directory(database: &Path) -> Result<PathBuf, StoreError> {
    let parent = database.parent().ok_or(StoreError::InvalidData)?;
    let directory = parent.join("restore-recovery");
    std::fs::create_dir_all(&directory).map_err(|_| StoreError::Database)?;
    #[cfg(target_os = "ios")]
    crate::phone_remote::mobile::exclude_from_backup(&directory, true)
        .map_err(|_| StoreError::Database)?;
    // Copies made before this directory existed move into it.
    for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        let old = entry.path();
        if is_recovery_copy(&old)
            && std::fs::rename(&old, directory.join(entry.file_name())).is_err()
        {
            eprintln!("A recovery copy could not move out of the backed-up directory.");
        }
    }
    Ok(directory)
}

#[cfg(test)]
mod tests;
