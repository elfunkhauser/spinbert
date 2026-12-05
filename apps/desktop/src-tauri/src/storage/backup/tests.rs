use super::{
    ActivityStore, Connection, Database, Duration, OpenFlags, PathBuf, RESTORE_TABLES, SCHEMAS,
    StoreError, copy_snapshot, schema, validate_restore,
};
use crate::storage::{
    SampleBatch, StoredEvent, dashboard_sections::DashboardSection,
    dashboard_tiles::DashboardMetric,
};
use training_core::{recording::RecordingState, revolutions::WheelCircumference};

#[test]
fn restore_replaces_every_table_except_installation_specific_settings() {
    let connection = Connection::open_in_memory().unwrap();
    for migration in SCHEMAS {
        connection.execute_batch(migration).unwrap();
    }
    let tables = schema(&connection)
        .unwrap()
        .into_iter()
        .filter(|(kind, name, _)| kind == "table" && !name.starts_with("sqlite_"))
        .map(|(_, name, _)| name)
        .collect::<Vec<_>>();
    let mut restore_tables = RESTORE_TABLES.to_vec();
    restore_tables.extend(["phone_remote", "metric_sources"]);
    restore_tables.sort_unstable();
    assert_eq!(tables, restore_tables);
}

#[tokio::test]
async fn wal_snapshot_restore_migration_and_busy_writer_are_consistent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    assert!(matches!(
        ActivityStore::open(path.clone()).await,
        Err(StoreError::Busy)
    ));
    store.create("snapshot".into(), 1000).await.unwrap();
    store
        .save_hidden_dashboard_sections(&[DashboardSection::LiveMetrics])
        .await
        .unwrap();
    use DashboardMetric::{Cadence, Distance, HeartRate};
    store
        .save_dashboard_tiles(vec![Distance, Cadence])
        .await
        .unwrap();
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    store.save_hidden_dashboard_sections(&[]).await.unwrap();
    store.save_dashboard_tiles(vec![HeartRate]).await.unwrap();
    store.create("later".into(), 2000).await.unwrap();
    store.recover().await.unwrap();
    let mut local_choices = super::super::device_settings::MetricSources::default();
    local_choices[training_core::sources::Metric::Power as usize] =
        Some(training_core::sources::SourceId {
            device_id: "pedals".into(),
            channel: training_core::sources::Channel::CyclingPower,
        });
    store
        .save_metric_sources(local_choices.clone())
        .await
        .unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert_eq!(candidate.recovered, 1);
    let recovery = store.restore(candidate).await.unwrap();
    let rides = store.rides(0).await.unwrap();
    assert_eq!(rides.len(), 1);
    assert_eq!(rides[0].id, "snapshot");
    assert_eq!(rides[0].state, "interrupted");
    assert_eq!(
        store.hidden_dashboard_sections().await.unwrap(),
        [DashboardSection::LiveMetrics]
    );
    assert_eq!(store.dashboard_tiles().await.unwrap(), [Distance, Cadence]);
    let preserved =
        Connection::open_with_flags(recovery, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        preserved
            .query_row("SELECT count(*) FROM activities", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    let old = dir.path().join("v1.sqlite");
    let old_connection = Connection::open(&old).unwrap();
    old_connection
        .execute_batch(include_str!("../migrations/001_activity-schema.sql"))
        .unwrap();
    old_connection.execute("INSERT INTO activities(id,sport,environment,start_utc_ms,state) VALUES('v1','cycling','indoor',10,'completed')", []).unwrap();
    drop(old_connection);
    let candidate = store.prepare_restore(old).await.unwrap();
    store.restore(candidate).await.unwrap();
    assert_eq!(store.rides(0).await.unwrap()[0].id, "v1");
    assert_eq!(store.metric_sources().await.unwrap(), local_choices);
    assert!(store.hidden_dashboard_sections().await.unwrap().is_empty());
    assert!(store.dashboard_tiles().await.unwrap().is_empty());
    assert!(store.backup(path.clone()).await.is_err());
    store.close().await.unwrap();
    let reopened = ActivityStore::open(path).await.unwrap();
    assert_eq!(reopened.rides(0).await.unwrap()[0].id, "v1");
    reopened.close().await.unwrap();
}

#[tokio::test]
async fn backup_preserves_the_previous_file_when_a_ride_exceeds_the_restore_limit() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    let backup = dir.path().join("ride-backup.sqlite");
    store.create("ride".into(), 1).await.unwrap();
    store.backup(backup.clone()).await.unwrap();
    let previous = std::fs::read(&backup).unwrap();

    store
        .run(|db| {
            db.connection.execute_batch(
                "WITH RECURSIVE fragments(n) AS (
                VALUES(1) UNION ALL SELECT n + 1 FROM fragments WHERE n < 100001
             )
             INSERT INTO activity_samples(activity_id,sequence,start_ms,end_ms,metadata)
             SELECT 'ride',n,n-1,n,'[null,null,null,null,null]' FROM fragments;
             UPDATE activities SET sample_sequence=100001,elapsed_ms=100001,active_ms=100001
             WHERE id='ride';",
            )?;
            Ok(())
        })
        .await
        .unwrap();

    assert_eq!(
        store.backup(backup.clone()).await,
        Err(StoreError::Transfer(
            "This backup exceeds the per-activity validation limit."
        ))
    );
    assert_eq!(std::fs::read(&backup).unwrap(), previous);
    assert_eq!(store.prepare_restore(backup).await.unwrap().recovered, 1);
    store.close().await.unwrap();
}

#[test]
fn restore_rejects_excess_activities_before_migrating() {
    let dir = tempfile::tempdir().unwrap();
    let staged = dir.path().join("v1.sqlite");
    let connection = Connection::open(&staged).unwrap();
    connection.execute_batch(SCHEMAS[0]).unwrap();
    connection
        .execute_batch(
            "WITH RECURSIVE rides(n) AS (
                VALUES(1) UNION ALL SELECT n + 1 FROM rides WHERE n < 100001
             )
             INSERT INTO activities(id,sport,environment,start_utc_ms,state)
             SELECT CAST(n AS TEXT),'cycling','indoor',1,'recording' FROM rides;",
        )
        .unwrap();
    drop(connection);

    assert_eq!(
        validate_restore(staged.clone(), |error| error),
        Err(StoreError::InvalidData)
    );
    let connection = Connection::open(&staged).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    drop(connection);
    let mut db = Database::open(staged).unwrap();
    assert_eq!(db.recover(), Err(StoreError::InvalidData));
}

#[test]
fn restore_rejects_an_oversized_row_even_if_recovery_would_shrink_it() {
    let dir = tempfile::tempdir().unwrap();
    let staged = dir.path().join("oversized.sqlite");
    let connection = Connection::open(&staged).unwrap();
    for migration in SCHEMAS {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute(
            "INSERT INTO activities(id,sport,environment,start_utc_ms,state,interruption_reason)
             VALUES('ride','cycling','indoor',1,'recording',CAST(zeroblob(5242880) AS TEXT))",
            [],
        )
        .unwrap();
    drop(connection);

    assert!(validate_restore(staged, |error| error).is_err());
}

#[tokio::test]
async fn invalid_inputs_and_live_aliases_leave_original_data_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.create("original".into(), 1).await.unwrap();
    store.recover().await.unwrap();
    for alteration in [
        "PRAGMA user_version=99",
        "CREATE TRIGGER injected AFTER DELETE ON activities BEGIN SELECT 1; END",
        "UPDATE activities SET sample_sequence=1",
        "INSERT INTO hidden_dashboard_sections VALUES ('unknown')",
        "INSERT INTO dashboard_tiles VALUES (0, 'unknown')",
        "INSERT INTO dashboard_tiles VALUES (1, 'speed')",
        "INSERT INTO metric_sources VALUES (0, '', 0)",
    ] {
        let backup = dir.path().join("invalid.sqlite");
        store.backup(backup.clone()).await.unwrap();
        let conn = Connection::open(&backup).unwrap();
        conn.execute_batch(alteration).unwrap();
        drop(conn);
        let result = store.prepare_restore(backup).await;
        assert!(result.is_err(), "{alteration}");
        if alteration.starts_with("INSERT") {
            // Readable SQLite with invalid contents is not reported as an unreadable file.
            assert!(
                !matches!(result, Err(StoreError::Transfer(message)) if message.contains("not a readable SQLite")),
                "{alteration}"
            );
        }
        assert_eq!(store.rides(0).await.unwrap()[0].id, "original");
    }
    let corrupt = dir.path().join("corrupt.sqlite");
    std::fs::write(&corrupt, b"not a database").unwrap();
    assert!(matches!(
        store.prepare_restore(corrupt).await,
        Err(StoreError::Transfer(
            "This file is not a readable SQLite backup. Choose another backup to restore."
        ))
    ));
    assert_eq!(
        store.backup(dir.path().join("missing/backup.sqlite")).await,
        Err(StoreError::Transfer(
            "Could not create a backup file in that folder."
        ))
    );
    let alias = dir.path().join("alias.sqlite");
    std::fs::hard_link(&path, &alias).unwrap();
    let message = "Choose a separate backup file outside the live database files.";
    assert_eq!(
        store.backup(alias.clone()).await,
        Err(StoreError::Transfer(message))
    );
    assert!(matches!(
        store.prepare_restore(alias).await,
        Err(StoreError::Transfer(actual)) if actual == message
    ));
    let backup = dir.path().join("with-wal.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let previous = std::fs::read(&backup).unwrap();
    std::fs::write(dir.path().join("with-wal.sqlite-wal"), b"pending").unwrap();
    assert!(store.backup(backup.clone()).await.is_err());
    assert_eq!(std::fs::read(&backup).unwrap(), previous);
    assert!(store.prepare_restore(backup).await.is_err());
    assert_eq!(store.rides(0).await.unwrap()[0].id, "original");
    store.close().await.unwrap();
}

#[tokio::test]
async fn failed_replacement_rolls_back_and_retains_recovery_image() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let backup = dir.path().join("empty.sqlite");
    store.backup(backup.clone()).await.unwrap();
    store.create("original".into(), 1).await.unwrap();
    store.recover().await.unwrap();
    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_restore BEFORE DELETE ON activities BEGIN SELECT RAISE(ABORT,'injected restore failure'); END").unwrap();
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert!(store.restore(candidate).await.is_err());
    assert_eq!(store.rides(0).await.unwrap()[0].id, "original");
    let recovery = std::fs::read_dir(dir.path().join("restore-recovery"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("activities-before-restore-")
        })
        .unwrap();
    let preserved = Connection::open(recovery).unwrap();
    assert_eq!(
        preserved
            .query_row("SELECT id FROM activities", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "original"
    );
    drop(preserved);
    observer.execute_batch("DROP TRIGGER fail_restore").unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let newest = store.restore(candidate).await.unwrap();
    assert!(store.rides(0).await.unwrap().is_empty());
    let copies = std::fs::read_dir(dir.path().join("restore-recovery"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("activities-before-restore-")
        })
        .collect::<Vec<_>>();
    assert_eq!(copies, vec![newest]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn opening_moves_legacy_recovery_copies_into_recovery_directory() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("activities-before-restore-old.sqlite");
    std::fs::write(&legacy, b"copy").unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    assert!(!legacy.exists());
    assert_eq!(
        std::fs::read(
            dir.path()
                .join("restore-recovery/activities-before-restore-old.sqlite")
        )
        .unwrap(),
        b"copy"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn pinned_snapshot_does_not_block_writer_and_maintenance_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    store.create("snapshot".into(), 1).await.unwrap();
    let snapshot = store.run(|db| db.snapshot()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), store.create("later".into(), 2))
        .await
        .unwrap()
        .unwrap();
    let backup = dir.path().join("pinned.sqlite");
    copy_snapshot(&snapshot, &backup).unwrap();
    drop(snapshot);
    let conn = Connection::open(&backup).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM activities", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let candidate = store.prepare_restore(backup.clone()).await.unwrap();
    assert!(matches!(
        store.prepare_restore(backup).await,
        Err(StoreError::Busy)
    ));
    assert_eq!(
        store.backup(dir.path().join("busy.sqlite")).await,
        Err(StoreError::Busy)
    );
    // The storage worker independently protects active rows, even without the actor.
    assert!(store.restore(candidate).await.is_err());
    store.close().await.unwrap();
}

#[tokio::test]
async fn pinned_backup_reads_original_data_after_restore_replaces_the_live_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    let empty = dir.path().join("empty.sqlite");
    store.backup(empty.clone()).await.unwrap();
    store.create("original".into(), 1).await.unwrap();
    store.recover().await.unwrap();

    let snapshot = store.run(|db| db.snapshot()).await.unwrap();
    let candidate = store.prepare_restore(empty).await.unwrap();
    store.restore(candidate).await.unwrap();
    assert!(store.rides(0).await.unwrap().is_empty());

    let backup = dir.path().join("pinned.sqlite");
    copy_snapshot(&snapshot, &backup).unwrap();
    drop(snapshot);
    let connection = Connection::open(backup).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT id FROM activities", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "original"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn supported_events_and_device_settings_survive_backup_restore() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.create("ride".into(), 1).await.unwrap();
    store
        .append(
            "ride".into(),
            SampleBatch {
                start_utc_ms: None,
                samples: vec![],
                events: vec![
                    StoredEvent {
                        sequence: 1,
                        elapsed_ms: 0,
                        payload: serde_json::json!({"version":1,"kind":"gap"}),
                    },
                    StoredEvent {
                        sequence: 2,
                        elapsed_ms: 0,
                        payload: serde_json::json!({"version":1,"kind":"clock"}),
                    },
                ],
                elapsed_ms: 0,
                active_ms: 0,
                state: RecordingState::Completed,
                end_utc_ms: Some(2),
            },
        )
        .await
        .unwrap();
    store
        .set_circumference(
            "sensor".into(),
            Some(WheelCircumference::from_mm(2100).unwrap()),
        )
        .await
        .unwrap();
    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    store.restore(candidate).await.unwrap();
    let conn = Connection::open(path).unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM activity_events WHERE activity_id='ride'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        conn.query_row(
            "SELECT wheel_circumference_mm FROM device_settings WHERE device_id='sensor'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2100
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn restore_crash_child_fixture() {
    use std::io::{Read, Write};
    let Ok(path) = std::env::var("SPINBERT_RESTORE_CRASH_PATH") else {
        return;
    };
    let path = PathBuf::from(path);
    let source = ActivityStore::open(path.with_extension("source.sqlite"))
        .await
        .unwrap();
    let backup = path.with_extension("backup.sqlite");
    source.backup(backup.clone()).await.unwrap();
    let candidate = source.prepare_restore(backup).await.unwrap();
    let mut db = Database::open(path).unwrap();
    db.create("original", 1).unwrap();
    db.recover().unwrap();
    db.connection
        .update_hook(Some(|action, _: &str, table: &str, _| {
            if action == rusqlite::hooks::Action::SQLITE_DELETE && table == "activities" {
                println!("PRIVATE_RESTORE_CRASH_READY");
                std::io::stdout().flush().unwrap();
                let _ = std::io::stdin().read_exact(&mut [0]);
            }
        }))
        .unwrap();
    db.restore(candidate).unwrap();
    panic!("parent should kill fixture before commit");
}

#[tokio::test]
async fn killed_restore_rolls_back_original_and_releases_writer_lease() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crash.sqlite");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "storage::backup::tests::restore_crash_child_fixture",
            "--nocapture",
        ])
        .env("SPINBERT_RESTORE_CRASH_PATH", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut ready = false;
    for _ in 0..20 {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        if line.contains("PRIVATE_RESTORE_CRASH_READY") {
            ready = true;
            break;
        }
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready, "fixture failed before replacement");
    let store = ActivityStore::open(path).await.unwrap();
    assert_eq!(store.rides(0).await.unwrap()[0].id, "original");
    let recovery = std::fs::read_dir(dir.path().join("restore-recovery"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("activities-before-restore-")
        })
        .unwrap();
    let conn = Connection::open(recovery).unwrap();
    assert_eq!(
        conn.query_row("SELECT id FROM activities", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "original"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn disk_full_during_replacement_preserves_original() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.sqlite");
    let source = ActivityStore::open(input.clone()).await.unwrap();
    let conn = Connection::open(&input).unwrap();
    conn.execute_batch("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<2000) INSERT INTO activities(id,sport,environment,start_utc_ms,state) SELECT 'incoming-'||x,'cycling','indoor',x,'completed' FROM n;").unwrap();
    drop(conn);
    let backup = dir.path().join("backup.sqlite");
    source.backup(backup.clone()).await.unwrap();
    let candidate = source.prepare_restore(backup).await.unwrap();
    let mut db = Database::open(dir.path().join("live.sqlite")).unwrap();
    db.create("original", 1).unwrap();
    db.recover().unwrap();
    let pages: i64 = db
        .connection
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap();
    db.connection
        .pragma_update(None, "max_page_count", pages)
        .unwrap();
    assert_eq!(db.restore(candidate), Err(StoreError::Full));
    assert_eq!(db.rides(0).unwrap()[0].id, "original");
    source.close().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn special_files_are_rejected_before_open() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    let pipe = dir.path().join("input.sqlite");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let alias = dir.path().join("alias.sqlite");
    std::os::unix::fs::symlink(&pipe, &alias).unwrap();
    for invalid in [pipe, alias] {
        assert!(matches!(
            store.prepare_restore(invalid).await,
            Err(StoreError::Transfer(
                "Choose a regular SQLite backup file to restore."
            ))
        ));
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn unknown_timer_action_is_rejected_on_write_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(dir.path().join("live.sqlite"))
        .await
        .unwrap();
    store.create("ride".into(), 1).await.unwrap();
    let mut batch = SampleBatch {
        start_utc_ms: None,
        samples: vec![],
        events: vec![StoredEvent {
            sequence: 1,
            elapsed_ms: 0,
            payload: serde_json::json!({"version":1,"kind":"timer","action":"Foo"}),
        }],
        elapsed_ms: 0,
        active_ms: 0,
        state: RecordingState::Completed,
        end_utc_ms: Some(2),
    };
    assert!(matches!(
        store.append("ride".into(), batch.clone()).await,
        Err(StoreError::InvalidData)
    ));
    batch.events[0].payload["action"] = "Started".into();
    store.append("ride".into(), batch).await.unwrap();

    let backup = dir.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let connection = Connection::open(&backup).unwrap();
    connection
        .execute(
            "UPDATE activity_events SET payload=json_set(payload,'$.action','Foo')",
            [],
        )
        .unwrap();
    drop(connection);
    assert!(matches!(
        store.prepare_restore(backup).await,
        Err(StoreError::InvalidData)
    ));
    store.close().await.unwrap();
}
