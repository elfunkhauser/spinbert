//! Single SQLite writer on a dedicated thread. No database work in the BLE/UI runtime lock.
pub mod athlete;
pub mod backup;
pub mod control_history;
pub mod control_history_view;
pub mod dashboard_sections;
pub mod dashboard_tiles;
mod database;
pub mod device_settings;
pub(crate) mod events;
pub mod history;
mod recording;
pub mod workout_contexts;
pub mod workouts;
use database::Database;
use history::comparison::SavedComparison;
use history::{RideSeries, SavedActivity, SavedRide, WeekTotal};
pub use recording::{CommittedPosition, SampleBatch, StoredEvent};
pub(crate) use recording::{TimerAction, state_name};
use rusqlite::Connection;
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    Database,
    Full,
    ReadOnly,
    Corrupt,
    UnsupportedVersion(i64),
    InvalidData,
    InvalidBucketWidth,
    DuplicateComparisonActivity,
    InvalidWeekBoundaries,
    Export(&'static str),
    Transfer(&'static str),
    Busy,
    Closed,
}
impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::SqliteFailure(code, _) => match code.code {
                rusqlite::ErrorCode::DiskFull => Self::Full,
                rusqlite::ErrorCode::ReadOnly => Self::ReadOnly,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                    Self::Busy
                }
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase => {
                    Self::Corrupt
                }
                _ => Self::Database,
            },
            _ => Self::Database,
        }
    }
}

type Reply<T> = oneshot::Sender<Result<T, StoreError>>;
enum Request {
    Run(Box<dyn FnOnce(&mut Database) + Send>),
    Close { reply: Reply<()> },
}

pub struct ActivityStore {
    sender: mpsc::Sender<Request>,
    path: PathBuf,
    maintenance: std::sync::Arc<tokio::sync::Semaphore>,
}
impl ActivityStore {
    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Database) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        self.call(|reply| {
            Request::Run(Box::new(move |db| {
                let _ = reply.send(operation(db));
            }))
        })
        .await
    }

    async fn run_with_maintenance_permit<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Database) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        let permit = self.maintenance_permit()?;
        self.run(move |db| {
            // The writer must hold the permit even if the caller cancels.
            let _permit = permit;
            operation(db)
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn with_database<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Database) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        self.run(operation).await
    }

    pub async fn open(path: PathBuf) -> Result<Self, StoreError> {
        let (sender, mut receiver) = mpsc::channel(16);
        let (ready, result) = oneshot::channel();
        let database_path = path.clone();
        std::thread::Builder::new()
            .name("activity-store".into())
            .spawn(move || {
                let mut db = match Database::open(path) {
                    Ok(db) => db,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Some(request) = receiver.blocking_recv() {
                    match request {
                        Request::Run(operation) => operation(&mut db),
                        Request::Close { reply } => {
                            drop(db);
                            let _ = reply.send(Ok(()));
                            break;
                        }
                    }
                }
            })
            .map_err(|_| StoreError::Closed)?;
        result.await.map_err(|_| StoreError::Closed)??;
        Ok(Self {
            sender,
            path: database_path,
            maintenance: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        })
    }

    #[cfg(test)]
    pub(crate) async fn hold_writer(&self) -> std::sync::mpsc::Sender<()> {
        let (entered, pending) = oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        self.submit(Request::Run(Box::new(move |_| {
            let _ = entered.send(());
            let _ = blocked.recv();
        })))
        .unwrap();
        pending.await.unwrap();
        release
    }

    pub async fn export_fit(
        &self,
        id: String,
    ) -> Result<crate::fit_export::EncodedFit, StoreError> {
        self.export_activity(id, crate::activity_export::ActivityExportFormat::Fit)
            .await
    }
    pub async fn export_activity(
        &self,
        id: String,
        format: crate::activity_export::ActivityExportFormat,
    ) -> Result<crate::activity_export::EncodedActivity, StoreError> {
        self.run(move |db| db.export_activity(&id, format)).await
    }
    pub async fn delete_activity(&self, id: String) -> Result<(), StoreError> {
        self.run(move |db| db.delete_activity(&id, false)).await
    }
    pub async fn discard_recording(&self, id: String) -> Result<(), StoreError> {
        self.run(move |db| db.delete_activity(&id, true)).await
    }
    pub async fn rides(&self, offset: u32) -> Result<Vec<SavedRide>, StoreError> {
        self.run(move |db| db.rides(offset)).await
    }
    pub async fn activity(&self, id: String) -> Result<SavedActivity, StoreError> {
        self.run(move |db| db.activity(&id)).await
    }
    pub async fn activity_series(
        &self,
        id: String,
        bucket_ms: Option<u64>,
    ) -> Result<RideSeries, StoreError> {
        self.run(move |db| db.activity_series(&id, bucket_ms).map(Into::into))
            .await
    }
    pub async fn comparison(
        &self,
        id: String,
        other_id: String,
    ) -> Result<SavedComparison, StoreError> {
        self.run(move |db| db.comparison(&id, &other_id)).await
    }
    pub async fn weekly_totals(
        &self,
        week_starts_utc_ms: Vec<i64>,
    ) -> Result<Vec<WeekTotal>, StoreError> {
        self.run(move |db| {
            db.weekly_totals(&week_starts_utc_ms)
                .map(|totals| totals.into_iter().map(Into::into).collect())
        })
        .await
    }
    /// Release the connection before returning, useful for normal shutdown and Windows file cleanup.
    pub async fn close(&self) -> Result<(), StoreError> {
        self.call(|reply| Request::Close { reply }).await
    }
    async fn call<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, StoreError> {
        let (reply, result) = oneshot::channel();
        self.submit(make(reply))?;
        result.await.map_err(|_| StoreError::Closed)?
    }
    fn maintenance_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, StoreError> {
        self.maintenance
            .clone()
            .try_acquire_owned()
            .map_err(|_| StoreError::Busy)
    }
    fn submit(&self, request: Request) -> Result<(), StoreError> {
        self.sender.try_send(request).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => StoreError::Busy,
            mpsc::error::TrySendError::Closed(_) => StoreError::Closed,
        })
    }
}

fn integer(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::InvalidData)
}

fn unsigned(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn insert_immutable<T: PartialEq>(
    previous: Option<T>,
    value: &T,
    insert: impl FnOnce() -> rusqlite::Result<usize>,
) -> Result<(), StoreError> {
    match previous {
        Some(previous) if &previous == value => Ok(()),
        Some(_) => Err(StoreError::InvalidData),
        None => insert().map(|_| ()).map_err(StoreError::from),
    }
}

fn validate_rows(
    connection: &Connection,
    sql: &str,
    mut validate: impl FnMut(&rusqlite::Row<'_>) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut query = connection.prepare(sql)?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        validate(row)?;
    }
    Ok(())
}

fn check_table_bounds(
    connection: &Connection,
    table: &str,
    column: &str,
    max_rows: u64,
    max_bytes: usize,
) -> Result<(), StoreError> {
    if max_rows != u64::MAX {
        let count: u64 =
            connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                unsigned(r, 0)
            })?;
        if count > max_rows {
            return Err(StoreError::InvalidData);
        }
    }
    if max_bytes == usize::MAX {
        return Ok(());
    }
    let oversized: bool = connection.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM {table} WHERE length(CAST({column} AS BLOB))>{max_bytes})"
        ),
        [],
        |r| r.get(0),
    )?;
    if oversized {
        return Err(StoreError::InvalidData);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ActivityStore, Connection, Database, PathBuf, Request, SampleBatch, StoreError,
        StoredEvent, mpsc,
    };
    use training_core::{
        activity::{ActivitySample, MetricValue, Quality},
        recording::RecordingState,
    };
    pub(super) fn batch(samples: Vec<ActivitySample>) -> SampleBatch {
        let elapsed_ms = samples.last().map_or(0, |s| s.end_ms);
        SampleBatch {
            start_utc_ms: None,
            samples,
            events: vec![],
            elapsed_ms,
            active_ms: elapsed_ms,
            state: RecordingState::Recording,
            end_utc_ms: None,
        }
    }
    pub(super) fn sample(sequence: u64, source: &str) -> ActivitySample {
        ActivitySample {
            sequence,
            start_ms: (sequence - 1) * 1_000,
            end_ms: sequence * 1_000,
            power: Some(MetricValue {
                value: 0.0,
                coverage_ms: 250,
                source_id: source.into(),
                quality: Quality::Estimated,
            }),
            heart_rate: None,
            cadence: None,
            speed: None,
            trainer_speed: None,
            distance: None,
        }
    }
    #[tokio::test]
    async fn real_database_roundtrip_reopen_and_transaction_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activities.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        store.create("ride".into(), 1_000).await.unwrap();
        store
            .with_database(|db| db.source("ride", "trainer", &serde_json::json!({})))
            .await
            .unwrap();
        let mut first = sample(1, "trainer");
        first.heart_rate = Some(MetricValue {
            value: 123.0,
            coverage_ms: 200,
            source_id: "trainer".into(),
            quality: Quality::Measured,
        });
        first.cadence = Some(MetricValue {
            value: 88.5,
            coverage_ms: 250,
            source_id: "trainer".into(),
            quality: Quality::Estimated,
        });
        first.speed = Some(MetricValue {
            value: 3.2,
            coverage_ms: 250,
            source_id: "trainer".into(),
            quality: Quality::Estimated,
        });
        store
            .append("ride".into(), batch(vec![first.clone()]))
            .await
            .unwrap();
        assert_eq!(
            store
                .append(
                    "ride".into(),
                    batch(vec![sample(2, "trainer"), sample(3, "missing-source")])
                )
                .await,
            Err(StoreError::InvalidData)
        );
        assert_eq!(
            store.with_database(|db| db.samples("ride")).await.unwrap(),
            vec![first.clone()]
        );
        store.close().await.unwrap();
        let reopened = ActivityStore::open(path).await.unwrap();
        assert_eq!(
            reopened
                .with_database(|db| db.samples("ride"))
                .await
                .unwrap(),
            vec![first]
        );
        assert_eq!(
            reopened
                .append("ride".into(), batch(vec![sample(3, "trainer")]))
                .await,
            Err(StoreError::InvalidData)
        );
        reopened.close().await.unwrap();
    }
    #[tokio::test]
    async fn deleted_ride_leaves_no_bytes_in_database_or_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activities.sqlite");
        let marker = "deleted-ride-marker-6f1c";
        let store = ActivityStore::open(path.clone()).await.unwrap();
        store.create("ride".into(), 1_000).await.unwrap();
        store
            .with_database(move |db| {
                db.source("ride", "trainer", &serde_json::json!({ "name": marker }))
            })
            .await
            .unwrap();
        store.discard_recording("ride".into()).await.unwrap();
        let backup = dir.path().join("backup.sqlite");
        store.backup(backup.clone()).await.unwrap();
        store.close().await.unwrap();
        for file in [path, backup] {
            let bytes = std::fs::read(&file).unwrap();
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                "{file:?} still holds deleted ride bytes"
            );
        }
    }
    #[test]
    fn newer_schema_is_not_changed_and_failed_migration_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future.sqlite");
        let conn = Connection::open(&path).unwrap();
        let future_version = super::database::SCHEMAS.len() as i64 + 1;
        conn.pragma_update(None, "user_version", future_version)
            .unwrap();
        conn.execute_batch("CREATE TABLE keep(value TEXT); INSERT INTO keep VALUES('original');")
            .unwrap();
        drop(conn);
        assert!(matches!(
            Database::open(path.clone()),
            Err(StoreError::UnsupportedVersion(version)) if version == future_version
        ));
        let conn = Connection::open(&path).unwrap();
        let journal: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(journal, "delete");
        assert_eq!(
            conn.query_row("SELECT value FROM keep", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "original"
        );
        drop(conn);
        let path = dir.path().join("broken.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE activity_samples(keep TEXT); INSERT INTO activity_samples VALUES('original');").unwrap();
        drop(conn);
        assert!(Database::open(path.clone()).is_err());
        let conn = Connection::open(path).unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='activities'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            conn.query_row("SELECT keep FROM activity_samples", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "original"
        );
    }
    #[tokio::test]
    async fn queue_is_bounded_and_closed_worker_reports_failure() {
        let (sender, receiver) = mpsc::channel(1);
        let store = ActivityStore {
            sender,
            path: PathBuf::new(),
            maintenance: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        };
        store.submit(Request::Run(Box::new(|_| {}))).unwrap();
        assert_eq!(
            store.submit(Request::Run(Box::new(|_| {}))),
            Err(StoreError::Busy)
        );
        drop(receiver);
        assert_eq!(
            store.submit(Request::Run(Box::new(|_| {}))),
            Err(StoreError::Closed)
        );
    }
    #[test]
    fn distance_events_and_clocks_commit_together_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("facts.sqlite");
        let mut db = Database::open(path.clone()).unwrap();
        db.create("ride", 1_000).unwrap();
        db.source("ride", "trainer", &serde_json::json!({}))
            .unwrap();
        let mut first = sample(1, "trainer");
        first.distance = Some(MetricValue {
            value: 3.25,
            coverage_ms: 250,
            source_id: "trainer".into(),
            quality: Quality::Estimated,
        });
        let mut data = batch(vec![first.clone()]);
        data.elapsed_ms = 2_000;
        data.active_ms = 1_000;
        data.events.push(StoredEvent {
            sequence: 1,
            elapsed_ms: 1_000,
            payload: serde_json::json!({"version":1,"kind":"gap","reason":"source_loss"}),
        });
        db.append("ride", &data).unwrap();
        drop(db);
        let mut db = Database::open(path).unwrap();
        assert_eq!(db.samples("ride").unwrap(), vec![first]);
        let clocks: (i64, i64, i64) = db
            .connection
            .query_row(
                "SELECT elapsed_ms,active_ms,event_sequence FROM activities WHERE id='ride'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(clocks, (2_000, 1_000, 1));
        let payload: String = db
            .connection
            .query_row("SELECT payload FROM activity_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap()["reason"],
            "source_loss"
        );
        let mut bad = batch(vec![sample(2, "trainer")]);
        bad.events.push(StoredEvent {
            sequence: 3,
            elapsed_ms: 2_000,
            payload: serde_json::json!({"version":1,"kind":"gap"}),
        });
        assert_eq!(db.append("ride", &bad), Err(StoreError::InvalidData));
        assert_eq!(db.samples("ride").unwrap().len(), 1);
    }

    #[test]
    fn full_disk_rolls_back_entire_batch_and_preserves_earlier_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::open(dir.path().join("full.sqlite")).unwrap();
        db.create("ride", 0).unwrap();
        db.source("ride", "trainer", &serde_json::json!({}))
            .unwrap();
        db.append("ride", &batch(vec![sample(1, "trainer")]))
            .unwrap();
        let pages: i64 = db
            .connection
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        db.connection
            .pragma_update(None, "max_page_count", pages)
            .unwrap();
        let data = batch((2..=1_024).map(|seq| sample(seq, "trainer")).collect());
        assert_eq!(db.append("ride", &data), Err(StoreError::Full));
        assert_eq!(db.samples("ride").unwrap(), vec![sample(1, "trainer")]);
        assert_eq!(
            db.connection
                .query_row(
                    "SELECT sample_sequence FROM activities WHERE id='ride'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
    }
}

#[cfg(test)]
mod crash_tests;

#[cfg(test)]
mod start_time_tests;

#[cfg(test)]
mod ack_tests;

pub(crate) mod phone_remote;
