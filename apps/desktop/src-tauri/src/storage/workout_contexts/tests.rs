use super::{ActivityAssociation, ActivityStore, Connection, PreparedContext, StoreError};
use crate::workout_context::ContextMode;
use std::time::Duration;
use training_core::workout::*;

pub(in crate::storage) fn context(
    activity: &str,
    execution: &str,
    workout_id: &str,
    ftp: u32,
) -> PreparedContext {
    let workout = Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: workout_id.into(),
            name: "Original transaction sample".into(),
            sport: Sport::Cycling,
        },
        nodes: vec![NodeDraft::Step(Step {
            id: "power".into(),
            prescription: Prescription::Constant {
                end: EndCondition::TimeMs(60000),
                target: Target::Power(PowerTarget::FtpBasisPoints(Band {
                    lower: 7500,
                    upper: 7500,
                })),
            },
            label: String::new(),
            notes: String::new(),
            cadence_rpm: None,
            cues: vec![],
        })],
    })
    .unwrap()
    .resolve(
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: format!("athlete-{ftp}"),
            ..crate::test_support::athlete(Some(ftp))
        })
        .unwrap(),
        100,
        vec![],
    )
    .unwrap();
    PreparedContext::new(
        activity.into(),
        execution.into(),
        workout,
        ContextMode::Guidance,
    )
    .unwrap()
}
#[tokio::test]
async fn atomic_context_commit_returns_only_after_durable_association_and_exact_readback() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    let original = context("activity", "execution", "workout", 240);
    let committed = store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    assert_eq!(committed.context(), &original);
    assert_eq!(committed.into_context(), original);
    assert_eq!(
        store
            .with_database(|db| db.workout_context("execution"))
            .await
            .unwrap(),
        Some(original.clone())
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context_ids("activity", 0))
            .await
            .unwrap(),
        vec!["execution"]
    );
    assert_eq!(
        store.workout_revision("workout".into()).await.unwrap(),
        Some(original.plan().workout().clone())
    );
    assert!(store.rides(0).await.unwrap().is_empty());
    let connection = Connection::open(directory.path().join("live.sqlite")).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT state,start_utc_ms FROM activities WHERE id='activity'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            )
            .unwrap(),
        ("recording".into(), 200)
    );
    drop(connection);
    // Context snapshots do not silently become current athlete settings.
    assert!(store.athlete_settings_at(i64::MAX).await.unwrap().is_none());
    store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .with_database(|db| db.workout_context_ids("activity", 0))
            .await
            .unwrap(),
        vec!["execution"]
    );
    assert_eq!(
        store
            .commit_workout_context(
                context("activity", "execution", "workout", 300),
                ActivityAssociation::Existing
            )
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context("execution"))
            .await
            .unwrap(),
        Some(original)
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn existing_paused_activity_keeps_its_state_time_and_context_pagination_order() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    store.create("existing".into(), 50).await.unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .execute(
            "UPDATE activities SET state='paused' WHERE id='existing'",
            [],
        )
        .unwrap();
    for index in 0..21 {
        store
            .commit_workout_context(
                context("existing", &format!("e{index}"), "shared", 240),
                ActivityAssociation::Existing,
            )
            .await
            .unwrap();
    }
    assert_eq!(
        connection
            .query_row(
                "SELECT state,start_utc_ms FROM activities WHERE id='existing'",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            )
            .unwrap(),
        ("paused".into(), 50)
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context_ids("existing", 0))
            .await
            .unwrap(),
        (0..20).map(|i| format!("e{i}")).collect::<Vec<_>>()
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context_ids("existing", 20))
            .await
            .unwrap(),
        vec!["e20"]
    );
    assert!(
        store
            .with_database(|db| db.workout_context_ids("existing", u32::MAX))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .commit_workout_context(
                context("missing", "bad", "new", 240),
                ActivityAssociation::Existing
            )
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    assert!(
        store
            .workout_revision("new".into())
            .await
            .unwrap()
            .is_none()
    );
    store.recover().await.unwrap();
    assert_eq!(
        store
            .commit_workout_context(
                context("existing", "later", "new", 240),
                ActivityAssociation::Existing
            )
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    assert!(
        store
            .with_database(|db| db.workout_context("e0"))
            .await
            .unwrap()
            .is_some()
    );
    drop(connection);
    store.close().await.unwrap();
}
#[tokio::test]
async fn context_insert_failure_rolls_back_both_new_activity_and_authored_revision_then_retry_succeeds()
 {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let original = context("activity", "execution", "workout", 240);
    let connection = Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_context BEFORE INSERT ON workout_contexts BEGIN SELECT RAISE(ABORT,'synthetic context failure'); END").unwrap();
    assert!(
        store
            .commit_workout_context(
                original.clone(),
                ActivityAssociation::Create { start_utc_ms: 200 }
            )
            .await
            .is_err()
    );
    assert!(
        store
            .with_database(|db| db.workout_context("execution"))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .workout_revision("workout".into())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM activities", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    connection
        .execute_batch("DROP TRIGGER reject_context")
        .unwrap();
    drop(connection);
    store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .with_database(|db| db.workout_context("execution"))
            .await
            .unwrap(),
        Some(original)
    );
    store.close().await.unwrap();
}
#[tokio::test]
async fn existing_revision_conflicts_roll_back_new_activity_and_saved_profile_values_are_authoritative()
 {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let original = context("a", "e", "workout", 240);
    store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    let mut draft = crate::workout_document::WorkoutDocument::from(original.plan().workout());
    draft.header.name = "Conflicting source".into();
    let changed = crate::workout_document::WorkoutDocument::decode_json(
        &serde_json::to_string(&draft).unwrap(),
    )
    .unwrap()
    .resolve(original.plan().settings().clone(), 100, vec![])
    .unwrap();
    let conflicting = PreparedContext::new(
        "other".into(),
        "other-execution".into(),
        changed,
        ContextMode::Guidance,
    )
    .unwrap();
    assert_eq!(
        store
            .commit_workout_context(
                conflicting,
                ActivityAssociation::Create { start_utc_ms: 200 }
            )
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    let connection = Connection::open(&path).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM activities WHERE id='other'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    let mut profile = original.plan().settings().snapshot().clone();
    profile.ftp_watts = Some(250);
    store
        .save_athlete_settings(AthleteSettings::validate(profile).unwrap())
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_workout_context(
                context("profile-conflict", "profile-execution", "new", 240),
                ActivityAssociation::Create { start_utc_ms: 200 }
            )
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    assert!(
        store
            .workout_revision("new".into())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap(),
        Some(original)
    );
    drop(connection);
    store.close().await.unwrap();
}
#[tokio::test]
async fn reopen_and_recovery_retain_history_without_returning_a_live_start_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("live.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    let original = context("a", "e", "workout", 240);
    store
        .commit_workout_context(
            original.clone(),
            ActivityAssociation::Create { start_utc_ms: 200 },
        )
        .await
        .unwrap();
    store.close().await.unwrap();
    let reopened = ActivityStore::open(path).await.unwrap();
    let recovered = reopened.recover().await.unwrap();
    assert_eq!(recovered[0].activity_id, "a");
    assert_eq!(recovered[0].state, "interrupted");
    assert_eq!(
        reopened
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap(),
        Some(original.clone())
    );
    assert_eq!(
        reopened
            .commit_workout_context(original, ActivityAssociation::Existing)
            .await
            .err(),
        Some(StoreError::InvalidData)
    );
    reopened.delete_activity("a".into()).await.unwrap();
    assert!(
        reopened
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        reopened
            .workout_revision("workout".into())
            .await
            .unwrap()
            .is_some()
    );
    reopened.close().await.unwrap();
}
#[tokio::test]
async fn cancelled_context_waiter_keeps_maintenance_until_the_writer_commits() {
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    assert_eq!(
        store
            .saved_workout_plan("activity".into(), "x".repeat(129))
            .await,
        Err(StoreError::InvalidData)
    );
    let original = context("a", "e", "workout", 240);
    let release = store.hold_writer().await;
    let mut saving = Box::pin(store.commit_workout_context(
        original.clone(),
        ActivityAssociation::Create { start_utc_ms: 200 },
    ));
    assert!(futures::poll!(saving.as_mut()).is_pending());
    drop(saving);
    assert_eq!(
        store
            .prepare_restore(directory.path().join("unused.sqlite"))
            .await
            .err(),
        Some(StoreError::Busy)
    );
    release.send(()).unwrap();
    assert_eq!(
        store
            .with_database(|db| db.workout_context("e"))
            .await
            .unwrap(),
        Some(original)
    );
    assert_eq!(store.maintenance.available_permits(), 1);
    store.close().await.unwrap();
}

#[tokio::test]
async fn context_commit_acknowledgement_releases_admission_before_waking_the_caller() {
    use std::{
        future::Future,
        sync::Arc,
        task::{Context, Poll, Waker},
    };
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("live.sqlite"))
        .await
        .unwrap();
    let original = context("a", "e", "workout", 240);
    let release = store.hold_writer().await;
    let (observed, result) = std::sync::mpsc::sync_channel(1);
    let waker = Waker::from(Arc::new(
        crate::storage::ack_tests::InspectAcknowledgement {
            maintenance: store.maintenance.clone(),
            observed,
        },
    ));
    let mut polling = Context::from_waker(&waker);
    let mut saving = Box::pin(store.commit_workout_context(
        original.clone(),
        ActivityAssociation::Create { start_utc_ms: 200 },
    ));
    assert!(saving.as_mut().poll(&mut polling).is_pending());
    release.send(()).unwrap();
    assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
    let Poll::Ready(Ok(committed)) = saving.as_mut().poll(&mut polling) else {
        panic!("commit not acknowledged");
    };
    assert_eq!(committed.context(), &original);
    drop(saving);
    store.close().await.unwrap();
}

#[path = "transfer_tests.rs"]
mod transfer;
