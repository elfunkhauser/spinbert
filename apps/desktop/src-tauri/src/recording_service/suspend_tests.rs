use super::*;
use fitparser::{Value, profile::MesgNum};
use rusqlite::Connection;
use training_core::{
    capture::CaptureError,
    ftms::{IndoorBikeRecord, PowerSample},
    recording::RecordingEventKind,
};

fn recording() -> (Capture, SourceId) {
    let mut capture = Capture::default();
    let source = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    capture.connect_source(source.clone(), 1, 0).unwrap();
    capture.start("sleep-ride".into(), 0).unwrap();
    capture.receive(&source, 1, 0, &power(100, 0)).unwrap();
    (capture, source)
}

fn power(watts: i16, at_ms: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        power: Some(PowerSample {
            watts,
            received_at_ms: at_ms,
        }),
        ..Default::default()
    })
}

#[test]
fn wake_requires_reconnection_fresh_data_and_a_later_resume_request() {
    let (mut capture, source) = recording();
    let mut wake = WakeBoundary::new(&Shared::default());
    capture.advance(1250).unwrap();
    wake.system_sleep(601_250, 600_000, &mut capture).unwrap();
    assert_eq!(
        capture.recording().snapshot().activity_id.as_deref(),
        Some("sleep-ride")
    );
    assert_eq!(capture.recording().snapshot().state, RecordingState::Paused);
    assert_eq!(capture.recording().snapshot().active_ms, 1250);
    assert_eq!(capture.samples().back().unwrap().end_ms, 1250);
    assert_eq!(wake.pause_reason(&capture), Some(PauseReason::SystemSleep));
    assert!(!wake.accepts(601_249));
    assert!(!wake.accepts(601_250));
    assert!(!wake.may_resume(601_251, capture.now_ms(), &capture));

    capture
        .receive(&source, 1, 601_251, &power(999, 601_251))
        .unwrap();
    assert!(
        capture
            .selection()
            .unwrap()
            .metrics
            .iter()
            .all(Option::is_none)
    );
    assert!(capture.connect_source(source.clone(), 1, 601_252).is_err());
    capture.advance(601_252).unwrap();
    capture.connect_source(source.clone(), 2, 601_252).unwrap();
    capture
        .receive(&source, 2, 601_253, &power(999, 601_249))
        .unwrap();
    assert!(!wake.may_resume(601_253, capture.now_ms(), &capture));
    capture
        .receive(&source, 2, 601_254, &power(200, 601_254))
        .unwrap();
    assert!(!wake.may_resume(601_250, capture.now_ms(), &capture));
    assert!(!wake.may_resume(601_253, capture.now_ms(), &capture));
    assert!(wake.may_resume(601_254, capture.now_ms(), &capture));
    capture.advance(604_254).unwrap();
    assert!(!wake.may_resume(604_254, capture.now_ms(), &capture));
    capture
        .receive(&source, 2, 604_255, &power(200, 604_255))
        .unwrap();
    assert!(wake.may_resume(604_255, capture.now_ms(), &capture));
    capture.resume(604_255).unwrap();
    wake.clear_pause();
    assert_eq!(wake.pause_reason(&capture), None);
    assert!(!wake.accepts(601_250));
}

#[test]
fn repeated_sleep_preserves_manual_pause_and_duplicate_observation_is_harmless() {
    let (mut capture, _) = recording();
    let mut wake = WakeBoundary::new(&Shared::default());
    capture.pause(1000).unwrap();
    wake.system_sleep(61_000, 60_000, &mut capture).unwrap();
    let events = capture.events().clone();
    wake.system_sleep(61_000, 60_000, &mut capture).unwrap();
    assert_eq!(capture.events(), &events);
    wake.system_sleep(121_000, 60_000, &mut capture).unwrap();
    let timers: Vec<_> = capture
        .events()
        .iter()
        .filter_map(|(_, event)| match event {
            CaptureEvent::Timer(event) => Some(event.kind),
            CaptureEvent::Source(_)
            | CaptureEvent::DistanceMethod { .. }
            | CaptureEvent::Workout { .. }
            | CaptureEvent::WorkoutBinding { .. }
            | CaptureEvent::TrainerRequest { .. }
            | CaptureEvent::TrainerBaseline { .. } => None,
        })
        .collect();
    assert_eq!(
        timers,
        [
            RecordingEventKind::Started,
            RecordingEventKind::Paused,
            RecordingEventKind::Gap,
            RecordingEventKind::Gap
        ]
    );
    assert_eq!(capture.recording().snapshot().elapsed_ms, 121_000);
    assert_eq!(capture.recording().snapshot().active_ms, 1000);
    assert_eq!(capture.budget_elapsed_ms(), 1000);
    assert_eq!(capture.samples().len(), 1);
    assert!(!wake.accepts(121_000));
    assert_eq!(capture.recording().snapshot().state, RecordingState::Paused);
    assert_eq!(wake.pause_reason(&capture), Some(PauseReason::SystemSleep));
    assert!(!wake.may_resume(121_001, capture.now_ms(), &capture));
}

#[test]
fn sleep_does_not_forgive_an_awake_writer_failure() {
    let (mut capture, _) = recording();
    let mut wake = WakeBoundary::new(&Shared::default());
    capture.advance(9000).unwrap();
    wake.system_sleep(3_609_000, 3_600_000, &mut capture)
        .unwrap();
    assert_eq!(capture.recording().snapshot().state, RecordingState::Paused);
    assert_eq!(capture.budget_elapsed_ms(), 9000);
    capture.advance(3_609_999).unwrap();
    assert_eq!(capture.advance(3_610_000), Err(CaptureError::BufferFull));
    assert_eq!(capture.samples().len(), 9);
    assert_eq!(capture.recording().snapshot().active_ms, 9000);
}

#[tokio::test]
async fn sleep_keeps_frozen_ack_partial_data_and_one_exportable_ride_after_write_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sleep.sqlite");
    let store = Arc::new(ActivityStore::open(path.clone()).await.unwrap());
    store
        .create("sleep-ride".into(), 1_700_000_000_000)
        .await
        .unwrap();
    let (mut capture, source) = recording();
    let mut wake = WakeBoundary::new(&Shared::default());
    capture.checkpoint(1000).unwrap();
    let (batch, sources) = prepared(&capture, None, None);
    let first = launch(
        store.clone(),
        "sleep-ride".into(),
        batch,
        sources,
        capture.budget_elapsed_ms(),
        0,
    );
    capture
        .receive(&source, 1, 1500, &power(200, 1500))
        .unwrap();
    capture.advance(1750).unwrap();
    wake.system_sleep(3_601_750, 3_600_000, &mut capture)
        .unwrap();
    let partial = capture.samples().back().unwrap().clone();
    assert_eq!((partial.start_ms, partial.end_ms), (1000, 1750));
    assert_eq!(partial.power.as_ref().unwrap().coverage_ms, 750);
    assert_eq!(capture.recording().snapshot().elapsed_ms, 3_601_750);
    assert_eq!(capture.recording().snapshot().active_ms, 1750);
    let saved = first.task.await.unwrap().unwrap();
    capture
        .acknowledge(
            &saved.activity_id,
            saved.sample_sequence,
            saved.event_sequence,
            saved.elapsed_ms,
            first.budget_through_ms,
            false,
        )
        .unwrap();
    assert_eq!(capture.persisted_elapsed_ms(), 1000);
    assert_eq!(capture.samples().front(), Some(&partial));
    assert_eq!(wake.pause_reason(&capture), Some(PauseReason::SystemSleep));

    let observer = Connection::open(&path).unwrap();
    observer.execute_batch("CREATE TRIGGER fail_sleep BEFORE UPDATE ON activities WHEN NEW.elapsed_ms > 1000 BEGIN SELECT RAISE(ABORT,'injected sleep write failure'); END;").unwrap();
    capture.checkpoint(capture.now_ms()).unwrap();
    let pending_samples = capture.samples().clone();
    let pending_events = capture.events().clone();
    let (batch, sources) = prepared(&capture, None, None);
    let failed = launch(
        store.clone(),
        "sleep-ride".into(),
        batch,
        sources,
        capture.budget_elapsed_ms(),
        0,
    );
    assert!(failed.task.await.unwrap().is_err());
    assert_eq!(capture.samples(), &pending_samples);
    assert_eq!(capture.events(), &pending_events);
    assert_eq!(capture.persisted_elapsed_ms(), 1000);
    observer.execute_batch("DROP TRIGGER fail_sleep;").unwrap();
    let retry = launch(
        store.clone(),
        "sleep-ride".into(),
        failed.batch,
        failed.sources,
        failed.budget_through_ms,
        0,
    );
    let saved = retry.task.await.unwrap().unwrap();
    capture
        .acknowledge(
            &saved.activity_id,
            saved.sample_sequence,
            saved.event_sequence,
            saved.elapsed_ms,
            retry.budget_through_ms,
            false,
        )
        .unwrap();
    let status = project(
        &capture,
        &None,
        0,
        "healthy",
        "active",
        wake.pause_reason(&capture),
        true,
    );
    assert_eq!(status.state, "paused");
    assert_eq!(status.pause_reason, Some(PauseReason::SystemSleep));
    assert!(status.suspend_observation_available);
    assert_eq!(status.storage, "healthy");
    assert_eq!(status.activity_id.as_deref(), Some("sleep-ride"));

    capture.advance(3_601_760).unwrap();
    capture
        .connect_source(source.clone(), 2, 3_601_760)
        .unwrap();
    capture
        .receive(&source, 2, 3_601_770, &power(250, 3_601_770))
        .unwrap();
    capture.advance(3_601_780).unwrap();
    assert!(wake.may_resume(3_601_780, capture.now_ms(), &capture));
    capture.resume(3_601_780).unwrap();
    wake.clear_pause();
    capture
        .receive(&source, 2, 3_601_790, &power(300, 3_601_790))
        .unwrap();
    capture.finish(3_602_780).unwrap();
    capture.checkpoint(capture.now_ms()).unwrap();
    let (batch, sources) = prepared(&capture, Some(1_700_003_602_780), None);
    let finished = launch(
        store.clone(),
        "sleep-ride".into(),
        batch,
        sources,
        capture.budget_elapsed_ms(),
        0,
    );
    let saved = finished.task.await.unwrap().unwrap();
    capture
        .acknowledge(
            &saved.activity_id,
            saved.sample_sequence,
            saved.event_sequence,
            saved.elapsed_ms,
            finished.budget_through_ms,
            true,
        )
        .unwrap();
    assert_eq!(
        capture.recording().snapshot().state,
        RecordingState::Completed
    );
    assert_eq!(capture.recording().snapshot().active_ms, 2750);
    assert!(capture.samples().is_empty());
    assert!(capture.events().is_empty());
    assert_eq!(store.rides(0).await.unwrap().len(), 1);
    let samples = store
        .with_database(|db| db.samples("sleep-ride"))
        .await
        .unwrap();
    assert_eq!(samples[1], partial);
    assert!(
        samples
            .iter()
            .all(|sample| sample.end_ms <= 1750 || sample.start_ms >= 3_601_780)
    );
    assert_eq!(
        samples
            .iter()
            .filter_map(|sample| sample.power.as_ref())
            .map(|power| power.coverage_ms)
            .sum::<u64>(),
        2740
    );
    let fit = store.export_fit("sleep-ride".into()).await.unwrap();
    let messages = fitparser::from_bytes(&fit.bytes).unwrap();
    let session = messages
        .iter()
        .find(|message| message.kind() == MesgNum::Session)
        .unwrap();
    let field = |name: &str| {
        session
            .fields()
            .iter()
            .find(|field| field.name() == name)
            .map(|field| field.value())
    };
    assert_eq!(field("total_elapsed_time"), Some(&Value::Float64(3602.78)));
    assert_eq!(field("total_timer_time"), Some(&Value::Float64(2.75)));
    let timer_events: Vec<_> = messages
        .iter()
        .filter(|message| message.kind() == MesgNum::Event)
        .map(|message| {
            message
                .fields()
                .iter()
                .find(|field| field.name() == "event_type")
                .unwrap()
                .value()
                .clone()
        })
        .collect();
    assert_eq!(
        timer_events,
        [
            Value::String("start".into()),
            Value::String("stop_all".into()),
            Value::String("start".into()),
            Value::String("stop_all".into())
        ]
    );
    let record_seconds: Vec<_> = messages
        .iter()
        .filter(|message| message.kind() == MesgNum::Record)
        .map(|message| {
            let timestamp = message
                .fields()
                .iter()
                .find(|field| field.name() == "timestamp")
                .unwrap()
                .value();
            let Value::Timestamp(timestamp) = timestamp else {
                panic!("FIT record timestamp missing")
            };
            timestamp.timestamp()
        })
        .collect();
    assert_eq!(
        record_seconds,
        [1_700_000_001, 1_700_000_001, 1_700_003_602, 1_700_003_602]
    );
    store.close().await.unwrap();
}

#[tokio::test]
#[cfg(any(target_os = "macos", windows))]
async fn display_sleep_guard_is_active_only_during_a_ride() {
    let (_directory, service) = crate::test_support::service().await;
    assert!(service.action(Action::Pause).await.is_err());
    let idle = service.status();
    assert_eq!(idle.state, "idle");
    assert_eq!(idle.sleep_prevention, "active");
    let recording = service
        .action(Action::Start {
            activity_id: "guard-ride".into(),
            start_utc_ms: 1_700_000_000_000,
        })
        .await
        .unwrap();
    assert_eq!(recording.sleep_prevention, "active_with_display");
    let paused = service.action(Action::Pause).await.unwrap();
    assert_eq!(paused.state, "paused");
    assert_eq!(paused.sleep_prevention, "active_with_display");
    let completed = service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_001_000,
        })
        .await
        .unwrap();
    assert_eq!(completed.state, "completed");
    assert_eq!(completed.sleep_prevention, "active");
    service.store.as_ref().unwrap().close().await.unwrap();
}

#[tokio::test]
async fn start_prepared_before_sleep_is_rejected_after_the_sleep_boundary() {
    let mut capture = Capture::default();
    let mut wake = WakeBoundary::new(&Shared::default());
    let (reply, _receiver) = oneshot::channel();
    let pending = StartFlight {
        task: tokio::spawn(async { Ok(StartPreparation::Created) }),
        activity_id: "pending".into(),
        start_utc_ms: 1000,
        requested_at_ms: 10,
        reply,
        cancelled: false,
    };
    assert!(pending.cancellation_reason(&wake).is_none());
    wake.system_sleep(1000, 500, &mut capture).unwrap();
    assert_eq!(
        pending.cancellation_reason(&wake),
        Some("Recording start was cancelled by system sleep. Start again when ready.")
    );
    pending.task.abort();
}
