mod common;

use training_core::{
    capture::{Capture, CaptureError, CaptureEvent, MAX_EVENTS},
    ftms::procedure::Command,
    recording::RecordingState,
};

#[test]
fn accepted_requests_keep_the_canonical_sequence_and_clock_including_duplicate_values() {
    let mut capture = Capture::default();
    capture.start("ride".into(), 1_000).unwrap();
    for watts in [183, 184, 184] {
        capture
            .trainer_request("trainer".into(), 7, Command::Power(watts), 1_100)
            .unwrap();
    }
    let requests: Vec<_> = capture
        .events()
        .iter()
        .filter_map(|(sequence, event)| match event {
            CaptureEvent::TrainerRequest {
                at_ms,
                device_id,
                generation,
                command,
            } => Some((*sequence, *at_ms, device_id.as_str(), *generation, *command)),
            _ => None,
        })
        .collect();
    assert_eq!(
        requests,
        vec![
            (2, 1_100, "trainer", 7, Command::Power(183)),
            (3, 1_100, "trainer", 7, Command::Power(184)),
            (4, 1_100, "trainer", 7, Command::Power(184))
        ]
    );
    capture.pause(1_200).unwrap();
    capture
        .trainer_request("trainer".into(), 7, Command::Stop, 1_300)
        .unwrap();
    assert_eq!(capture.recording().snapshot().state, RecordingState::Paused);
    assert_eq!(capture.recording().snapshot().active_ms, 200);
}
#[test]
fn idle_and_finished_requests_never_create_or_extend_a_ride_and_invalid_active_identity_is_rejected()
 {
    let mut capture = Capture::default();
    capture
        .trainer_request("trainer".into(), 1, Command::Acquire, 100)
        .unwrap();
    assert!(capture.events().is_empty());
    assert_eq!(capture.recording().snapshot().activity_id, None);
    capture.start("ride".into(), 1_000).unwrap();
    for (device, generation) in [("", 1), ("trainer", 0)] {
        assert_eq!(
            capture.trainer_request(device.into(), generation, Command::Power(183), 1_100),
            Err(CaptureError::Source)
        );
    }
    assert_eq!(capture.now_ms(), 1_000);
    capture.finish(1_100).unwrap();
    let count = capture.events().len();
    let elapsed = capture.recording().snapshot().elapsed_ms;
    capture
        .trainer_request("trainer".into(), 1, Command::Stop, 10_000)
        .unwrap();
    assert_eq!(capture.events().len(), count);
    assert_eq!(capture.recording().snapshot().elapsed_ms, elapsed);
}
#[test]
fn finish_records_the_terminal_event_when_the_queue_is_full() {
    let mut capture = Capture::default();
    capture.start("ride".into(), 0).unwrap();
    fill_request_queue(&mut capture);

    capture.finish(500).unwrap();
    capture.finish(600).unwrap();
    let (sequence, event) = capture.events().back().unwrap();
    assert_eq!(*sequence, MAX_EVENTS as u64);
    assert!(matches!(event, CaptureEvent::Timer(timer)
        if timer.kind == training_core::recording::RecordingEventKind::FinishRequested
        && timer.snapshot.elapsed_ms == 500));
    capture
        .acknowledge("ride", 1, *sequence, 500, 500, true)
        .unwrap();
    assert_eq!(capture.recording().state(), RecordingState::Completed);
}

#[test]
fn rejected_pause_and_resume_preserve_capture_at_capacity() {
    for paused in [false, true] {
        let mut capture = Capture::default();
        capture.start("ride".into(), 0).unwrap();
        if paused {
            capture.pause(0).unwrap();
        }
        fill_request_queue(&mut capture);
        let before = capture.recording().snapshot();
        let events = capture.events().clone();
        let result = if paused {
            capture.resume(500)
        } else {
            capture.pause(500)
        };
        assert_eq!(result, Err(CaptureError::BufferFull));
        assert_eq!(capture.recording().snapshot(), before);
        assert_eq!(capture.events(), &events);
        assert!(capture.samples().is_empty());
        assert_eq!(capture.now_ms(), 0);
    }
}

fn fill_request_queue(capture: &mut Capture) {
    while capture.events().len() < MAX_EVENTS - 1 {
        capture
            .trainer_request("trainer".into(), 1, Command::Stop, 0)
            .unwrap();
    }
}

#[test]
fn request_capacity_preserves_the_reserved_interruption_event() {
    let mut capture = Capture::default();
    capture.start("ride".into(), 0).unwrap();
    for _ in 0..MAX_EVENTS - 2 {
        capture
            .trainer_request("trainer".into(), 1, Command::Power(183), 1)
            .unwrap();
    }
    assert_eq!(capture.events().len(), MAX_EVENTS - 1);
    assert_eq!(
        capture.trainer_request("trainer".into(), 1, Command::Power(184), 1),
        Err(CaptureError::BufferFull)
    );
    capture.interrupt(1).unwrap();
    assert_eq!(capture.events().len(), MAX_EVENTS);
    assert_eq!(
        capture.recording().snapshot().state,
        RecordingState::Interrupted
    );
    assert!(matches!(
        capture.events().back(),
        Some((_, CaptureEvent::Timer(_)))
    ));
}

#[test]
fn baseline_is_a_single_start_observation_without_a_command_or_measured_sample() {
    use training_core::ftms::{
        procedure::{ControlSession, State},
        targets::Target,
    };
    let mut session = ControlSession::default();
    session.connected(7, common::capabilities(), 0).unwrap();
    let mut snapshot = session.snapshot();
    snapshot.state = State::Owned;
    snapshot.requested_target = Some(Target::Power(200));
    snapshot.acknowledged_target = Some(Target::Power(180));
    let mut capture = Capture::default();
    assert_eq!(
        capture.trainer_baseline("trainer".into(), snapshot, true),
        Err(CaptureError::Lifecycle)
    );
    capture.start("ride".into(), 1000).unwrap();
    let mut invalid = snapshot;
    invalid.generation = 0;
    assert_eq!(
        capture.trainer_baseline("trainer".into(), invalid, true),
        Err(CaptureError::Source)
    );
    capture
        .trainer_baseline("trainer".into(), snapshot, true)
        .unwrap();
    assert!(
        matches!(&capture.events()[1],(2,CaptureEvent::TrainerBaseline{at_ms:1000,snapshot:value,..}) if value.requested_target==Some(Target::Power(200)) && value.acknowledged_target==Some(Target::Power(180)))
    );
    assert!(capture.samples().is_empty());
    assert_eq!(capture.recording().snapshot().elapsed_ms, 0);
    assert_eq!(
        capture.trainer_baseline("trainer".into(), snapshot, true),
        Err(CaptureError::Lifecycle)
    );
    capture
        .trainer_request("trainer".into(), 7, Command::Power(210), 1100)
        .unwrap();
    assert!(matches!(
        capture.events()[2],
        (
            3,
            CaptureEvent::TrainerRequest {
                command: Command::Power(210),
                ..
            }
        )
    ));
    let mut later = Capture::default();
    later.start("ride".into(), 1000).unwrap();
    later.advance(1001).unwrap();
    assert_eq!(
        later.trainer_baseline("trainer".into(), snapshot, true),
        Err(CaptureError::Lifecycle)
    );
}
