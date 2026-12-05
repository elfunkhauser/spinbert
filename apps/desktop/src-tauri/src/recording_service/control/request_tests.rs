use super::{dispatch_tests::Rig, *};
use crate::{
    recording_service::{Action, SourceInput},
    trainer_command::TrainerCommand,
};
use rusqlite::Connection;
use training_core::{
    capture::MAX_EVENTS,
    ftms::{IndoorBikeRecord, PowerSample},
    sources::{Channel, Measurement, SourceId},
};

#[tokio::test]
async fn all_accepted_explicit_requests_survive_native_coalescing_without_becoming_measured_power()
{
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1_700_000_000_000,
        })
        .await
        .unwrap();
    let source = SourceId {
        device_id: "synthetic-trainer".into(),
        channel: Channel::Ftms,
    };
    let at_ms = rig.service.origin.elapsed_ms();
    crate::test_support::connect(&rig.service, source.clone(), 1, at_ms);
    rig.service.note(SourceInput::Data {
        source,
        generation: 1,
        at_ms,
        measurement: Measurement::Ftms(IndoorBikeRecord {
            power: Some(PowerSample {
                watts: 173,
                received_at_ms: at_ms,
            }),
            ..Default::default()
        }),
    });
    for watts in [183, 184, 185] {
        rig.service
            .trainer_command(1, Command::Power(watts))
            .await
            .unwrap();
        if watts == 183 {
            assert_eq!(rig.next().await, vec![5, 183, 0]);
        }
    }
    assert_eq!(
        rig.service
            .trainer_command(1, Command::Power(900))
            .await
            .unwrap_err(),
        ControlError::InvalidTarget
    );
    rig.release.notify_one();
    rig.ack(5, 1);
    assert_eq!(rig.next().await, vec![5, 185, 0]);
    rig.ack(5, 1);
    rig.wait_for_power(185).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_001_000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    rig.service.await_control_history().await.unwrap();
    let connection = Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    let requests = connection.prepare("SELECT payload FROM activity_events WHERE activity_id='ride' AND json_extract(payload,'$.kind')='trainer_request' ORDER BY sequence").unwrap().query_map([],|r|r.get::<_,String>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    let values: Vec<serde_json::Value> = requests
        .iter()
        .map(|r| serde_json::from_str(r).unwrap())
        .collect();
    assert_eq!(
        values
            .iter()
            .map(|v| v["command"]["watts"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![183, 184, 185]
    );
    assert!(
        values
            .iter()
            .all(|v| v["deviceId"] == "synthetic-trainer" && v["generation"] == "1")
    );
    let store = rig.service.store.as_ref().unwrap();
    let actual = store
        .with_database(|db| db.control_procedures("ride", 0))
        .await
        .unwrap();
    assert_eq!(
        actual.iter().map(|r| r.command).collect::<Vec<_>>(),
        vec![
            TrainerCommand::Power { watts: 183 },
            TrainerCommand::Power { watts: 185 },
        ]
    );
    let samples = store.with_database(|db| db.samples("ride")).await.unwrap();
    assert!(samples.iter().any(|sample| sample.power.is_some()));
    assert!(
        samples
            .iter()
            .filter_map(|sample| sample.power.as_ref())
            .all(|power| (power.value - 173.0).abs() < 1e-9),
        "{samples:?}"
    );
    let encoded = store.export_fit("ride".into()).await.unwrap();
    let messages = fitparser::from_bytes(&encoded.bytes).unwrap();
    let powers: Vec<_> = messages
        .iter()
        .filter(|m| m.kind() == fitparser::profile::MesgNum::Record)
        .flat_map(|m| m.fields())
        .filter(|f| f.name() == "power")
        .map(|f| f.value())
        .collect();
    assert!(!powers.is_empty());
    assert!(powers.iter().all(|p| **p == fitparser::Value::UInt16(173)));
    let backup = rig._directory.path().join("requests.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let restored_path = rig._directory.path().join("restored.sqlite");
    let restored = crate::storage::ActivityStore::open(restored_path.clone())
        .await
        .unwrap();
    let candidate = restored.prepare_restore(backup.clone()).await.unwrap();
    restored.restore(candidate).await.unwrap();
    assert_eq!(
        restored.export_fit("ride".into()).await.unwrap().bytes,
        encoded.bytes
    );
    let restored_connection = Connection::open(restored_path).unwrap();
    let restored_requests = restored_connection.prepare("SELECT payload FROM activity_events WHERE activity_id='ride' AND json_extract(payload,'$.kind')='trainer_request' ORDER BY sequence").unwrap().query_map([],|r|r.get::<_,String>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    assert_eq!(restored_requests, requests);
    restored.close().await.unwrap();
    let bad_backup = Connection::open(&backup).unwrap();
    bad_backup.execute_batch("UPDATE activity_events SET payload=json_set(payload,'$.command.extra',1) WHERE json_extract(payload,'$.kind')='trainer_request';").unwrap();
    drop(bad_backup);
    assert!(store.prepare_restore(backup).await.is_err());
    assert_eq!(
        store.with_database(|db| db.samples("ride")).await.unwrap(),
        samples
    );
}

#[tokio::test]
async fn a_full_request_buffer_cancels_new_targets_but_does_not_cancel_cleanup() {
    use crate::recording_service::Action;
    use training_core::sources::Metric;
    for cleanup in [false, true] {
        let mut rig = Rig::new(None).await;
        rig.acquire().await;
        crate::test_support::start(&rig.service, "ride")
            .await
            .unwrap();
        let held = rig.service.store.as_ref().unwrap().hold_writer().await;
        rig.service
            .trainer_command(1, Command::Power(183))
            .await
            .unwrap();
        assert_eq!(rig.next().await, vec![5, 183, 0]);
        rig.wait(|s| {
            matches!(
                s.write_observation,
                Some((
                    Effect {
                        command: Command::Power(183),
                        ..
                    },
                    WriteObservation::Observed {
                        result: training_core::ftms::procedure::WriteResult::Written,
                        ..
                    }
                ))
            )
        })
        .await;
        // Start, control baseline and the first request occupy three slots; keep the interruption reserve.
        for _ in 0..MAX_EVENTS - 4 {
            rig.service
                .trainer_command(1, Command::Power(184))
                .await
                .unwrap();
        }
        if cleanup {
            rig.service.trainer_command(1, Command::Stop).await.unwrap();
        } else {
            assert_eq!(
                rig.service
                    .trainer_command(1, Command::Power(185))
                    .await
                    .unwrap_err(),
                ControlError::Busy
            );
        }
        let status = rig
            .service
            .action(Action::Preference {
                metric: Metric::Power,
                source: None,
            })
            .await
            .unwrap();
        assert_eq!(status.state, "interrupted");
        if cleanup {
            rig.ack(5, 1);
            assert_eq!(rig.next().await, vec![8, 1]);
            rig.ack(8, 1);
            rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(Command::Stop)))
                .await;
            assert!(rig.writer.is_live());
        } else {
            rig.wait(|s| s.snapshot.state == State::Uncertain(Fault::Interrupted))
                .await;
            assert!(!rig.writer.is_live());
        }
        assert!(
            rig.calls.try_recv().is_err(),
            "coalesced 184 W and rejected 185 W must never be sent"
        );
        drop(held);
        rig.service.await_control_history().await.unwrap();
    }
}

#[tokio::test]
async fn pending_manual_procedure_crossing_start_retains_its_original_issuance_and_later_outcome() {
    let mut rig = Rig::new(Some(5)).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    rig.service
        .action(Action::Start {
            activity_id: "crossing".into(),
            start_utc_ms: 1700000000000,
        })
        .await
        .unwrap();
    rig.release.notify_one();
    rig.ack(5, 1);
    rig.wait_for_power(183).await;
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1700000001000,
        })
        .await
        .unwrap();
    assert!(rig.calls.try_recv().is_err());
    rig.service.await_control_history().await.unwrap();
    let store = rig.service.store.as_ref().unwrap();
    let procedures = store
        .with_database(|db| db.control_procedures("crossing", 0))
        .await
        .unwrap();
    assert_eq!(
        procedures.iter().map(|p| p.command).collect::<Vec<_>>(),
        [TrainerCommand::Power { watts: 183 }]
    );
    assert!(matches!(
        procedures[0].conclusion.unwrap().result,
        crate::storage::control_history::ProcedureResult::Acknowledged
    ));
    let connection = Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    let start: i64 = connection
        .query_row(
            "SELECT start_utc_ms FROM activities WHERE id='crossing'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(procedures[0].issued_utc_ms < start);
    assert_eq!(procedures[0].activity_elapsed_ms, 0);
    let (sequence,elapsed,document):(i64,i64,String)=connection.query_row("SELECT sequence,elapsed_ms,payload FROM activity_events WHERE activity_id='crossing' AND json_extract(payload,'$.kind')='trainer_baseline'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    let value: serde_json::Value = serde_json::from_str(&document).unwrap();
    assert_eq!((sequence, elapsed), (2, 0));
    assert_eq!(value["pending"]["operation"], procedures[0].operation);
    assert_eq!(
        value["requested"],
        serde_json::json!({"kind":"power","watts":183})
    );
    assert!(value["acknowledged"].is_null());
    assert!(
        store
            .with_database(|db| db.samples("crossing"))
            .await
            .unwrap()
            .iter()
            .all(|sample| sample.power.is_none())
    );
}

#[tokio::test]
async fn confirmed_idle_setting_is_observed_once_and_backup_preserves_it_without_inventing_a_request()
 {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    rig.service
        .trainer_command(1, Command::Power(183))
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![5, 183, 0]);
    rig.ack(5, 1);
    rig.wait_for_power(183).await;
    rig.service
        .action(Action::Start {
            activity_id: "baseline".into(),
            start_utc_ms: 1700000000000,
        })
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    rig.service.action(Action::Pause).await.unwrap();
    assert!(rig.calls.try_recv().is_err());
    rig.service.action(Action::Resume).await.unwrap();
    rig.service
        .action(Action::Finish {
            end_utc_ms: 1700000001000,
        })
        .await
        .unwrap();
    rig.service.await_control_history().await.unwrap();
    let store = rig.service.store.as_ref().unwrap();
    let connection = Connection::open(rig._directory.path().join("control.sqlite")).unwrap();
    let payload:String=connection.query_row("SELECT payload FROM activity_events WHERE activity_id='baseline' AND json_extract(payload,'$.kind')='trainer_baseline'",[],|r|r.get(0)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(
        value["requested"],
        serde_json::json!({"kind":"power","watts":183})
    );
    assert_eq!(value["acknowledged"], value["requested"]);
    assert!(value["pending"].is_null());
    assert_eq!(connection.query_row("SELECT count(*) FROM activity_events WHERE activity_id='baseline' AND json_extract(payload,'$.kind')='trainer_baseline'",[],|r|r.get::<_,u32>(0)).unwrap(),1);
    let commands = store
        .with_database(|db| db.control_procedures("baseline", 0))
        .await
        .unwrap();
    assert!(commands.is_empty());
    let backup = rig._directory.path().join("baseline-backup.sqlite");
    store.backup(backup.clone()).await.unwrap();
    let restored =
        crate::storage::ActivityStore::open(rig._directory.path().join("restored.sqlite"))
            .await
            .unwrap();
    let candidate = restored.prepare_restore(backup.clone()).await.unwrap();
    restored.restore(candidate).await.unwrap();
    let copied = Connection::open(rig._directory.path().join("restored.sqlite")).unwrap();
    let retained: String = copied
        .query_row(
            "SELECT payload FROM activity_events WHERE activity_id='baseline' AND sequence=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(retained, payload);
    for mutation in [
        "UPDATE activity_events SET elapsed_ms=1 WHERE activity_id='baseline' AND sequence=2",
        "UPDATE activity_events SET payload=json_set(payload,'$.extra',1) WHERE activity_id='baseline' AND sequence=2",
    ] {
        store.backup(backup.clone()).await.unwrap();
        let damaged = Connection::open(&backup).unwrap();
        damaged.execute_batch(mutation).unwrap();
        drop(damaged);
        assert!(restored.prepare_restore(backup.clone()).await.is_err());
    }
}
