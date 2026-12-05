use super::*;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test]
async fn revocation_before_first_poll_prevents_any_backend_work() {
    let fence = DispatchFence::default();
    let original = fence.revision().unwrap();
    let permit = fence.arm(original).unwrap();
    let calls = AtomicUsize::new(0);
    let future = futures::future::poll_fn(|_| {
        calls.fetch_add(1, Ordering::SeqCst);
        Poll::Ready(42)
    });
    let submission = fence.submit(permit, Command::Power(183), future);
    let current = fence.revoke().unwrap();
    assert_ne!(current, original);
    assert_eq!(submission.await, Err(DispatchError::NotSubmitted));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(fence.arm(original).is_none());
    let permit = fence.arm(current).unwrap();
    assert_eq!(
        fence.submit(permit, Command::Power(150), async { 7 }).await,
        Ok(7)
    );
}

#[tokio::test]
async fn pending_backend_work_is_woken_and_classified_as_ambiguous_after_revocation() {
    let fence = Arc::new(DispatchFence::default());
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    let (started, polled) = tokio::sync::oneshot::channel();
    let backend = async move {
        let _ = started.send(());
        std::future::pending::<()>().await;
    };
    let worker = fence.clone();
    let submission =
        tokio::spawn(async move { worker.submit(permit, Command::Power(183), backend).await });
    polled.await.unwrap();
    fence.revoke();
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(1), submission)
            .await
            .unwrap()
            .unwrap(),
        Err(DispatchError::Ambiguous)
    );
}

#[tokio::test]
async fn a_resumed_backend_future_is_not_polled_again_after_revocation() {
    let fence = DispatchFence::default();
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    let calls = AtomicUsize::new(0);
    let backend = futures::future::poll_fn(|_| {
        calls.fetch_add(1, Ordering::SeqCst);
        Poll::<()>::Pending
    });
    let mut submission = pin!(fence.submit(permit, Command::Power(183), backend));
    assert!(futures::poll!(submission.as_mut()).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    fence.revoke();
    assert_eq!(submission.await, Err(DispatchError::Ambiguous));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cleanup_stop_permission_cannot_rearm_target_commands() {
    let fence = DispatchFence::default();
    let old = fence.arm(fence.revision().unwrap()).unwrap();
    let revision = fence.revoke().unwrap();
    let stop = fence.stop_permit(revision).unwrap();
    for command in [Command::Acquire, Command::Start, Command::Power(183)] {
        assert_eq!(
            fence.submit(stop, command, async {}).await,
            Err(DispatchError::NotSubmitted)
        );
    }
    assert_eq!(
        fence.submit(stop, Command::Stop, async { [8, 1] }).await,
        Ok([8, 1])
    );
    assert_eq!(
        fence.submit(stop, Command::Pause, async { [8, 2] }).await,
        Ok([8, 2])
    );
    assert_eq!(
        fence.submit(old, Command::Power(183), async {}).await,
        Err(DispatchError::NotSubmitted)
    );
    fence.revoke();
    assert_eq!(
        fence.submit(stop, Command::Stop, async {}).await,
        Err(DispatchError::NotSubmitted)
    );
}

#[tokio::test]
async fn sleep_and_wake_invalidate_old_intents_without_automatic_rearming() {
    let fence = DispatchFence::default();
    let before_sleep = fence.revision().unwrap();
    let permit = fence.arm(before_sleep).unwrap();
    fence.system_sleep(true);
    assert!(fence.revision().is_none());
    assert!(fence.arm(before_sleep).is_none());
    assert!(fence.stop_permit(before_sleep).is_none());
    assert_eq!(
        fence.submit(permit, Command::Power(183), async {}).await,
        Err(DispatchError::NotSubmitted)
    );
    fence.system_sleep(false);
    assert!(fence.arm(before_sleep).is_none());
    assert_eq!(
        fence.submit(permit, Command::Power(183), async {}).await,
        Err(DispatchError::NotSubmitted)
    );
    let fresh = fence.arm(fence.revision().unwrap()).unwrap();
    assert_eq!(
        fence.submit(fresh, Command::Power(150), async {}).await,
        Ok(())
    );
}

#[tokio::test]
async fn exhausted_revisions_and_poisoned_dispatch_fail_closed() {
    let fence = DispatchFence::default();
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    fence.gate.lock().unwrap().revision = Some(u64::MAX);
    assert!(fence.revoke().is_none());
    assert!(fence.revision().is_none());
    assert!(fence.arm(Revision(0)).is_none());
    assert_eq!(
        fence.submit(permit, Command::Power(183), async {}).await,
        Err(DispatchError::NotSubmitted)
    );
    let fence = Arc::new(DispatchFence::default());
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    let poison = fence.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = poison.gate.lock().unwrap();
            panic!("injected poll panic");
        })
        .join()
        .is_err()
    );
    assert!(fence.arm(permit.revision).is_none());
    assert_eq!(
        fence.submit(permit, Command::Power(183), async {}).await,
        Err(DispatchError::NotSubmitted)
    );
}

#[test]
fn revocation_and_backend_poll_share_one_submission_boundary() {
    let fence = Arc::new(DispatchFence::default());
    let permit = fence.arm(fence.revision().unwrap()).unwrap();
    let entered = Arc::new(Barrier::new(2));
    let leave = Arc::new(Barrier::new(2));
    let worker = fence.clone();
    let in_poll = entered.clone();
    let finish_poll = leave.clone();
    let submission = std::thread::spawn(move || {
        // The tested future has one finite synchronous poll, not an async lock wait.
        let backend = futures::future::poll_fn(move |_| {
            in_poll.wait();
            finish_poll.wait();
            Poll::Ready(())
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(worker.submit(permit, Command::Power(183), backend))
    });
    entered.wait();
    // The gate is held across check and backend poll; revoke cannot slip between them.
    assert!(fence.gate.try_lock().is_err());
    leave.wait();
    assert_eq!(submission.join().unwrap(), Ok(()));
    fence.revoke();
    assert!(!fence.gate.lock().unwrap().current(permit.revision));
}

#[tokio::test]
async fn cleanup_admission_is_idempotent_and_stale_completion_cannot_reopen_targets() {
    let fence = DispatchFence::default();
    let original = fence.revision().unwrap();
    let target = fence.arm(original).unwrap();
    let cleanup = fence.begin_cleanup().unwrap();
    assert_eq!(
        fence.submit(target, Command::Power(183), async { 1 }).await,
        Err(DispatchError::NotSubmitted)
    );
    assert_eq!(fence.begin_cleanup(), Some(cleanup));
    assert!(fence.arm(cleanup).is_none());
    let stop = fence.stop_permit(cleanup).unwrap();
    assert_eq!(fence.submit(stop, Command::Stop, async { 2 }).await, Ok(2));
    fence.finish_cleanup(original);
    assert!(fence.cleanup_pending());
    fence.finish_cleanup(cleanup);
    assert!(!fence.cleanup_pending());
    assert_eq!(
        fence.submit(stop, Command::Power(183), async { 3 }).await,
        Err(DispatchError::NotSubmitted)
    );
    let target = fence.arm(cleanup).unwrap();
    assert_eq!(
        fence.submit(target, Command::Power(183), async { 4 }).await,
        Ok(4)
    );
    let later = fence.begin_cleanup().unwrap();
    assert_ne!(cleanup, later);
    fence.finish_cleanup(cleanup);
    assert!(fence.cleanup_pending());
    assert!(fence.arm(later).is_none());
}
