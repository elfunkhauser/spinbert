use super::{ActivityStore, Connection, Database, StoreError, WorkoutListing};
use crate::storage::database::SCHEMAS;
use training_core::workout::*;

fn workout(id: &str, watts: u32) -> Workout {
    Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: id.into(),
            name: format!("Original {id}"),
            sport: Sport::Cycling,
        },
        nodes: vec![NodeDraft::Step(Step {
            label: "Original interval".into(),
            notes: "Independently authored".into(),
            ..crate::test_support::watts_step("stable-step", watts)
        })],
    })
    .unwrap()
}
#[tokio::test]
async fn immutable_revisions_reopen_and_page_without_reordering_idempotent_retries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    assert!(store.workout_revisions(0).await.unwrap().is_empty());
    assert!(
        store
            .workout_revision("absent".into())
            .await
            .unwrap()
            .is_none()
    );
    for index in 0..21 {
        store
            .save_workout(workout(&format!("r{index}"), 100 + index), None)
            .await
            .unwrap();
    }
    let original = workout("r0", 100);
    store.save_workout(original.clone(), None).await.unwrap();
    assert_eq!(
        store.save_workout(workout("r0", 200), None).await,
        Err(StoreError::InvalidData)
    );
    assert_eq!(
        store.workout_revision("r0".into()).await.unwrap(),
        Some(original.clone())
    );
    let page = store.workout_revisions(0).await.unwrap();
    assert_eq!(page.len(), 20);
    assert_eq!(
        page[0],
        WorkoutListing {
            id: "r20".into(),
            name: "Original r20".into()
        }
    );
    assert_eq!(page[19].id, "r1");
    assert_eq!(
        store.workout_revisions(20).await.unwrap(),
        vec![WorkoutListing {
            id: "r0".into(),
            name: "Original r0".into()
        }]
    );
    assert!(store.workout_revisions(u32::MAX).await.unwrap().is_empty());
    store.close().await.unwrap();
    let reopened = ActivityStore::open(path).await.unwrap();
    assert_eq!(
        reopened.workout_revision("r0".into()).await.unwrap(),
        Some(original)
    );
    assert_eq!(
        reopened
            .workout_revision("r20".into())
            .await
            .unwrap()
            .unwrap()
            .steps()[0]
            .id,
        "stable-step"
    );
    reopened.close().await.unwrap();
}
#[tokio::test]
async fn v8_workout_can_be_deleted_and_resaving_the_revision_keeps_it_hidden() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v8.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..8] {
        connection.execute_batch(schema).unwrap();
    }
    let original = workout("original", 150);
    super::save_revision(&connection, &original).unwrap();
    drop(connection);

    let store = ActivityStore::open(path.clone()).await.unwrap();
    assert_eq!(store.workout_revisions(0).await.unwrap()[0].id, "original");
    store.delete_workout("original".into(), 100).await.unwrap();
    store.delete_workout("original".into(), 200).await.unwrap();
    assert!(store.workout_revisions(0).await.unwrap().is_empty());

    store.save_workout(original.clone(), None).await.unwrap();
    assert!(store.workout_revisions(0).await.unwrap().is_empty());
    assert_eq!(
        store.workout_revision("original".into()).await.unwrap(),
        Some(original)
    );
    store.close().await.unwrap();
    let connection = Connection::open(path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMAS.len() as i64
    );
}
#[tokio::test]
async fn all_older_schemas_migrate_and_restore_without_inventing_workouts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path).await.unwrap();
    for version in 1..=3 {
        let old = directory.path().join(format!("v{version}.sqlite"));
        let connection = Connection::open(&old).unwrap();
        for schema in &SCHEMAS[..version as usize] {
            connection.execute_batch(schema).unwrap();
        }
        if version >= 2 {
            connection
                .execute("INSERT INTO device_settings VALUES('wheel',2100)", [])
                .unwrap();
        }
        if version >= 3 {
            connection.execute("INSERT INTO athlete_settings(revision,effective_utc_ms,document) VALUES('athlete',100,?1)",[r#"{"version":1,"revision":"athlete","effectiveUtcMs":"100","ftpWatts":240,"maximumHeartRateBpm":null,"powerZones":[],"heartRateZones":[]}"#]).unwrap();
        }
        connection.execute("INSERT INTO activities(id,sport,environment,start_utc_ms,state) VALUES('old','cycling','indoor',100,'completed')",[]).unwrap();
        drop(connection);
        let backup = directory.path().join(format!("backup-v{version}.sqlite"));
        std::fs::copy(&old, &backup).unwrap();
        let migrated = ActivityStore::open(old).await.unwrap();
        assert!(migrated.workout_revisions(0).await.unwrap().is_empty());
        assert_eq!(migrated.rides(0).await.unwrap()[0].id, "old");
        if version >= 2 {
            assert_eq!(
                migrated
                    .circumference("wheel".into())
                    .await
                    .unwrap()
                    .unwrap()
                    .mm(),
                2100
            );
        }
        if version >= 3 {
            assert_eq!(
                migrated
                    .athlete_settings_at(100)
                    .await
                    .unwrap()
                    .unwrap()
                    .snapshot()
                    .ftp_watts,
                Some(240)
            );
        }
        migrated.close().await.unwrap();
        store
            .save_workout(workout(&format!("current-{version}"), 150), None)
            .await
            .unwrap();
        let candidate = store.prepare_restore(backup).await.unwrap();
        store.restore(candidate).await.unwrap();
        assert!(store.workout_revisions(0).await.unwrap().is_empty());
        assert_eq!(store.rides(0).await.unwrap()[0].id, "old");
    }
    store.close().await.unwrap();
}
#[tokio::test]
async fn backup_restore_keeps_exact_workouts_and_retains_the_previous_library_for_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path).await.unwrap();
    let first = crate::workout_zwo::decode(
        br#"<workout_file><name>Training</name><sportType>bike</sportType><workout><FreeRide Duration="60"><textevent timeoffset="1.25" message="Relax shoulders"/></FreeRide></workout></workout_file>"#,
        "r1".into(),
    ).unwrap().workout;
    assert_eq!(
        first.steps()[0].cues,
        [Cue {
            timing: CueTiming::AtMs(1250),
            text: "Relax shoulders".into()
        }]
    );
    store.save_workout(first.clone(), None).await.unwrap();
    let deleted = workout("deleted", 180);
    store.save_workout(deleted.clone(), None).await.unwrap();
    store.delete_workout("deleted".into(), 100).await.unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    store.delete_workout("r1".into(), 200).await.unwrap();
    let second = workout("r2", 200);
    store.save_workout(second.clone(), None).await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    assert_eq!(
        store.save_workout(workout("blocked", 100), None).await,
        Err(StoreError::Busy)
    );
    let recovery = store.restore(candidate).await.unwrap();
    assert_eq!(
        store.workout_revision("r1".into()).await.unwrap(),
        Some(first)
    );
    assert!(store.workout_revision("r2".into()).await.unwrap().is_none());
    assert_eq!(
        store.workout_revision("deleted".into()).await.unwrap(),
        Some(deleted)
    );
    let visible = store.workout_revisions(0).await.unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, "r1");
    let previous = ActivityStore::open(recovery).await.unwrap();
    assert_eq!(
        previous.workout_revision("r2".into()).await.unwrap(),
        Some(second)
    );
    previous.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn malformed_backup_revisions_never_replace_the_current_library() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    let original = workout("r1", 150);
    store.save_workout(original.clone(), None).await.unwrap();
    for (index,sql) in [
        "UPDATE workout_revisions SET id='different'",
        "UPDATE workout_revisions SET document=json_set(document,'$.header.version',2)",
        "UPDATE workout_revisions SET document=json_set(document,'$.extra',true)",
        "UPDATE workout_revisions SET document=json_set(document,'$.nodes[0].step.prescription.constant.end.time_ms',0)",
    ].iter().enumerate() {
        let backup=directory.path().join(format!("bad{index}.sqlite"));store.backup(backup.clone()).await.unwrap();
        let connection=Connection::open(&backup).unwrap();connection.execute_batch(sql).unwrap();drop(connection);
        assert!(store.prepare_restore(backup).await.is_err());
        assert_eq!(store.workout_revision("r1".into()).await.unwrap(),Some(original.clone()));
    }
    store.close().await.unwrap();
}
#[tokio::test]
async fn cancelled_save_retains_maintenance_admission_until_the_writer_finishes() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    assert_eq!(store.workout_revision("x".repeat(129)).await.unwrap(), None);
    let release = store.hold_writer().await;
    let mut save = Box::pin(store.save_workout(workout("queued", 150), None));
    assert!(futures::poll!(save.as_mut()).is_pending());
    drop(save);
    assert_eq!(
        store
            .prepare_restore(directory.path().join("unused.sqlite"))
            .await
            .err(),
        Some(StoreError::Busy)
    );
    release.send(()).unwrap();
    assert_eq!(
        store.workout_revision("queued".into()).await.unwrap(),
        Some(workout("queued", 150))
    );
    store
        .save_workout(workout("next", 200), None)
        .await
        .unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn replace_rolls_back_the_tombstone_when_the_new_revision_fails_to_insert() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.save_workout(workout("r1", 150), None).await.unwrap();
    let connection = Connection::open(path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_workout BEFORE INSERT ON workout_revisions BEGIN SELECT RAISE(ABORT,'synthetic failure'); END").unwrap();
    let edited = workout("r2", 200);
    assert!(
        store
            .save_workout(edited.clone(), Some("r1".into()))
            .await
            .is_err()
    );
    assert!(store.workout_revision("r2".into()).await.unwrap().is_none());
    assert_eq!(
        store.workout_revisions(0).await.unwrap(),
        [WorkoutListing {
            id: "r1".into(),
            name: "Original r1".into()
        }]
    );
    connection
        .execute_batch("DROP TRIGGER reject_workout")
        .unwrap();
    store.save_workout(edited, Some("r1".into())).await.unwrap();
    assert_eq!(
        store.workout_revisions(0).await.unwrap(),
        [WorkoutListing {
            id: "r2".into(),
            name: "Original r2".into()
        }]
    );
    assert_eq!(
        connection
            .query_row("SELECT workout_id FROM deleted_workouts", [], |row| row
                .get::<_, String>(
                0
            ))
            .unwrap(),
        "r1"
    );
    store.close().await.unwrap();
}
#[test]
fn failed_v3_migration_rolls_back_without_changing_existing_workout_named_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("broken.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..3] {
        connection.execute_batch(schema).unwrap();
    }
    connection.execute_batch("CREATE TABLE workout_revisions(keep TEXT); INSERT INTO workout_revisions VALUES('original')").unwrap();
    drop(connection);
    assert!(Database::open(path.clone()).is_err());
    let connection = Connection::open(path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    assert_eq!(
        connection
            .query_row("SELECT keep FROM workout_revisions", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "original"
    );
}
#[tokio::test]
async fn restore_failure_after_deletion_rolls_back_all_workout_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store
        .save_workout(workout("backup", 150), None)
        .await
        .unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    store
        .save_workout(workout("current", 200), None)
        .await
        .unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let connection = Connection::open(path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_restored_workout BEFORE INSERT ON workout_revisions WHEN NEW.id='backup' BEGIN SELECT RAISE(ABORT,'restore test failure'); END").unwrap();
    assert!(store.restore(candidate).await.is_err());
    assert_eq!(
        store.workout_revision("current".into()).await.unwrap(),
        Some(workout("current", 200))
    );
    assert_eq!(
        store.workout_revision("backup".into()).await.unwrap(),
        Some(workout("backup", 150))
    );
    drop(connection);
    store.close().await.unwrap();
}
