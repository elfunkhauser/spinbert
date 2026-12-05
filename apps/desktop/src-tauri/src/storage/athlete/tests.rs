use super::{
    ActivityStore, Connection, Database, MAX_SETTINGS_BYTES, SettingsDocument, SettingsError,
    StoreError, decode, read_revision,
};
use crate::storage::database::SCHEMAS;
use rusqlite::OpenFlags;
use training_core::workout::{AthleteSettings, AthleteSettingsDraft, Band, Zone, ZoneBand};

fn settings(revision: &str, time: i64, ftp: u32) -> AthleteSettings {
    AthleteSettings::validate(AthleteSettingsDraft {
        revision: revision.into(),
        effective_utc_ms: time,
        ftp_watts: Some(ftp),
        body_weight_kg: Some(75),
        maximum_heart_rate_bpm: Some(190),
        power_zones: vec![Zone {
            id: "z2".into(),
            band: ZoneBand::RelativeBasisPoints(Band {
                lower: 6000,
                upper: 7500,
            }),
        }],
        heart_rate_zones: vec![Zone {
            id: "z2".into(),
            band: ZoneBand::Absolute(Band {
                lower: 130,
                upper: 145,
            }),
        }],
    })
    .unwrap()
}

#[tokio::test]
async fn effective_revisions_are_immutable_idempotent_and_survive_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    assert!(store.athlete_settings_at(100).await.unwrap().is_none());
    let first = settings("r1", 100, 240);
    store.save_athlete_settings(first.clone()).await.unwrap();
    assert!(store.athlete_settings_at(99).await.unwrap().is_none());
    assert_eq!(
        store.athlete_settings_at(100).await.unwrap(),
        Some(first.clone())
    );
    let second = settings("r2", 200, 300);
    store.save_athlete_settings(second.clone()).await.unwrap();
    let tie = settings("r3", 200, 280);
    store.save_athlete_settings(tie.clone()).await.unwrap();
    // A retry of an older revision must not reorder equal-effective-time revisions.
    store.save_athlete_settings(second.clone()).await.unwrap();
    assert_eq!(
        store.athlete_settings_at(199).await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(
        store.athlete_settings_at(200).await.unwrap(),
        Some(tie.clone())
    );
    assert_eq!(
        store.save_athlete_settings(settings("r2", 200, 250)).await,
        Err(StoreError::InvalidData)
    );
    assert_eq!(
        store
            .with_database(|db| read_revision(&db.connection, "r2"))
            .await
            .unwrap(),
        Some(second)
    );
    store
        .save_athlete_settings(settings("future", 400, 320))
        .await
        .unwrap();
    assert_eq!(store.athlete_settings_at(399).await.unwrap(), Some(tie));
    assert_eq!(
        store
            .athlete_settings_at(400)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .ftp_watts,
        Some(320)
    );
    store.close().await.unwrap();
    let store = ActivityStore::open(path).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| read_revision(&db.connection, "r1"))
            .await
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        store
            .athlete_settings_at(200)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r3"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn v2_migration_preserves_activities_and_wheel_settings_without_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v2.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..2] {
        connection.execute_batch(schema).unwrap();
    }
    connection.execute("INSERT INTO activities(id,sport,environment,start_utc_ms,state) VALUES('old','cycling','indoor',100,'completed')",[]).unwrap();
    connection
        .execute("INSERT INTO device_settings VALUES('wheel',2100)", [])
        .unwrap();
    drop(connection);
    let store = ActivityStore::open(path.clone()).await.unwrap();
    assert_eq!(store.rides(0).await.unwrap()[0].id, "old");
    assert_eq!(
        store
            .circumference("wheel".into())
            .await
            .unwrap()
            .unwrap()
            .mm(),
        2100
    );
    assert!(store.athlete_settings_at(i64::MAX).await.unwrap().is_none());
    store.close().await.unwrap();
    let connection = Connection::open(&path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMAS.len() as i64
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM athlete_settings", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn backup_restore_preserves_revision_order_and_retains_pre_restore_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let backup = directory.path().join("backup.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store
        .save_athlete_settings(settings("r1", 100, 240))
        .await
        .unwrap();
    store
        .save_athlete_settings(settings("r2", 100, 250))
        .await
        .unwrap();
    store.backup(backup.clone()).await.unwrap();
    store
        .save_athlete_settings(settings("r3", 200, 300))
        .await
        .unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert_eq!(
        store
            .save_athlete_settings(settings("blocked", 300, 400))
            .await,
        Err(StoreError::Busy)
    );
    assert_eq!(
        store
            .athlete_settings_at(200)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r3"
    );
    let recovery = store.restore(candidate).await.unwrap();
    assert_eq!(
        store.athlete_settings_at(200).await.unwrap(),
        Some(settings("r2", 100, 250))
    );
    assert_eq!(
        store
            .athlete_settings_at(200)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r2"
    );
    assert!(
        store
            .with_database(|db| read_revision(&db.connection, "r3"))
            .await
            .unwrap()
            .is_none()
    );
    let connection =
        Connection::open_with_flags(recovery, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM athlete_settings", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        3
    );
    drop(connection);
    store.close().await.unwrap();
    let store = ActivityStore::open(path).await.unwrap();
    assert_eq!(
        store
            .athlete_settings_at(100)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r2"
    );
    store
        .save_athlete_settings(settings("r4", 100, 260))
        .await
        .unwrap();
    assert_eq!(
        store
            .athlete_settings_at(100)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r4"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn invalid_backup_settings_never_replace_live_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path).await.unwrap();
    let valid = settings("r1", 100, 240);
    store.save_athlete_settings(valid.clone()).await.unwrap();
    for alteration in [
        "UPDATE athlete_settings SET document=json_set(document,'$.bodyWeightKg',29)",
        "UPDATE athlete_settings SET document=json_set(document,'$.bodyWeightKg',251)",
        "UPDATE athlete_settings SET document=json_set(document,'$.ftpWatts',0)",
        "UPDATE athlete_settings SET document=json_set(document,'$.version',2)",
        "UPDATE athlete_settings SET document=json_set(document,'$.unexpected',true)",
        "UPDATE athlete_settings SET effective_utc_ms=101",
        "UPDATE athlete_settings SET revision='different'",
    ] {
        let backup = directory.path().join("invalid.sqlite");
        store.backup(backup.clone()).await.unwrap();
        let connection = Connection::open(&backup).unwrap();
        connection.execute_batch(alteration).unwrap();
        drop(connection);
        assert!(store.prepare_restore(backup).await.is_err(), "{alteration}");
        assert_eq!(
            store.athlete_settings_at(100).await.unwrap(),
            Some(valid.clone())
        );
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn an_old_backup_migrates_to_empty_settings_instead_of_retaining_live_values() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path).await.unwrap();
    for version in [1, 2] {
        store
            .save_athlete_settings(settings(&format!("current-{version}"), 100, 240))
            .await
            .unwrap();
        let old = directory.path().join(format!("v{version}.sqlite"));
        let connection = Connection::open(&old).unwrap();
        for schema in &SCHEMAS[..version as usize] {
            connection.execute_batch(schema).unwrap();
        }
        drop(connection);
        let candidate = store.prepare_restore(old).await.unwrap();
        store.restore(candidate).await.unwrap();
        assert!(store.athlete_settings_at(i64::MAX).await.unwrap().is_none());
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_cancelled_save_keeps_maintenance_admission_until_the_writer_finishes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path).await.unwrap();
    let release = store.hold_writer().await;
    let mut save = Box::pin(store.save_athlete_settings(settings("r1", 100, 240)));
    assert!(futures::poll!(save.as_mut()).is_pending());
    drop(save);
    assert_eq!(
        store.save_athlete_settings(settings("r2", 200, 300)).await,
        Err(StoreError::Busy)
    );
    release.send(()).unwrap();
    // This queued read acknowledges that the earlier single-writer operation completed.
    assert_eq!(
        store
            .athlete_settings_at(100)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r1"
    );
    store
        .save_athlete_settings(settings("r2", 200, 300))
        .await
        .unwrap();
    store.close().await.unwrap();
}

#[test]
fn codec_preserves_integer_precision_and_rejects_unknown_or_invalid_wire_values() {
    let original = settings("r1", i64::MAX, 240);
    let document = SettingsDocument::from(&original);
    let json = serde_json::to_string(&document).unwrap();
    // Existing saved documents and backups have no body-weight field.
    let mut legacy = serde_json::to_value(&document).unwrap();
    legacy.as_object_mut().unwrap().remove("bodyWeightKg");
    assert_eq!(
        SettingsDocument::decode_json(&legacy.to_string())
            .unwrap()
            .snapshot()
            .body_weight_kg,
        None
    );
    assert!(json.contains("\"effectiveUtcMs\":\"9223372036854775807\""));
    assert_eq!(
        serde_json::from_str::<SettingsDocument>(&json)
            .unwrap()
            .into_core()
            .unwrap(),
        original
    );
    let mut d = document.clone();
    d.version = 2;
    assert_eq!(d.into_core(), Err(SettingsError::UnsupportedVersion));
    for invalid in ["0100", "+100", "9223372036854775808", ""] {
        let mut d = document.clone();
        d.effective_utc_ms = invalid.into();
        assert_eq!(d.into_core(), Err(SettingsError::InvalidTimestamp));
    }
    for change in [
        serde_json::json!({"ftpWatts":183.5}),
        serde_json::json!({"bodyWeightKg":75.5}),
        serde_json::json!({"unknown":1}),
    ] {
        let mut value = serde_json::to_value(&document).unwrap();
        for (key, value_to_set) in change.as_object().unwrap() {
            value[key] = value_to_set.clone();
        }
        assert!(serde_json::from_value::<SettingsDocument>(value).is_err());
    }
    assert_eq!(
        decode("wrong".into(), i64::MAX, json).unwrap_err(),
        StoreError::InvalidData
    );
}

#[test]
fn failed_v3_migration_rolls_back_and_retains_v2_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("broken.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..2] {
        connection.execute_batch(schema).unwrap();
    }
    connection.execute_batch("CREATE TABLE athlete_settings(keep TEXT); INSERT INTO athlete_settings VALUES('original')").unwrap();
    drop(connection);
    assert!(Database::open(path.clone()).is_err());
    let connection = Connection::open(path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        connection
            .query_row("SELECT keep FROM athlete_settings", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "original"
    );
}

#[test]
fn untrusted_settings_json_is_bounded_before_decode_and_nested_unknown_fields_fail() {
    assert_eq!(
        SettingsDocument::decode_json(&"x".repeat(MAX_SETTINGS_BYTES + 1)),
        Err(SettingsError::TooLarge)
    );
    let document = SettingsDocument::from(&settings("r1", 100, 240));
    let mut value = serde_json::to_value(document).unwrap();
    value["powerZones"][0]["band"]["unknown"] = serde_json::json!(true);
    assert_eq!(
        SettingsDocument::decode_json(&value.to_string()),
        Err(SettingsError::MalformedDocument)
    );
    value["powerZones"][0]["band"] = serde_json::json!({"kind":"absolute","lower":0,"upper":100});
    assert!(SettingsDocument::decode_json(&value.to_string()).is_ok());
}

#[tokio::test]
async fn failed_insert_preserves_saved_settings_and_allows_deliberate_retry() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store
        .save_athlete_settings(settings("r1", 100, 240))
        .await
        .unwrap();
    let connection = Connection::open(path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_settings BEFORE INSERT ON athlete_settings BEGIN SELECT RAISE(ABORT,'test failure'); END").unwrap();
    assert!(
        store
            .save_athlete_settings(settings("r2", 200, 300))
            .await
            .is_err()
    );
    assert_eq!(
        store
            .athlete_settings_at(200)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r1"
    );
    connection
        .execute_batch("DROP TRIGGER reject_settings")
        .unwrap();
    drop(connection);
    store
        .save_athlete_settings(settings("r2", 200, 300))
        .await
        .unwrap();
    assert_eq!(
        store
            .athlete_settings_at(200)
            .await
            .unwrap()
            .unwrap()
            .snapshot()
            .revision,
        "r2"
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_late_restore_copy_failure_rolls_back_settings_and_activity_deletion_together() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store
        .save_athlete_settings(settings("backup", 100, 240))
        .await
        .unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let current = settings("current", 200, 300);
    store.save_athlete_settings(current.clone()).await.unwrap();
    store.create("live-ride".into(), 1000).await.unwrap();
    store.recover().await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let connection = Connection::open(path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_restored_settings BEFORE INSERT ON athlete_settings WHEN NEW.revision='backup' BEGIN SELECT RAISE(ABORT,'restore test failure'); END").unwrap();
    assert!(store.restore(candidate).await.is_err());
    assert_eq!(store.athlete_settings_at(200).await.unwrap(), Some(current));
    assert_eq!(store.rides(0).await.unwrap()[0].id, "live-ride");
    connection
        .execute_batch("DROP TRIGGER reject_restored_settings")
        .unwrap();
    drop(connection);
    store.close().await.unwrap();
}

#[test]
fn maximum_legal_zone_ids_fit_the_native_document_budget_even_when_escaped() {
    let mut draft = settings("r1", i64::MIN, 2000).snapshot().clone();
    draft.revision = format!("r{}", "\0".repeat(127));
    let zones = |heart_rate| {
        (0..32)
            .map(|i| {
                let prefix = format!("z{i}");
                let prefix_length = prefix.len();
                Zone {
                    id: format!("{prefix}{}", "\0".repeat(128 - prefix_length)),
                    band: ZoneBand::Absolute(Band {
                        lower: if heart_rate { 1 } else { 0 },
                        upper: if heart_rate { 1 } else { 0 },
                    }),
                }
            })
            .collect()
    };
    draft.power_zones = zones(false);
    draft.heart_rate_zones = zones(true);
    let original = AthleteSettings::validate(draft).unwrap();
    let json = serde_json::to_string(&SettingsDocument::from(&original)).unwrap();
    assert!(json.len() <= MAX_SETTINGS_BYTES);
    assert_eq!(SettingsDocument::decode_json(&json).unwrap(), original);
}
