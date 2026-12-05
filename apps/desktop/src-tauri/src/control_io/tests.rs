use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use training_core::ftms::procedure::Command;

pub(super) fn owner() -> (Arc<DispatchFence>, Permit) {
    let fence = Arc::new(DispatchFence::default());
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    (fence, permit)
}

#[tokio::test]
async fn writes_core_bytes_only_for_current_live_connection_and_owner_intent() {
    let (fence, permit) = owner();
    let (calls, mut received) = mpsc::channel(4);
    let writer = ControlWriter::spawn(
        7,
        fence.clone(),
        || 0,
        move |bytes| {
            let calls = calls.clone();
            async move {
                calls.try_send(bytes).unwrap();
                Ok(())
            }
        },
    );
    let power = Effect {
        generation: 7,
        operation: 1,
        command: Command::Power(183),
    };
    assert_eq!(writer.write(power, 0, permit).await, WriteResult::Written);
    assert_eq!(received.recv().await.unwrap(), vec![5, 183, 0]);
    assert_eq!(
        writer.write(power, 0, permit).await,
        WriteResult::NotSubmitted
    );
    assert_eq!(
        writer
            .write(
                Effect {
                    generation: 8,
                    ..power
                },
                0,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    fence.revoke();
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 2,
                    ..power
                },
                0,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    let fresh = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write(
                Effect {
                    command: Command::Start,
                    operation: 3,
                    ..power
                },
                0,
                fresh
            )
            .await,
        WriteResult::Written
    );
    assert_eq!(received.recv().await.unwrap(), vec![7]);
    writer.retire();
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 4,
                    ..power
                },
                0,
                fresh
            )
            .await,
        WriteResult::NotSubmitted
    );
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn revocation_during_native_write_is_ambiguous_and_retires_the_connection() {
    let (fence, permit) = owner();
    let (entered, mut calls) = mpsc::channel(2);
    let release = Arc::new(tokio::sync::Notify::new());
    let writer = ControlWriter::spawn(
        3,
        fence.clone(),
        || 0,
        move |bytes| {
            let entered = entered.clone();
            let release = release.clone();
            async move {
                entered.try_send(bytes).unwrap();
                release.notified().await;
                Ok(())
            }
        },
    );
    let effect = Effect {
        generation: 3,
        operation: 1,
        command: Command::Power(200),
    };
    let mut pending = std::pin::pin!(writer.write(effect, 0, permit));
    assert!(futures::poll!(pending.as_mut()).is_pending());
    assert_eq!(calls.recv().await.unwrap(), vec![5, 200, 0]);
    fence.revoke();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), pending)
            .await
            .unwrap(),
        WriteResult::Ambiguous
    );
    let fresh_intent = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 2,
                    ..effect
                },
                0,
                fresh_intent
            )
            .await,
        WriteResult::NotSubmitted
    );
    assert!(calls.try_recv().is_err());
}

#[tokio::test]
async fn retiring_old_link_during_write_does_not_revoke_a_new_links_permit() {
    let (fence, permit) = owner();
    let (entered, mut calls) = mpsc::channel(2);
    let writer = ControlWriter::spawn(
        3,
        fence.clone(),
        || 0,
        move |bytes| {
            let entered = entered.clone();
            async move {
                entered.try_send(bytes).unwrap();
                futures::future::pending::<btleplug::Result<()>>().await
            }
        },
    );
    let effect = Effect {
        generation: 3,
        operation: 1,
        command: Command::Acquire,
    };
    let mut pending = std::pin::pin!(writer.write(effect, 0, permit));
    assert!(futures::poll!(pending.as_mut()).is_pending());
    assert_eq!(calls.recv().await.unwrap(), vec![0]);
    writer.retire();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), pending)
            .await
            .unwrap(),
        WriteResult::Ambiguous
    );
    let replacement = ControlWriter::spawn(4, fence, || 0, |_| async { Ok(()) });
    writer.retire();
    assert_eq!(
        replacement
            .write(
                Effect {
                    generation: 4,
                    ..effect
                },
                0,
                permit
            )
            .await,
        WriteResult::Written
    );
}

#[tokio::test]
async fn expired_queued_request_never_polls_native_write_or_gets_a_new_deadline() {
    let (fence, permit) = owner();
    let now = Arc::new(AtomicU64::new(0));
    let clock = now.clone();
    let (entered, mut calls) = mpsc::channel(2);
    let release = Arc::new(tokio::sync::Notify::new());
    let notify = release.clone();
    let writer = ControlWriter::spawn(
        1,
        fence,
        move || clock.load(Ordering::SeqCst),
        move |bytes| {
            let entered = entered.clone();
            let notify = notify.clone();
            async move {
                entered.try_send(bytes).unwrap();
                notify.notified().await;
                Ok(())
            }
        },
    );
    let effect = Effect {
        generation: 1,
        operation: 1,
        command: Command::Acquire,
    };
    let mut first = std::pin::pin!(writer.write(effect, 0, permit));
    assert!(futures::poll!(first.as_mut()).is_pending());
    assert_eq!(calls.recv().await.unwrap(), vec![0]);
    let mut queued = std::pin::pin!(writer.write(
        Effect {
            operation: 2,
            ..effect
        },
        0,
        permit
    ));
    assert!(futures::poll!(queued.as_mut()).is_pending());
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 3,
                    ..effect
                },
                0,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    now.store(PROCEDURE_TIMEOUT_MS, Ordering::SeqCst);
    release.notify_one();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), first)
            .await
            .unwrap(),
        WriteResult::Ambiguous
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), queued)
            .await
            .unwrap(),
        WriteResult::NotSubmitted
    );
    assert!(calls.try_recv().is_err());
}

#[tokio::test]
async fn backend_error_or_panic_requires_a_fresh_connection() {
    let (fence, permit) = owner();
    let effect = Effect {
        generation: 1,
        operation: 1,
        command: Command::Acquire,
    };
    for panic in [false, true] {
        let writer = ControlWriter::spawn(
            1,
            fence.clone(),
            || 0,
            move |_| async move {
                assert!(!panic, "synthetic native failure");
                Err(btleplug::Error::PermissionDenied)
            },
        );
        assert_eq!(
            writer.write(effect, 0, permit).await,
            WriteResult::Ambiguous
        );
        assert_eq!(
            writer
                .write(
                    Effect {
                        operation: 2,
                        ..effect
                    },
                    0,
                    permit
                )
                .await,
            WriteResult::NotSubmitted
        );
        let replacement = ControlWriter::spawn(2, fence.clone(), || 0, |_| async { Ok(()) });
        assert_eq!(
            replacement
                .write(
                    Effect {
                        generation: 2,
                        ..effect
                    },
                    0,
                    permit
                )
                .await,
            WriteResult::Written
        );
    }
}

#[tokio::test]
async fn stop_only_owner_permit_cannot_submit_a_target_but_can_submit_stop() {
    let (fence, _) = owner();
    let (calls, mut received) = mpsc::channel(2);
    let writer = ControlWriter::spawn(
        1,
        fence.clone(),
        || 0,
        move |bytes| {
            let calls = calls.clone();
            async move {
                calls.try_send(bytes).unwrap();
                Ok(())
            }
        },
    );
    fence.revoke();
    let permit = fence.stop_permit(fence.revision().unwrap()).unwrap();
    assert_eq!(
        writer
            .write(
                Effect {
                    generation: 1,
                    operation: 1,
                    command: Command::Power(200)
                },
                0,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    assert_eq!(
        writer
            .write(
                Effect {
                    generation: 1,
                    operation: 2,
                    command: Command::Stop
                },
                0,
                permit
            )
            .await,
        WriteResult::Written
    );
    assert_eq!(received.recv().await.unwrap(), vec![8, 1]);
    assert!(received.try_recv().is_err());
}

#[tokio::test]
async fn expiry_before_first_backend_poll_is_not_submitted_and_does_not_retire_link() {
    let (fence, permit) = owner();
    let reads = AtomicU64::new(0);
    let (calls, mut received) = mpsc::channel(2);
    let writer = ControlWriter::spawn(
        1,
        fence,
        move || {
            if reads.fetch_add(1, Ordering::SeqCst) == 0 {
                0
            } else {
                10_000
            }
        },
        move |bytes| {
            let calls = calls.clone();
            async move {
                calls.try_send(bytes).unwrap();
                Ok(())
            }
        },
    );
    let effect = Effect {
        generation: 1,
        operation: 1,
        command: Command::Acquire,
    };
    assert_eq!(
        writer.write(effect, 0, permit).await,
        WriteResult::NotSubmitted
    );
    assert!(received.try_recv().is_err());
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 2,
                    ..effect
                },
                10_000,
                permit
            )
            .await,
        WriteResult::Written
    );
    assert_eq!(received.recv().await.unwrap(), vec![0]);
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 3,
                    ..effect
                },
                u64::MAX,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    assert_eq!(
        writer
            .write(
                Effect {
                    operation: 4,
                    ..effect
                },
                10_001,
                permit
            )
            .await,
        WriteResult::NotSubmitted
    );
    assert!(received.try_recv().is_err());
}
