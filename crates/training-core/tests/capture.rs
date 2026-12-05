use training_core::{
    activity::summarize,
    capture::{Capture, CaptureError},
    ftms::{IndoorBikeRecord, PowerSample},
    recording::RecordingState,
    sources::{Channel, Measurement, SourceId},
};
fn setup() -> (Capture, SourceId) {
    let mut c = Capture::default();
    let id = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    c.connect_source(id.clone(), 1, 0).unwrap();
    c.start("ride".into(), 0).unwrap();
    (c, id)
}
fn power(watts: i16, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        power: Some(PowerSample {
            watts,
            received_at_ms: at,
        }),
        ..Default::default()
    })
}
#[test]
fn display_power_weights_received_times_in_the_trailing_three_seconds() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    assert_eq!(c.sources().three_second_power(), Some(100.0));
    c.receive(&id, 1, 200, &power(300, 200)).unwrap();
    c.receive_at(&id, 1, 1200, 1350, &power(200, 1200)).unwrap();
    c.advance(3200).unwrap();
    // The window covers 1 s at 300 W and 2 s at 200 W.
    assert!((c.sources().three_second_power().unwrap() - 700.0 / 3.0).abs() < 1e-9);
    // The recorder still uses its own one-second coverage bins.
    assert_eq!(c.samples()[0].power.as_ref().unwrap().value, 260.0);
}

#[test]
fn display_power_starts_fresh_after_gaps_source_changes_and_pause() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(300, 0)).unwrap();
    c.advance(3000).unwrap();
    assert_eq!(c.sources().three_second_power(), None);
    c.receive(&id, 1, 3100, &power(0, 3100)).unwrap();
    assert_eq!(c.sources().three_second_power(), Some(0.0));
    c.pause(3200).unwrap();
    c.receive(&id, 1, 3300, &power(400, 3300)).unwrap();
    c.resume(3400).unwrap();
    assert_eq!(c.sources().three_second_power(), None);
    c.receive(&id, 1, 3500, &power(100, 3500)).unwrap();
    assert_eq!(c.sources().three_second_power(), Some(100.0));
    c.disconnect_source(&id, 1, 3600).unwrap();
    assert_eq!(c.sources().three_second_power(), None);
    c.connect_source(id.clone(), 2, 3700).unwrap();
    c.receive(&id, 2, 3700, &power(50, 3700)).unwrap();
    assert_eq!(c.sources().three_second_power(), Some(50.0));
}

#[test]
fn notifications_are_time_weighted_not_count_weighted() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    c.receive(&id, 1, 250, &power(200, 250)).unwrap();
    c.advance(1000).unwrap();
    assert_eq!(c.samples().len(), 1);
    assert_eq!(c.samples()[0].power.as_ref().unwrap().value, 175.0);
    assert_eq!(c.samples()[0].power.as_ref().unwrap().coverage_ms, 1000);
}
#[test]
fn one_sensor_can_reconnect_200_times_during_a_recording() {
    let (mut c, id) = setup();
    for generation in 1..=201 {
        let start = (generation - 1) * 1000;
        if generation > 1 {
            c.disconnect_source(&id, generation - 1, start).unwrap();
            c.connect_source(id.clone(), generation, start).unwrap();
        }
        c.receive(&id, generation, start, &power(183, start))
            .unwrap();
        let end = start + 1000;
        c.checkpoint(end).unwrap();
        let sample = c.samples().back().unwrap();
        assert_eq!(sample.sequence, generation);
        assert_eq!(sample.power.as_ref().unwrap().value, 183.0);
        c.acknowledge(
            "ride",
            sample.sequence,
            c.events().back().unwrap().0,
            end,
            end,
            false,
        )
        .unwrap();
    }
    assert_eq!(c.recording().snapshot().state, RecordingState::Recording);
    assert_eq!(c.source_ids().len(), 201);
}
#[test]
fn measured_zero_pause_and_expiry_preserve_coverage() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(0, 0)).unwrap();
    c.receive(&id, 1, 500, &power(200, 500)).unwrap();
    c.pause(1000).unwrap();
    assert_eq!(c.samples()[0].power.as_ref().unwrap().value, 100.0);
    c.advance(2000).unwrap();
    assert_eq!(c.samples().len(), 1);
    c.resume(2000).unwrap();
    c.advance(3500).unwrap();
    assert_eq!(c.samples()[1].power.as_ref().unwrap().coverage_ms, 1000);
    assert_eq!(c.samples()[2].power.as_ref().unwrap().coverage_ms, 500);
    c.finish(4000).unwrap();
    assert!(c.samples().back().unwrap().power.is_none());
    assert_eq!(c.recording().snapshot().active_ms, 3000);
    let saved_samples: Vec<_> = c.samples().iter().cloned().collect();
    assert_eq!(c.summary().metrics, summarize(&saved_samples).unwrap());
    assert!((c.summary().work_kj().unwrap() - 0.4).abs() < 1e-12);
}
#[test]
fn redundant_resume_preserves_the_open_fragment_for_saving() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(180, 0)).unwrap();
    c.pause(100).unwrap();
    c.resume(200).unwrap();
    c.advance(400).unwrap();
    let before = c.recording().snapshot();
    let events = c.events().clone();

    c.resume(600).unwrap();
    assert_eq!(c.recording().snapshot(), before);
    assert_eq!(c.events(), &events);
    c.finish(800).unwrap();
    let sample = c.samples().back().unwrap();
    sample.validate().unwrap();
    assert_eq!((sample.start_ms, sample.end_ms), (200, 800));
    assert_eq!(sample.power.as_ref().unwrap().coverage_ms, 600);
}
#[test]
fn finish_seals_the_last_accepted_boundary_if_source_expiry_cannot_be_queued() {
    use training_core::{capture::MAX_EVENTS, ftms::procedure::Command};

    let (mut c, source) = setup();
    c.receive(&source, 1, 0, &power(180, 0)).unwrap();
    c.advance(500).unwrap();
    while c.events().len() < MAX_EVENTS - 1 {
        c.trainer_request("trainer".into(), 1, Command::Stop, 500)
            .unwrap();
    }

    c.finish(4000).unwrap();
    assert_eq!(c.events().len(), MAX_EVENTS);
    assert_eq!(c.recording().snapshot().elapsed_ms, 500);
    assert_eq!(c.samples().len(), 1);
    let sample = &c.samples()[0];
    sample.validate().unwrap();
    assert_eq!((sample.start_ms, sample.end_ms), (0, 500));
}
#[test]
fn budget_interrupt_does_not_grow_and_ack_cannot_claim_future_data() {
    let (mut c, _) = setup();
    assert_eq!(c.advance(10_000), Err(CaptureError::BufferFull));
    c.interrupt(10_000).unwrap();
    assert_eq!(c.recording().snapshot().state, RecordingState::Interrupted);
    let len = c.samples().len();
    c.advance(20_000).unwrap();
    assert_eq!(c.samples().len(), len);
    assert_eq!(
        c.acknowledge("wrong", 0, 0, 0, 0, false),
        Err(CaptureError::InvalidAcknowledgement)
    );
}
#[test]
fn finish_stays_unsaved_until_matching_commit_and_duplicate_finish_is_harmless() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    c.finish(1250).unwrap();
    let len = c.samples().len();
    c.finish(1300).unwrap();
    assert_eq!(c.samples().len(), len);
    assert_eq!(c.recording().snapshot().state, RecordingState::Finishing);
    let event = c.events().back().unwrap().0;
    let seq = c.samples().back().unwrap().sequence;
    c.acknowledge("ride", seq, event, 1250, 1250, true).unwrap();
    assert!(c.samples().is_empty());
    assert_eq!(c.recording().snapshot().state, RecordingState::Completed);
    assert_eq!(c.summary().work_kj(), Some(0.125));
    c.start("next-ride".into(), 1300).unwrap();
    assert_eq!(c.summary().metrics, [None; 4]);
    assert_eq!(c.summary().work_kj(), None);
}
#[test]
fn checkpoints_seal_partial_fragments_without_moving_one_second_grid() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    c.checkpoint(1100).unwrap();
    assert_eq!(c.samples().len(), 2);
    assert_eq!(c.samples()[1].start_ms, 1000);
    assert_eq!(c.samples()[1].end_ms, 1100);
    let event = c.events().back().unwrap().0;
    c.acknowledge("ride", 2, event, 1100, 1100, false).unwrap();
    c.advance(2000).unwrap();
    assert_eq!(c.samples()[0].start_ms, 1100);
    assert_eq!(c.samples()[0].end_ms, 2000);
    assert_eq!(c.samples()[0].power.as_ref().unwrap().coverage_ms, 900);
}
#[test]
fn received_counter_endpoint_updates_only_not_yet_submitted_fragments() {
    let (mut c, id) = setup();
    let distance = |value, at| {
        Measurement::Ftms(IndoorBikeRecord {
            distance: Some(training_core::ftms::MetricSample {
                value,
                received_at_ms: at,
                quality: training_core::activity::Quality::Estimated,
            }),
            ..Default::default()
        })
    };
    c.receive(&id, 1, 0, &distance(1000.0, 0)).unwrap();
    c.receive(&id, 1, 1000, &distance(1010.0, 1000)).unwrap();
    assert_eq!(c.samples()[0].distance.as_ref().unwrap().value, 10.0);
    c.checkpoint(1000).unwrap();
    let prior = c.samples()[0].clone();
    c.receive(&id, 1, 1000, &distance(1020.0, 1000)).unwrap();
    assert_eq!(c.samples()[0], prior);
}

#[test]
fn delayed_notifications_keep_their_original_expiry() {
    let (mut c, id) = setup();
    c.receive_at(&id, 1, 0, 2500, &power(100, 0)).unwrap();
    c.advance(3500).unwrap();
    c.finish(4000).unwrap();
    let covered: u64 = c
        .samples()
        .iter()
        .filter_map(|s| s.power.as_ref())
        .map(|p| p.coverage_ms)
        .sum();
    assert_eq!(covered, 500);
    assert!(c.samples().back().unwrap().power.is_none());
}
#[test]
fn invalid_final_ack_does_not_discard_pending_facts() {
    let (mut c, _) = setup();
    c.checkpoint(1500).unwrap();
    let samples = c.samples().clone();
    let events = c.events().clone();
    assert_eq!(
        c.acknowledge("ride", 2, events.back().unwrap().0, 1500, 1500, true),
        Err(CaptureError::InvalidAcknowledgement)
    );
    assert_eq!(c.samples(), &samples);
    assert_eq!(c.events(), &events);
    assert_eq!(c.persisted_elapsed_ms(), 0);
}

#[test]
fn large_clock_jump_stops_at_the_buffer_limit_without_accepting_unknown_time() {
    let (mut c, _) = setup();
    assert_eq!(c.advance(60_000), Err(CaptureError::BufferFull));
    c.interrupt(60_000).unwrap();
    assert_eq!(c.recording().snapshot().elapsed_ms, 10_000);
    assert_eq!(c.samples().back().unwrap().end_ms, 10_000);
    assert_eq!(
        c.events().back().unwrap().1,
        training_core::capture::CaptureEvent::Timer(training_core::recording::RecordingEvent {
            kind: training_core::recording::RecordingEventKind::Interrupted,
            snapshot: c.recording().snapshot(),
        })
    );
}

#[test]
fn system_sleep_seals_known_partial_sample_and_preserves_old_ack_budget() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    c.checkpoint(1000).unwrap();
    let frozen_event = c.events().back().unwrap().0;
    let frozen_budget = c.budget_elapsed_ms();
    c.advance(1250).unwrap();
    c.system_sleep(61_000, 59_750).unwrap();
    assert_eq!(c.recording().snapshot().state, RecordingState::Paused);
    assert_eq!(
        c.recording().snapshot().activity_id.as_deref(),
        Some("ride")
    );
    assert_eq!(c.recording().snapshot().elapsed_ms, 61_000);
    assert_eq!(c.recording().snapshot().active_ms, 1250);
    assert_eq!(c.budget_elapsed_ms(), 1250);
    assert_eq!(c.samples().len(), 2);
    assert_eq!(
        (c.samples()[1].start_ms, c.samples()[1].end_ms),
        (1000, 1250)
    );
    assert_eq!(c.samples()[1].power.as_ref().unwrap().coverage_ms, 250);
    let timers: Vec<_> = c
        .events()
        .iter()
        .filter_map(|(_, event)| match event {
            training_core::capture::CaptureEvent::Timer(event) => {
                Some((event.kind, event.snapshot.elapsed_ms))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        timers,
        vec![
            (training_core::recording::RecordingEventKind::Started, 0),
            (training_core::recording::RecordingEventKind::Paused, 1250),
            (training_core::recording::RecordingEventKind::Gap, 61_000),
        ]
    );
    c.acknowledge("ride", 1, frozen_event, 1000, frozen_budget, false)
        .unwrap();
    assert_eq!(c.persisted_elapsed_ms(), 1000);
    assert_eq!(c.samples().len(), 1);
    c.advance(70_749).unwrap();
    assert_eq!(c.advance(70_750), Err(CaptureError::BufferFull));
    assert_eq!(c.samples().len(), 1);
}

#[test]
fn same_millisecond_sleep_pauses_and_invalidates_once() {
    for manually_paused in [false, true] {
        let (mut c, id) = setup();
        c.receive(&id, 1, 0, &power(100, 0)).unwrap();
        c.advance(500).unwrap();
        if manually_paused {
            c.pause(500).unwrap();
        }
        c.system_sleep(500, 0).unwrap();
        assert_eq!(c.recording().snapshot().state, RecordingState::Paused);
        assert_eq!(c.recording().snapshot().elapsed_ms, 500);
        assert_eq!(c.recording().snapshot().active_ms, 500);
        assert_eq!(
            c.recording().snapshot().activity_id.as_deref(),
            Some("ride")
        );
        assert_eq!(c.budget_elapsed_ms(), 500);
        assert_eq!(c.samples().len(), 1);
        assert_eq!(c.samples()[0].power.as_ref().unwrap().coverage_ms, 500);
        assert!(c.selection().unwrap().metrics.iter().all(Option::is_none));
        let timers: Vec<_> = c
            .events()
            .iter()
            .filter_map(|(_, event)| match event {
                training_core::capture::CaptureEvent::Timer(event) => Some(event.kind),
                _ => None,
            })
            .collect();
        assert_eq!(
            timers,
            vec![
                training_core::recording::RecordingEventKind::Started,
                training_core::recording::RecordingEventKind::Paused,
                training_core::recording::RecordingEventKind::Gap,
            ]
        );
        let events = c.events().clone();
        let samples = c.samples().clone();
        c.system_sleep(500, 0).unwrap();
        assert_eq!(c.events(), &events);
        assert_eq!(c.samples(), &samples);
        c.receive_at(&id, 1, 500, 99_000, &power(900, 500)).unwrap();
        assert_eq!(c.now_ms(), 500);
        c.system_sleep(60_500, 60_000).unwrap();
        assert_eq!(c.recording().snapshot().elapsed_ms, 60_500);
        assert_eq!(c.recording().snapshot().active_ms, 500);
        assert_eq!(c.budget_elapsed_ms(), 500);
        assert_eq!(c.samples(), &samples);
    }
}

#[test]
fn repeated_sleep_while_paused_does_not_duplicate_pause_or_accrue_sleep_budget() {
    let (mut c, _) = setup();
    c.pause(1000).unwrap();
    c.system_sleep(61_000, 60_000).unwrap();
    let events = c.events().clone();
    c.system_sleep(61_000, 60_000).unwrap();
    assert_eq!(c.events(), &events);
    c.system_sleep(121_000, 59_500).unwrap();
    assert_eq!(c.recording().snapshot().active_ms, 1000);
    assert_eq!(c.recording().snapshot().elapsed_ms, 121_000);
    assert_eq!(c.budget_elapsed_ms(), 1500);
    assert_eq!(c.samples().len(), 1);
    assert_eq!(
        c.events()
            .iter()
            .filter(|(_, event)| matches!(event,
                training_core::capture::CaptureEvent::Timer(event)
                    if event.kind == training_core::recording::RecordingEventKind::Paused
            ))
            .count(),
        1
    );
    c.finish(121_000).unwrap();
    assert_eq!(c.recording().snapshot().state, RecordingState::Finishing);
}

#[test]
fn awake_paused_time_still_hits_the_loss_limit_without_catchup_fragments() {
    let (mut c, _) = setup();
    c.pause(1000).unwrap();
    assert_eq!(c.advance(3_600_000), Err(CaptureError::BufferFull));
    assert_eq!(c.recording().snapshot().elapsed_ms, 10_000);
    assert_eq!(c.recording().snapshot().active_ms, 1000);
    assert_eq!(c.budget_elapsed_ms(), 10_000);
    assert_eq!(c.samples().len(), 1);
}

#[test]
fn budget_acknowledgements_reject_future_regressing_or_impossible_coordinates() {
    let (mut c, _) = setup();
    c.checkpoint(1000).unwrap();
    let event = c.events().back().unwrap().0;
    assert_eq!(
        c.acknowledge("ride", 1, event, 1000, 1001, false),
        Err(CaptureError::InvalidAcknowledgement)
    );
    assert_eq!(
        c.acknowledge("ride", 0, 0, 0, 1, false),
        Err(CaptureError::InvalidAcknowledgement)
    );
    c.acknowledge("ride", 1, event, 1000, 1000, false).unwrap();
    assert_eq!(
        c.acknowledge("ride", 1, event, 1000, 999, false),
        Err(CaptureError::InvalidAcknowledgement)
    );
    assert_eq!(c.persisted_elapsed_ms(), 1000);
}

#[test]
fn sleep_resume_requires_new_receipts_and_does_not_carry_paused_power() {
    let (mut c, id) = setup();
    c.receive(&id, 1, 0, &power(100, 0)).unwrap();
    c.advance(500).unwrap();
    c.system_sleep(60_500, 60_000).unwrap();
    c.receive_at(&id, 1, 60_500, 99_000, &power(900, 60_500))
        .unwrap();
    assert_eq!(c.now_ms(), 60_500);
    c.connect_source(id.clone(), 2, 60_501).unwrap();
    c.receive(&id, 2, 60_502, &power(200, 60_502)).unwrap();
    c.resume(60_503).unwrap();
    assert!(c.selection().unwrap().metrics[0].is_none());
    c.receive_at(&id, 2, 60_503, 60_504, &power(900, 60_503))
        .unwrap();
    assert_eq!(c.now_ms(), 60_503);
    c.receive(&id, 2, 60_600, &power(300, 60_600)).unwrap();
    c.advance(61_000).unwrap();
    assert_eq!(
        c.samples().back().unwrap().power.as_ref().unwrap().value,
        300.0
    );
    assert_eq!(
        c.samples()
            .back()
            .unwrap()
            .power
            .as_ref()
            .unwrap()
            .coverage_ms,
        400
    );
}

#[test]
fn sleep_reserves_all_events_before_sealing_known_data() {
    for free_events in [1, 2, 3] {
        let (mut c, id) = setup();
        let other = SourceId {
            device_id: "other".into(),
            channel: Channel::Ftms,
        };
        c.connect_source(other.clone(), 1, 0).unwrap();
        c.receive(&id, 1, 0, &power(100, 0)).unwrap();
        c.receive(&other, 1, 0, &power(200, 0)).unwrap();
        let target = training_core::capture::MAX_EVENTS - 1 - free_events;
        while c.events().len() < target {
            let current = &c.selection().unwrap().metrics[0]
                .as_ref()
                .unwrap()
                .source
                .id;
            let preferred = if current == &id {
                other.clone()
            } else {
                id.clone()
            };
            c.set_preferences(training_core::sources::Metric::Power, vec![preferred], 0)
                .unwrap();
        }
        c.advance(500).unwrap();
        let snapshot = c.recording().snapshot();
        let samples = c.samples().clone();
        let events = c.events().clone();
        let selection = c.selection().cloned();
        let power = selection.as_ref().unwrap().metrics[0]
            .as_ref()
            .unwrap()
            .sample
            .value;
        if free_events < 3 {
            assert_eq!(
                c.system_sleep(60_500, 60_000),
                Err(CaptureError::BufferFull)
            );
            assert_eq!(c.recording().snapshot(), snapshot);
            assert_eq!(c.now_ms(), 500);
            assert_eq!(c.budget_elapsed_ms(), 500);
            assert_eq!(c.samples(), &samples);
            assert_eq!(c.events(), &events);
            assert_eq!(c.selection(), selection.as_ref());
            c.checkpoint(500).unwrap();
            let saved = c.samples().back().unwrap().power.as_ref().unwrap();
            assert_eq!((saved.value, saved.coverage_ms), (power, 500));
        } else {
            c.system_sleep(60_500, 60_000).unwrap();
            assert_eq!(c.recording().snapshot().state, RecordingState::Paused);
            assert_eq!(c.events().len(), training_core::capture::MAX_EVENTS - 1);
            c.interrupt(60_500).unwrap();
            assert_eq!(c.events().len(), training_core::capture::MAX_EVENTS);
        }
    }
}

#[test]
fn interrupted_distance_excludes_unknown_time_after_last_capture_observation() {
    let (mut c, id) = setup();
    c.receive(
        &id,
        1,
        0,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(training_core::ftms::MetricSample {
                value: 10.0,
                received_at_ms: 0,
                quality: training_core::activity::Quality::Estimated,
            }),
            ..Default::default()
        }),
    )
    .unwrap();
    c.advance(1_000).unwrap();
    c.interrupt(9_000).unwrap();
    assert_eq!(c.selection().unwrap().distance.meters, 10.0);
    assert_eq!(
        c.samples().back().unwrap().distance.as_ref().unwrap().value,
        10.0
    );
}

#[test]
fn prepared_workout_bindings_use_the_canonical_acknowledgement_and_reserved_interruption_slot() {
    use training_core::capture::{CaptureEvent, MAX_EVENTS, WorkoutDeviceBinding};
    assert!(WorkoutDeviceBinding::new("execution".into(), "trainer".into(), 0).is_err());
    assert!(WorkoutDeviceBinding::new("".into(), "trainer".into(), 2).is_err());
    assert!(WorkoutDeviceBinding::new("execution".into(), " ".into(), 2).is_err());
    let binding = WorkoutDeviceBinding::new("execution".into(), "trainer".into(), 2).unwrap();
    let mut capture = Capture::default();
    assert_eq!(
        capture.prepare_workout_binding(binding.clone()),
        Err(CaptureError::Lifecycle)
    );
    capture.start("ride".into(), 10).unwrap();
    assert_eq!(capture.prepare_workout_binding(binding.clone()), Ok(2));
    assert_eq!(capture.persisted_event_sequence(), 0);
    assert!(
        matches!(&capture.events()[1].1,CaptureEvent::WorkoutBinding {at_ms:10,binding} if binding.generation()==2 && binding.device_id()=="trainer")
    );
    capture.acknowledge("ride", 0, 2, 0, 0, false).unwrap();
    assert_eq!(capture.persisted_event_sequence(), 2);
    assert!(capture.events().is_empty());
    for _ in 0..MAX_EVENTS - 1 {
        capture.prepare_workout_binding(binding.clone()).unwrap();
    }
    let before = capture.events().clone();
    assert_eq!(
        capture.prepare_workout_binding(binding),
        Err(CaptureError::BufferFull)
    );
    assert_eq!(capture.events(), &before);
    capture.interrupt(10).unwrap();
    assert_eq!(capture.events().len(), MAX_EVENTS);
}
