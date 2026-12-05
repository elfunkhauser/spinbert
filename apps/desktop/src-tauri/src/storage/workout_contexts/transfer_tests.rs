use super::{ActivityAssociation, ActivityStore, Connection, context};
use crate::storage::{Database, database::SCHEMAS};

#[tokio::test]
async fn older_backups_migrate_preserve_old_data_and_clear_absent_contexts_with_a_recovery_copy() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    for version in 1..=4 {
        let original = context(
            &format!("current-{version}"),
            &format!("execution-{version}"),
            "current-workout",
            240,
        );
        store
            .commit_workout_context(
                original.clone(),
                ActivityAssociation::Create { start_utc_ms: 200 },
            )
            .await
            .unwrap();
        store.recover().await.unwrap();
        let old = directory.path().join(format!("v{version}.sqlite"));
        let connection = Connection::open(&old).unwrap();
        for schema in &SCHEMAS[..version as usize] {
            connection.execute_batch(schema).unwrap();
        }
        if version >= 4 {
            connection
                .execute(
                    "INSERT INTO workout_revisions(id,document) VALUES('current-workout',?1)",
                    [crate::workout_document::WorkoutDocument::encode_json(
                        original.plan().workout(),
                    )
                    .unwrap()],
                )
                .unwrap();
        }
        connection.execute("INSERT INTO activities(id,sport,environment,start_utc_ms,state) VALUES('old','cycling','indoor',50,'completed')",[]).unwrap();
        drop(connection);
        let candidate = store.prepare_restore(old).await.unwrap();
        let recovery = store.restore(candidate).await.unwrap();
        let execution_id = original.execution_id().to_owned();
        assert!(
            store
                .with_database(move |db| db.workout_context(&execution_id))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .with_database(|db| db.workout_context_ids("old", 0))
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.rides(0).await.unwrap()[0].id, "old");
        let previous = ActivityStore::open(recovery).await.unwrap();
        let execution_id = original.execution_id().to_owned();
        assert_eq!(
            previous
                .with_database(move |db| db.workout_context(&execution_id))
                .await
                .unwrap(),
            Some(original)
        );
        previous.close().await.unwrap();
    }
    store.close().await.unwrap();
}
#[tokio::test]
async fn exact_backup_restore_retains_contexts_and_rejects_mismatched_or_corrupted_documents() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    let original = context("a", "e", "workout", 240);
    store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    store.recover().await.unwrap();
    for (index, sql) in [
        "UPDATE workout_contexts SET execution_id='different'",
        "UPDATE workout_contexts SET workout_id='different'",
        "UPDATE workout_contexts SET prepared_utc_ms=101",
        "UPDATE workout_contexts SET document=json_set(document,'$.version',2)",
        "UPDATE workout_contexts SET document=json_set(document,'$.athlete.ftpWatts',300)",
        "UPDATE workout_contexts SET document=json_set(document,'$.unexpected',true)",
    ]
    .iter()
    .enumerate()
    {
        let backup = directory.path().join(format!("bad{index}.sqlite"));
        store.backup(backup.clone()).await.unwrap();
        let connection = Connection::open(&backup).unwrap();
        connection.execute_batch(sql).unwrap();
        drop(connection);
        assert!(
            store.prepare_restore(backup).await.is_err(),
            "accepted {sql}"
        );
        assert_eq!(
            store
                .with_database(|db| db.workout_context("e"))
                .await
                .unwrap(),
            Some(original.clone())
        );
    }
    let backup = directory.path().join("valid.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let later = context("later", "later-execution", "workout", 300);
    store
        .commit_workout_context(
            later.clone(),
            ActivityAssociation::Create { start_utc_ms: 300 },
        )
        .await
        .unwrap();
    store.recover().await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let recovery = store.restore(candidate).await.unwrap();
    assert_eq!(
        store
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap(),
        Some(original)
    );
    assert!(
        store
            .with_database(|db| db.workout_context("later-execution"))
            .await
            .unwrap()
            .is_none()
    );
    let previous = ActivityStore::open(recovery).await.unwrap();
    assert_eq!(
        previous
            .with_database(|db| db.workout_context("later-execution"))
            .await
            .unwrap(),
        Some(later)
    );
    previous.close().await.unwrap();
    store.close().await.unwrap();
}
#[tokio::test]
async fn failure_in_the_final_context_restore_table_rolls_back_the_entire_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let first = context("a", "e", "workout", 240);
    store
        .commit_workout_context(
            first.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    store.recover().await.unwrap();
    let backup = directory.path().join("backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let current = context("b", "current", "workout", 300);
    store
        .commit_workout_context(
            current.clone(),
            ActivityAssociation::Create { start_utc_ms: 300 },
        )
        .await
        .unwrap();
    store.recover().await.unwrap();
    let candidate = store.prepare_restore(backup).await.unwrap();
    let connection = Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_restored_context BEFORE INSERT ON workout_contexts WHEN NEW.execution_id='e' BEGIN SELECT RAISE(ABORT,'synthetic late restore failure'); END").unwrap();
    assert!(store.restore(candidate).await.is_err());
    assert_eq!(
        store
            .with_database(|db| db.workout_context("current"))
            .await
            .unwrap(),
        Some(current)
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap(),
        Some(first)
    );
    assert_eq!(store.rides(0).await.unwrap().len(), 2);
    drop(connection);
    store.close().await.unwrap();
}
#[test]
fn failed_context_schema_migration_preserves_the_original_v4_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("old.sqlite");
    let connection = Connection::open(&path).unwrap();
    for schema in &SCHEMAS[..4] {
        connection.execute_batch(schema).unwrap();
    }
    connection.execute_batch("CREATE TABLE workout_contexts(keep TEXT); INSERT INTO workout_contexts VALUES('original')").unwrap();
    drop(connection);
    assert!(Database::open(path.clone()).is_err());
    let connection = Connection::open(path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        4
    );
    assert_eq!(
        connection
            .query_row("SELECT keep FROM workout_contexts", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "original"
    );
}
