use super::*;
#[test]
fn ipc_names_camel_case_arguments_and_errors_match_the_client() {
    let runtime = SessionRuntime::new(false);
    let app = tauri::test::mock_builder()
        .manage(runtime.clone())
        .invoke_handler(tauri::generate_handler![
            #[cfg(all(debug_assertions, desktop))]
            simulate_trainer_loss,
            watch_session,
            unwatch_session,
            acknowledge_snapshot,
            history::weekly_totals,
        ])
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let invoke = |cmd: &str, body: serde_json::Value| {
        tauri::test::get_ipc_response(
            &window,
            tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: tauri::ipc::InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.into(),
            },
        )
        .map(|body| body.deserialize::<serde_json::Value>().unwrap())
    };
    #[cfg(all(debug_assertions, desktop))]
    assert_eq!(
        invoke(
            "simulate_trainer_loss",
            serde_json::json!({"allowReturn": true})
        )
        .unwrap_err()["message"],
        "Trainer loss simulation requires --simulate."
    );
    assert_eq!(
        invoke(
            "watch_session",
            serde_json::json!({"subscriptionId":"one", "onSnapshot":"__CHANNEL__:0"})
        )
        .unwrap(),
        serde_json::Value::Null
    );
    assert_eq!(runtime.lock().unwrap().watcher.as_ref().unwrap().id, "one");
    assert!(
        invoke(
            "acknowledge_snapshot",
            serde_json::json!({"subscriptionId":"one", "sequence":"1"})
        )
        .is_ok()
    );
    // A concurrent tick may publish the next sequence immediately after this ack.
    assert_ne!(
        runtime
            .lock()
            .unwrap()
            .watcher
            .as_ref()
            .unwrap()
            .pending
            .as_deref(),
        Some("1")
    );
    assert!(
        invoke(
            "unwatch_session",
            serde_json::json!({"subscriptionId":"old"})
        )
        .is_ok()
    );
    assert!(runtime.lock().unwrap().watcher.is_some());
    assert!(
        invoke(
            "unwatch_session",
            serde_json::json!({"subscriptionId":"one"})
        )
        .is_ok()
    );
    assert!(runtime.lock().unwrap().watcher.is_none());
    let error = invoke(
        "watch_session",
        serde_json::json!({"subscriptionId":"", "onSnapshot":"__CHANNEL__:0"}),
    )
    .unwrap_err();
    assert_eq!(error["code"]["type"], "internal");
    assert!(
        invoke(
            "watch_session",
            serde_json::json!({"subscription_id":"wrong", "onSnapshot":"__CHANNEL__:0"})
        )
        .is_err()
    );
    let error = invoke(
        "weekly_totals",
        serde_json::json!({"weekStartsUtcMs":["0", "not milliseconds"]}),
    )
    .unwrap_err();
    assert_eq!(error["code"]["type"], "protocol");
}
#[test]
fn slow_or_disposed_ui_does_not_block_ingest_or_grow_the_snapshot_queue() {
    let messages = Arc::new(Mutex::new(Vec::new()));
    let captured = messages.clone();
    let channel = Channel::new(move |body| {
        captured
            .lock()
            .unwrap()
            .push(body.deserialize::<serde_json::Value>().unwrap());
        Ok(())
    });
    let mut state = SessionState::default();
    let generation = state.core.begin_connection(0).unwrap();
    state.primary_device = Some("simulated-ftms".into());
    state.sensors.begin("simulated-ftms").unwrap();
    state.ingest(TransportEvent::Connected {
        requested_at_ms: 0,
        connected_at_ms: 0,
        generation,
        info: Box::new(crate::simulator::info()),
    });
    state.watcher = Some(Watcher {
        id: "current".into(),
        channel,
        pending: None,
    });
    state.publish();
    for time in 1..=100 {
        state.ingest(TransportEvent::Notification {
            device_id: "simulated-ftms".into(),
            generation,
            received_at_ms: time,
            bytes: vec![0x40, 0, 0, 0, 183, 0],
        });
        state.publish();
    }
    assert_eq!(state.core.snapshot().received_packets, 100);
    assert_eq!(messages.lock().unwrap().len(), 1);
    state.acknowledge("old", "1");
    state.publish();
    assert_eq!(messages.lock().unwrap().len(), 1);
    state.acknowledge("current", "1");
    state.publish();
    assert_eq!(messages.lock().unwrap()[1]["receivedPackets"], "100");
    state.watcher = None;
    state.ingest(TransportEvent::Notification {
        device_id: "simulated-ftms".into(),
        generation,
        received_at_ms: 101,
        bytes: vec![0x40, 0, 0, 0, 184, 0],
    });
    assert_eq!(state.core.snapshot().power.unwrap().watts, 184);
}

pub(super) fn connect_test_sensor(
    state: &mut SessionState,
    id: &str,
    protocols: Vec<crate::sensors::MeasurementProtocol>,
) -> u64 {
    let generation = state.sensors.begin(id).unwrap();
    let mut info = crate::simulator::info();
    info.device.id = id.into();
    info.measurement_protocols = protocols;
    state.ingest(TransportEvent::Connected {
        requested_at_ms: 0,
        connected_at_ms: 0,
        generation,
        info: Box::new(info),
    });
    generation
}
