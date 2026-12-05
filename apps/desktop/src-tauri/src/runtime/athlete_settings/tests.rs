use super::*;
use tauri::Manager;

fn document(revision: &str, time: i64, ftp: u32) -> String {
    serde_json::json!({ "version":1,"revision":revision,"effectiveUtcMs":time.to_string(),
        "ftpWatts":ftp,"maximumHeartRateBpm":190,"powerZones":[],"heartRateZones":[] })
    .to_string()
}
#[tokio::test]
async fn native_settings_commands_persist_validated_revisions_without_changing_training() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let service = runtime.lock().unwrap().recording.clone().unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    assert!(athlete_settings(app.state()).await.unwrap().is_none());
    let saved = save_athlete_settings(app.state(), document("r1", 100, 240))
        .await
        .unwrap();
    assert_eq!(saved.ftp_watts, Some(240));
    assert_eq!(
        athlete_settings(app.state()).await.unwrap(),
        Some(saved.clone())
    );
    for invalid in [
        document("bad", 200, 0),
        document("bad", 200, 2001),
        "{}".into(),
        "x".repeat(65537),
    ] {
        let error = save_athlete_settings(app.state(), invalid)
            .await
            .unwrap_err();
        assert!(matches!(error.code, ErrorCode::Protocol));
        assert_eq!(
            athlete_settings(app.state()).await.unwrap(),
            Some(saved.clone())
        );
    }
    let mut invalid_zone =
        serde_json::from_str::<serde_json::Value>(&document("bad", 200, 250)).unwrap();
    invalid_zone["powerZones"] = serde_json::json!([
        {"id":"a","band":{"kind":"absolute","lower":100,"upper":200}},
        {"id":"b","band":{"kind":"absolute","lower":150,"upper":250}}
    ]);
    assert!(
        save_athlete_settings(app.state(), invalid_zone.to_string())
            .await
            .unwrap_err()
            .message
            .contains("must not overlap")
    );
    save_athlete_settings(
        app.state(),
        document("future", utc_ms().unwrap() + 60_000, 300),
    )
    .await
    .unwrap();
    assert_eq!(athlete_settings(app.state()).await.unwrap(), Some(saved));
    assert_eq!(service.status().state, "idle");
    assert!(!service.control_state().unwrap().ready);
}
#[tokio::test]
async fn a_staged_restore_blocks_settings_changes_without_overwriting_the_saved_revision() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = SessionRuntime::new(true);
    runtime.initialize_recording(directory.path().into()).await;
    let store = store(&runtime).unwrap();
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let original = save_athlete_settings(app.state(), document("r1", 100, 240))
        .await
        .unwrap();
    let path = directory.path().join("backup.sqlite");
    store.backup(path.clone()).await.unwrap();
    let candidate = store.prepare_restore(path).await.unwrap();
    let error = save_athlete_settings(app.state(), document("r2", 200, 300))
        .await
        .unwrap_err();
    assert!(matches!(error.code, ErrorCode::Storage));
    assert!(error.message.contains("Wait and retry"));
    assert_eq!(athlete_settings(app.state()).await.unwrap(), Some(original));
    drop(candidate);
    save_athlete_settings(app.state(), document("r2", 200, 300))
        .await
        .unwrap();
    assert_eq!(
        athlete_settings(app.state())
            .await
            .unwrap()
            .unwrap()
            .revision,
        "r2"
    );
}

#[tokio::test]
async fn unavailable_storage_is_not_reported_as_an_empty_athlete_profile() {
    let runtime = SessionRuntime::new(true);
    let app = tauri::test::mock_builder()
        .manage(runtime)
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    assert!(matches!(
        athlete_settings(app.state()).await.unwrap_err().code,
        ErrorCode::Storage
    ));
    assert!(matches!(
        save_athlete_settings(app.state(), document("r1", 100, 240))
            .await
            .unwrap_err()
            .code,
        ErrorCode::Storage
    ));
}
