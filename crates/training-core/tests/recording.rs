use training_core::recording::{Recording, RecordingError, RecordingEventKind, RecordingState};

#[test]
fn pause_gap_and_finish_keep_elapsed_and_active_time_separate() {
    let mut r = Recording::default();
    r.start("ride-a".into(), 1_000).unwrap();
    r.pause(11_000).unwrap();
    r.resume(16_000).unwrap();
    let event = r.gap(26_000).unwrap();
    assert_eq!(event.kind, RecordingEventKind::Gap);
    assert_eq!(event.snapshot.state, RecordingState::Recording);
    assert_eq!(
        (event.snapshot.elapsed_ms, event.snapshot.active_ms),
        (25_000, 20_000)
    );
    r.finish(26_000).unwrap();
    r.tick(50_000).unwrap();
    assert_eq!(
        (r.snapshot().elapsed_ms, r.snapshot().active_ms),
        (25_000, 20_000)
    );
}

#[test]
fn finish_is_not_saved_until_matching_commit_and_duplicates_are_harmless() {
    let mut r = Recording::default();
    r.start("ride-a".into(), 0).unwrap();
    assert_eq!(
        r.finish(100).unwrap().unwrap().kind,
        RecordingEventKind::FinishRequested
    );
    assert!(r.finish(101).unwrap().is_none());
    assert_eq!(r.snapshot().state, RecordingState::Finishing);
    assert!(r.committed("old-ride").is_none());
    assert_eq!(r.snapshot().state, RecordingState::Finishing);
    assert_eq!(
        r.committed("ride-a").unwrap().kind,
        RecordingEventKind::Completed
    );
    assert!(r.committed("ride-a").is_none());
    assert!(r.finish(102).unwrap().is_none());
    r.start("ride-b".into(), 103).unwrap();
    r.finish(104).unwrap();
    assert!(r.committed("ride-a").is_none());
    assert_eq!(r.snapshot().state, RecordingState::Finishing);
}

#[test]
fn backwards_clock_and_invalid_transitions_leave_state_unchanged() {
    let mut r = Recording::default();
    assert_eq!(r.pause(0), Err(RecordingError::InvalidTransition));
    assert_eq!(
        r.start(" ".into(), 0),
        Err(RecordingError::InvalidActivityId)
    );
    r.start("ride".into(), 100).unwrap();
    r.tick(200).unwrap();
    let before = r.snapshot();
    assert_eq!(r.pause(199), Err(RecordingError::ClockWentBackwards));
    assert_eq!(r.snapshot(), before);
    assert_eq!(
        r.start("other".into(), 200),
        Err(RecordingError::InvalidTransition)
    );
    assert_eq!(r.snapshot(), before);
}

#[test]
fn close_while_paused_and_storage_interruption_do_not_add_active_time() {
    let mut r = Recording::default();
    r.start("ride".into(), 0).unwrap();
    r.pause(1_000).unwrap();
    let finish = r.finish(5_000).unwrap().unwrap();
    assert_eq!(
        (finish.snapshot.elapsed_ms, finish.snapshot.active_ms),
        (5_000, 1_000)
    );
    r.interrupt(9_000).unwrap();
    assert_eq!(r.snapshot().state, RecordingState::Interrupted);
    assert_eq!(
        (r.snapshot().elapsed_ms, r.snapshot().active_ms),
        (5_000, 1_000)
    );
    assert!(r.committed("ride").is_none());
    assert_eq!(
        r.start("ride".into(), 10_000),
        Err(RecordingError::InvalidActivityId)
    );
}
