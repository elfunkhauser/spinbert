use super::*;
use crate::storage::ActivityStore;
use crate::test_support::{eventually, send_heart_rate};
use rusqlite::Connection;

async fn locked_library() -> (tempfile::TempDir, Arc<SessionRuntime>, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activities.sqlite");
    let holder = ActivityStore::open(path.clone()).await.unwrap();
    holder.create("previous".into(), 1).await.unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    assert!(runtime.store().unwrap().is_none());
    holder.close().await.unwrap();
    std::fs::remove_file(path.with_extension("lock")).unwrap();

    // An exclusive rollback-journal transaction blocks schema inspection on reopen.
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE")
        .unwrap();
    (dir, runtime, db)
}

async fn wait_for_reopen(dir: &tempfile::TempDir) {
    // The writer creates its lease before inspecting the locked SQLite database.
    let lease = dir.path().join("activities.lock");
    eventually(|| lease.exists().then_some(())).await;
}

async fn start_ride(runtime: &SessionRuntime, id: &str) -> Result<RecordingStatus, AppError> {
    runtime
        .recording_action(Action::Start {
            activity_id: id.into(),
            start_utc_ms: 1000,
        })
        .await
}

#[tokio::test]
async fn finish_during_library_reopen_prevents_a_late_recording() {
    let (dir, runtime, db) = locked_library().await;
    let mut start = std::pin::pin!(start_ride(&runtime, "cancelled"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    wait_for_reopen(&dir).await;
    let mut finish = std::pin::pin!(runtime.finish_recording());
    assert!(futures::poll!(finish.as_mut()).is_pending());
    let service = runtime.service().unwrap().unwrap();
    send_heart_rate(&service, "hr", runtime.origin.elapsed_ms(), 120);
    eventually(|| {
        service
            .status()
            .metrics
            .into_iter()
            .find(|m| m.metric == "heart_rate" && m.value == Some(120.0))
    })
    .await;
    db.execute_batch("COMMIT").unwrap();
    assert!(start.await.unwrap_err().message.contains("cancelled"));
    let finished = finish.await.unwrap();
    assert_eq!(service.status().state, "idle");
    assert_eq!(finished.recovered_activities, 1);
    assert_eq!(finished.state, "idle");
    let rides = runtime.store().unwrap().unwrap().rides(0).await.unwrap();
    assert_eq!(rides.len(), 1);
    assert_eq!(rides[0].state, "interrupted");
    assert_eq!(rides[0].id, "previous");
}

#[tokio::test]
async fn sleep_during_recovery_requires_a_new_start_after_waking() {
    let (_dir, runtime, db) = locked_library().await;
    let service = runtime.service().unwrap().unwrap();
    let mut start = std::pin::pin!(start_ride(&runtime, "ride"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    let duplicate = start_ride(&runtime, "duplicate").await.unwrap_err();
    assert!(duplicate.message.contains("already active"));
    service.set_suspended(true);
    service.set_suspended(false);
    db.execute_batch("COMMIT").unwrap();
    assert!(start.await.unwrap_err().message.contains("system sleep"));
    assert_eq!(service.status().state, "idle");
    let observed_wake = runtime.origin.elapsed_ms();
    eventually(|| (runtime.origin.elapsed_ms() > observed_wake).then_some(())).await;
    start_ride(&runtime, "ride").await.unwrap();
    let saved = runtime.finish_recording().await.unwrap();
    assert_eq!(saved.state, "completed");
    assert_eq!(saved.recovered_activities, 1);
}

#[tokio::test]
async fn dropped_start_recovers_the_store_without_reserving_the_activity_id() {
    let (dir, runtime, db) = locked_library().await;
    let service = runtime.service().unwrap().unwrap();
    let mut start = Box::pin(start_ride(&runtime, "ride"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    wait_for_reopen(&dir).await;
    drop(start);
    db.execute_batch("COMMIT").unwrap();
    eventually(|| service.store.as_ref()).await;
    assert_eq!(service.status().state, "idle");
    start_ride(&runtime, "ride").await.unwrap();
    assert_eq!(runtime.finish_recording().await.unwrap().state, "completed");
}

#[tokio::test]
async fn saved_start_time_includes_the_wait_to_reopen_the_library() {
    let (_dir, runtime, db) = locked_library().await;
    let clock = runtime.origin;
    let before_request = clock.elapsed_ms();
    let mut start = std::pin::pin!(start_ride(&runtime, "timed"));
    assert!(futures::poll!(start.as_mut()).is_pending());
    let after_request = clock.elapsed_ms();
    tokio::time::sleep(Duration::from_millis(30)).await;
    db.execute_batch("COMMIT").unwrap();
    assert_eq!(start.await.unwrap().active_ms, "0");
    let before_finish = clock.elapsed_ms();
    runtime.finish_recording().await.unwrap();
    let after_finish = clock.elapsed_ms();
    let store = runtime.store().unwrap().unwrap();
    let ride = store.activity("timed".into()).await.unwrap().ride;
    let end = u64::try_from(ride.start_utc_ms).unwrap() + ride.elapsed_ms;
    // UTC start plus recorded duration must land within the actual finish call.
    assert!(
        (1000 + before_finish - after_request..=1000 + after_finish - before_request)
            .contains(&end)
    );
}

#[tokio::test]
async fn explicit_pause_and_resume_can_be_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(dir.path().into()).await;
    start_ride(&runtime, "phone-ride").await.unwrap();
    for (action, state) in [
        (Action::Pause, "paused"),
        (Action::Pause, "paused"),
        (Action::Resume, "recording"),
        (Action::Resume, "recording"),
    ] {
        assert_eq!(runtime.recording_action(action).await.unwrap().state, state);
    }
}
