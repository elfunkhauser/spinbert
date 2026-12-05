use super::tests::owner;
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use training_core::ftms::procedure::Command;

fn power() -> Effect {
    Effect {
        generation: 1,
        operation: 1,
        command: Command::Power(183),
    }
}

#[tokio::test]
async fn native_observation_keeps_first_poll_and_observed_completion_separate() {
    let (fence, permit) = owner();
    let clock = Arc::new(AtomicU64::new(100));
    let read = clock.clone();
    let (called, mut received) = mpsc::channel(1);
    let release = Arc::new(tokio::sync::Notify::new());
    let resumed = release.clone();
    let writer = ControlWriter::spawn(
        1,
        fence,
        move || read.load(Ordering::SeqCst),
        move |bytes| {
            let called = called.clone();
            let resumed = resumed.clone();
            async move {
                called.try_send(bytes).unwrap();
                resumed.notified().await;
                Ok(())
            }
        },
    );
    let write = tokio::spawn(async move { writer.write_observed(power(), 50, permit).await });
    assert_eq!(received.recv().await.unwrap(), vec![5, 183, 0]);
    assert!(
        !write.is_finished(),
        "an attempted native write has no completion result yet"
    );
    clock.store(175, Ordering::SeqCst);
    release.notify_one();
    assert_eq!(
        write.await.unwrap(),
        WriteObservation::Observed {
            result: WriteResult::Written,
            first_poll_ms: Some(100),
            observed_ms: 175
        }
    );
}
#[tokio::test]
async fn pre_dispatch_rejection_and_worker_rejection_do_not_claim_a_native_poll() {
    let (fence, permit) = owner();
    let (called, mut received) = mpsc::channel(1);
    let writer = ControlWriter::spawn(
        1,
        fence.clone(),
        || 100,
        move |bytes| {
            let called = called.clone();
            async move {
                called.try_send(bytes).unwrap();
                Ok(())
            }
        },
    );
    assert_eq!(
        writer
            .write_observed(
                Effect {
                    generation: 2,
                    ..power()
                },
                50,
                permit
            )
            .await,
        WriteObservation::NotSubmitted
    );
    fence.revoke();
    assert_eq!(
        writer.write_observed(power(), 50, permit).await,
        WriteObservation::Observed {
            result: WriteResult::NotSubmitted,
            first_poll_ms: None,
            observed_ms: 100
        }
    );
    let current = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write_observed(
                Effect {
                    operation: 2,
                    ..power()
                },
                200,
                current
            )
            .await,
        WriteObservation::Observed {
            result: WriteResult::NotSubmitted,
            first_poll_ms: None,
            observed_ms: 100
        }
    );
    assert!(received.try_recv().is_err());
}
#[tokio::test]
async fn revocation_after_first_poll_remains_ambiguous_with_its_observation_times() {
    let (fence, permit) = owner();
    let clock = Arc::new(AtomicU64::new(100));
    let read = clock.clone();
    let (called, mut received) = mpsc::channel(1);
    let writer = ControlWriter::spawn(
        1,
        fence.clone(),
        move || read.load(Ordering::SeqCst),
        move |bytes| {
            let called = called.clone();
            async move {
                called.try_send(bytes).unwrap();
                std::future::pending::<btleplug::Result<()>>().await
            }
        },
    );
    let writing = writer.clone();
    let write = tokio::spawn(async move { writing.write_observed(power(), 50, permit).await });
    received.recv().await.unwrap();
    clock.store(175, Ordering::SeqCst);
    fence.revoke();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), write)
            .await
            .unwrap()
            .unwrap(),
        WriteObservation::Observed {
            result: WriteResult::Ambiguous,
            first_poll_ms: Some(100),
            observed_ms: 175
        }
    );
    assert!(!writer.is_live());
}
#[tokio::test]
async fn missing_worker_feedback_is_unknown_without_inventing_a_completion_time() {
    let (fence, permit) = owner();
    let writer = ControlWriter::spawn(
        1,
        fence,
        || 100,
        |_| -> std::future::Ready<btleplug::Result<()>> { panic!("injected factory failure") },
    );
    let observation = writer.write_observed(power(), 50, permit).await;
    assert_eq!(observation, WriteObservation::Unknown);
    assert_eq!(observation.result(), WriteResult::Ambiguous);
    assert!(!writer.is_live());
}
