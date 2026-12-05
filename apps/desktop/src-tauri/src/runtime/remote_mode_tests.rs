use super::*;
#[tokio::test]
async fn phone_remote_mode_blocks_transport_before_discovery_or_auto_connect() {
    let runtime = SessionRuntime::new(true);
    runtime.block_local_bluetooth(true);
    assert!(runtime.scan().await.is_err());
    assert!(runtime.connect("simulated-ftms", None).await.is_err());
    assert!(runtime.transport.lock().await.is_none());
    runtime.block_local_bluetooth(false);
    assert!(runtime.scan().await.is_ok());
}
