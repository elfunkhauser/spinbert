use super::*;
use crate::file_export::write_atomic;
use crate::test_support::field;
use training_core::activity::{MetricValue, Quality};
pub(crate) fn input() -> ExportInput {
    let value = |v, coverage| MetricValue {
        value: v,
        coverage_ms: coverage,
        source_id: "power".into(),
        quality: Quality::Measured,
    };
    ExportInput {
        start_utc_ms: 1_700_000_000_000,
        elapsed_ms: 2500,
        active_ms: 1500,
        samples: vec![
            ActivitySample {
                sequence: 1,
                start_ms: 0,
                end_ms: 250,
                power: Some(value(0.0, 250)),
                heart_rate: None,
                cadence: None,
                speed: None,
                trainer_speed: None,
                distance: None,
            },
            ActivitySample {
                sequence: 2,
                start_ms: 250,
                end_ms: 1000,
                power: Some(value(200.0, 500)),
                heart_rate: Some(value(120.0, 750)),
                cadence: None,
                speed: None,
                trainer_speed: None,
                distance: None,
            },
            ActivitySample {
                sequence: 3,
                start_ms: 2000,
                end_ms: 2500,
                power: Some(value(-10.0, 500)),
                heart_rate: None,
                cadence: None,
                speed: None,
                trainer_speed: None,
                distance: Some(value(0.0, 1500)),
            },
        ],
        timers: vec![
            TimerMark {
                elapsed_ms: 0,
                running: true,
            },
            TimerMark {
                elapsed_ms: 1000,
                running: false,
            },
            TimerMark {
                elapsed_ms: 2000,
                running: true,
            },
            TimerMark {
                elapsed_ms: 2500,
                running: false,
            },
        ],
        sources: vec!["power".into()],
        interrupted: false,
    }
}
#[test]
fn recorded_and_exported_power_keep_each_seconds_effort_with_display_smoothing() {
    use training_core::{
        capture::Capture,
        ftms::{IndoorBikeRecord, PowerSample},
        sources::{Channel, Measurement, SourceId},
    };
    let source = SourceId {
        device_id: "trainer".into(),
        channel: Channel::Ftms,
    };
    let mut capture = Capture::default();
    capture.connect_source(source.clone(), 1, 0).unwrap();
    capture.start("ride".into(), 0).unwrap();
    for (at, watts) in [(0, 100), (1000, 300)] {
        let measurement = Measurement::Ftms(IndoorBikeRecord {
            power: Some(PowerSample {
                watts,
                received_at_ms: at,
            }),
            ..Default::default()
        });
        capture.receive(&source, 1, at, &measurement).unwrap();
    }
    capture.advance(2000).unwrap();
    assert_eq!(capture.sources().three_second_power(), Some(200.0));
    let samples: Vec<_> = capture.samples().iter().cloned().collect();
    assert_eq!(
        samples
            .iter()
            .map(|s| s.power.as_ref().unwrap().value)
            .collect::<Vec<_>>(),
        [100.0, 300.0]
    );
    let fit = encode(&ExportInput {
        elapsed_ms: 2000,
        active_ms: 2000,
        samples,
        timers: vec![
            TimerMark {
                elapsed_ms: 0,
                running: true,
            },
            TimerMark {
                elapsed_ms: 2000,
                running: false,
            },
        ],
        ..input()
    })
    .unwrap();
    let messages = fitparser::from_bytes(&fit.bytes).unwrap();
    let watts: Vec<_> = messages
        .iter()
        .filter(|m| m.kind() == fitparser::profile::MesgNum::Record)
        .map(|record| field(record, "power").unwrap().clone())
        .collect();
    assert_eq!(watts, [100, 300].map(fitparser::Value::UInt16));
}

#[test]
fn independent_reader_checks_crc_records_pause_totals_missing_and_negative_values() {
    let mut source = input();
    source.samples[0].speed = Some(MetricValue {
        value: 1.25,
        coverage_ms: 250,
        source_id: "speed".into(),
        quality: Quality::Estimated,
    });
    source.samples[1].speed = Some(MetricValue {
        value: 3.125,
        coverage_ms: 500,
        source_id: "speed".into(),
        quality: Quality::Estimated,
    });
    source.samples[1].cadence = Some(MetricValue {
        value: 90.5,
        coverage_ms: 500,
        source_id: "cadence".into(),
        quality: Quality::Measured,
    });
    let output = encode(&source).unwrap();
    let messages = fitparser::from_bytes(&output.bytes).unwrap();
    use fitparser::profile::MesgNum;
    let file_id = messages
        .iter()
        .find(|m| m.kind() == MesgNum::FileId)
        .unwrap();
    assert_eq!(
        field(file_id, "product_name"),
        Some(&fitparser::Value::String("Spinbert".into()))
    );
    let records: Vec<_> = messages
        .iter()
        .filter(|m| m.kind() == MesgNum::Record)
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(
        field(records[0], "power"),
        Some(&fitparser::Value::UInt16(133))
    );
    assert_eq!(
        field(records[0], "heart_rate"),
        Some(&fitparser::Value::UInt8(120))
    );
    assert_eq!(
        field(records[0], "cadence"),
        Some(&fitparser::Value::UInt8(91))
    );
    assert_eq!(
        field(records[0], "enhanced_speed"),
        Some(&fitparser::Value::Float64(2.5))
    );
    assert_eq!(field(records[1], "cadence"), None);
    assert_eq!(field(records[1], "enhanced_speed"), None);
    assert_eq!(field(records[0], "distance"), None);
    assert_eq!(field(records[1], "power"), None);
    assert_eq!(
        field(records[1], "distance"),
        Some(&fitparser::Value::Float64(0.0))
    );
    let session = messages
        .iter()
        .find(|m| m.kind() == MesgNum::Session)
        .unwrap();
    assert_eq!(
        field(session, "total_elapsed_time"),
        Some(&fitparser::Value::Float64(2.5))
    );
    assert_eq!(
        field(session, "total_timer_time"),
        Some(&fitparser::Value::Float64(1.5))
    );
    assert_eq!(
        field(session, "avg_power"),
        Some(&fitparser::Value::UInt16(76))
    );
    assert_eq!(
        field(session, "sport"),
        Some(&fitparser::Value::String("cycling".into()))
    );
    assert_eq!(
        field(session, "sub_sport"),
        Some(&fitparser::Value::String("indoor_cycling".into()))
    );
    let events: Vec<_> = messages
        .iter()
        .filter(|m| m.kind() == MesgNum::Event)
        .map(|m| field(m, "event_type").cloned())
        .collect();
    assert_eq!(
        events,
        ["start", "stop_all", "start", "stop_all"]
            .map(|s| Some(fitparser::Value::String(s.into())))
    );
    assert_eq!(
        field(session, "enhanced_avg_speed"),
        Some(&fitparser::Value::Float64(2.5))
    );
    assert!(output.warnings.iter().any(|s| s.contains("estimates")));
    let lap = messages.iter().find(|m| m.kind() == MesgNum::Lap).unwrap();
    assert_eq!(
        field(lap, "message_index"),
        Some(&fitparser::Value::SInt64(0))
    );
    assert_eq!(field(lap, "avg_power"), Some(&fitparser::Value::UInt16(76)));
    assert!(messages.iter().any(|m| m.kind() == MesgNum::Activity));
    assert!(output.warnings.iter().any(|s| s.contains("negative power")));
    let mut damaged = output.bytes;
    damaged[20] ^= 1;
    assert!(fitparser::from_bytes(&damaged).is_err());
}
#[test]
fn atomic_export_preserves_existing_destination_and_invalid_input_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ride.fit");
    std::fs::write(&path, b"existing").unwrap();
    let mut bad = input();
    bad.active_ms = 2000;
    assert!(encode(&bad).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    assert!(write_atomic(&dir.path().join("missing/ride.fit"), b"new", "fit").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    let invalid = dir.path().join("activities.sqlite");
    std::fs::write(&invalid, b"database").unwrap();
    assert!(write_atomic(&invalid, b"new", "fit").is_err());
    assert_eq!(std::fs::read(&invalid).unwrap(), b"database");
    write_atomic(&path, &encode(&input()).unwrap().bytes, "fit").unwrap();
    fitparser::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
    bad = input();
    bad.start_utc_ms = i64::MAX;
    assert!(encode(&bad).is_err());
}

#[tokio::test]
async fn saved_store_exports_completed_and_recovered_recordings_without_mutation() {
    use crate::storage::{ActivityStore, SampleBatch, StoredEvent};
    use training_core::recording::RecordingState;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("activities.sqlite");
    let store = ActivityStore::open(path.clone()).await.unwrap();
    for (id, complete) in [("completed", true), ("interrupted", false)] {
        store.create(id.into(), 1_700_000_000_000).await.unwrap();
        store
            .with_database(move |db| db.source(id, "power", &serde_json::json!({})))
            .await
            .unwrap();
        let mut sample = input().samples[0].clone();
        sample.end_ms = 1000;
        sample.power.as_mut().unwrap().coverage_ms = 1000;
        let mut events = vec![StoredEvent {
            sequence: 1,
            elapsed_ms: 0,
            payload: serde_json::json!({"version":1,"kind":"timer","action":"Started"}),
        }];
        if complete {
            events.push(StoredEvent {
                sequence: 2,
                elapsed_ms: 1000,
                payload: serde_json::json!({"version":1,"kind":"timer","action":"FinishRequested"}),
            });
        }
        store
            .append(
                id.into(),
                SampleBatch {
                    start_utc_ms: None,
                    samples: vec![sample],
                    events,
                    elapsed_ms: 1000,
                    active_ms: 1000,
                    state: if complete {
                        RecordingState::Completed
                    } else {
                        RecordingState::Recording
                    },
                    end_utc_ms: complete.then_some(1_700_000_001_000),
                },
            )
            .await
            .unwrap();
    }
    store.close().await.unwrap();
    let store = ActivityStore::open(path).await.unwrap();
    store.recover().await.unwrap();
    for id in ["completed", "interrupted"] {
        let before = store.activity(id.into()).await.unwrap();
        let samples = store.with_database(move |db| db.samples(id)).await.unwrap();
        let export = store.export_fit(id.into()).await.unwrap();
        let messages = fitparser::from_bytes(&export.bytes).unwrap();
        let record = messages
            .iter()
            .find(|m| m.kind() == fitparser::profile::MesgNum::Record)
            .unwrap();
        assert_eq!(field(record, "power"), Some(&fitparser::Value::UInt16(0)));
        let tcx = store
            .export_activity(id.into(), crate::activity_export::ActivityExportFormat::Tcx)
            .await
            .unwrap();
        let destination = dir.path().join("missing/ride.tcx");
        assert!(write_atomic(&destination, &tcx.bytes, "tcx").is_err());
        assert!(!destination.exists());
        let after = store.activity(id.into()).await.unwrap();
        assert_eq!(before.ride.state, after.ride.state);
        assert_eq!(before.ride.active_ms, after.ride.active_ms);
        assert_eq!(
            samples,
            store.with_database(move |db| db.samples(id)).await.unwrap()
        );
        if id == "interrupted" {
            assert!(export.warnings.iter().any(|s| s.contains("interrupted")));
        }
    }
    store.close().await.unwrap();
}
