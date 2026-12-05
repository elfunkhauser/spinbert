use super::*;

#[tokio::test]
async fn finish_while_context_storage_is_held_cancels_activation_and_retires_the_reservation() {
    let (_, service) = service().await;
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = std::pin::pin!(service.start_workout(
        prepared("ride", "execution", ContextMode::Guidance),
        ActivityAssociation::Create {
            start_utc_ms: 1_700_000_000_000
        }
    ));
    assert!(futures::poll!(start.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    let mut finish = std::pin::pin!(service.action(Action::Finish {
        end_utc_ms: 1_700_000_001_000
    }));
    assert!(futures::poll!(finish.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert!(futures::poll!(finish.as_mut()).is_pending());
    assert!(service.workout_snapshot().is_none());
    drop(held);
    assert!(start.await.is_err());
    assert_eq!(finish.await.unwrap().state, "interrupted");
    assert!(service.workout_snapshot().is_none());
    assert_eq!(
        service
            .store
            .as_ref()
            .unwrap()
            .with_database(|db| db.workout_context_ids("ride", 0))
            .await
            .unwrap(),
        vec!["execution"]
    );
}

#[tokio::test]
async fn cancelled_start_caller_cannot_activate_a_late_success() {
    let (_, service) = service().await;
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = Box::pin(service.start_workout(
        prepared("ride", "execution", ContextMode::Guidance),
        ActivityAssociation::Create {
            start_utc_ms: 1_700_000_000_000,
        },
    ));
    assert!(futures::poll!(start.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    drop(start);
    drop(held);
    wait(&service, |s| {
        s.state == "interrupted" && s.pending_events == 0
    })
    .await;
    assert!(service.workout_snapshot().is_none());
    assert_eq!(
        service.store.as_ref().unwrap().rides(0).await.unwrap()[0].state,
        "interrupted"
    );
}

#[tokio::test]
async fn stop_during_pending_erg_storage_is_not_blocked_and_late_commit_sends_no_power() {
    let mut rig = Rig::new(None).await;
    rig.acquire().await;
    let service = rig.service.clone();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = Box::pin(service.start_workout(
        erg(&rig),
        ActivityAssociation::Create {
            start_utc_ms: 1_700_000_000_000,
        },
    ));
    assert!(futures::poll!(start.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    service
        .trainer_command(1, TrainerCommand::Stop)
        .await
        .unwrap();
    assert_eq!(rig.next().await, vec![8, 1]);
    rig.ack(8, 1);
    rig.wait(|s| s.outcome == Some(Outcome::Acknowledged(TrainerCommand::Stop)))
        .await;
    drop(held);
    assert!(start.await.is_err());
    wait(&service, |s| {
        s.state == "interrupted" && s.pending_events == 0
    })
    .await;
    assert!(service.workout_snapshot().is_none());
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn erg_rejects_wrong_device_identity_and_unowned_connections_before_storage() {
    let mut rig = Rig::new(None).await;
    assert!(
        rig.service
            .start_workout(
                erg(&rig),
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000
                }
            )
            .await
            .is_err()
    );
    assert!(rig.calls.try_recv().is_err());
    rig.acquire().await;
    let mut binding = TrainerBinding {
        device_id: "other-trainer".into(),
        generation: 1,
        capabilities: rig
            .service
            .control_snapshot()
            .unwrap()
            .capabilities
            .unwrap(),
    };
    let wrong = prepared(
        "ride",
        "execution",
        ContextMode::Erg {
            trainer: binding.clone(),
            accepted_preview: None,
        },
    );
    assert!(
        rig.service
            .start_workout(
                wrong,
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000
                }
            )
            .await
            .is_err()
    );
    binding.device_id = "synthetic-trainer".into();
    binding.generation = 2;
    assert!(
        rig.service
            .start_workout(
                prepared(
                    "ride",
                    "execution",
                    ContextMode::Erg {
                        trainer: binding,
                        accepted_preview: None
                    }
                ),
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000
                }
            )
            .await
            .is_err()
    );
    assert!(
        rig.service
            .store
            .as_ref()
            .unwrap()
            .with_database(|db| db.workout_context_ids("ride", 0))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(rig.calls.try_recv().is_err());
}

#[tokio::test]
async fn native_sleep_revocation_rejects_a_late_context_receipt_without_rearming() {
    let (_directory, service) = service().await;
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let input = Shared::default();
    let mut capture = Capture::default();
    let mut wake = WakeBoundary::new(&input);
    let mut owner = Owner::default();
    let (reply, result) = oneshot::channel();
    owner.start(
        Request::Start {
            context: Box::new(prepared("ride", "execution", ContextMode::Guidance)),
            association: ActivityAssociation::Create {
                start_utc_ms: 1_700_000_000_000,
            },
            revision: input.fence.revision().unwrap(),
            at_ms: 0,
            reply,
        },
        service.store.as_ref(),
        &capture,
        &input,
        &wake,
        0,
    );
    assert!(owner.preparing());
    input.fence.system_sleep(true);
    input.fence.system_sleep(false);
    wake.system_sleep(100, 100, &mut capture).unwrap();
    drop(held);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(&owner.phase,Phase::Preparing(pending) if pending.task.is_finished()) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut utc = None;
    let finished = owner
        .poll_start(&mut capture, &input, &wake, 100, &mut utc)
        .unwrap();
    assert!(finished.created);
    let _ = finished.reply.send(finished.result);
    assert!(result.await.unwrap().is_err());
    assert!(owner.snapshot().is_none());
    assert_eq!(
        capture.recording().snapshot().state,
        RecordingState::Interrupted
    );
    assert!(
        !capture
            .events()
            .iter()
            .any(|(_, event)| matches!(event, CaptureEvent::Workout { .. }))
    );
}

#[tokio::test]
async fn existing_recording_keeps_its_identity_and_cannot_reuse_started_execution_ids() {
    let (directory, service) = service().await;
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1_700_000_000_000,
        })
        .await
        .unwrap();
    service
        .start_workout(
            prepared("ride", "first-execution", ContextMode::Guidance),
            ActivityAssociation::Existing,
        )
        .await
        .unwrap();
    service.workout_action(WorkoutAction::Stop).await.unwrap();
    assert_eq!(service.status().state, "recording");
    assert!(
        service
            .start_workout(
                prepared("ride", "first-execution", ContextMode::Guidance),
                ActivityAssociation::Existing
            )
            .await
            .is_err()
    );
    service
        .start_workout(
            prepared("ride", "second-execution", ContextMode::Guidance),
            ActivityAssociation::Existing,
        )
        .await
        .unwrap();
    service.workout_action(WorkoutAction::Stop).await.unwrap();
    assert!(
        service
            .start_workout(
                prepared("ride", "first-execution", ContextMode::Guidance),
                ActivityAssociation::Existing
            )
            .await
            .is_err(),
        "earlier buffered starts also reject replay"
    );
    wait(&service, |s| {
        s.pending_events == 0 && s.persisted_through_ms != "0"
    })
    .await;
    let original = service
        .store
        .as_ref()
        .unwrap()
        .with_database(|db| db.workout_context("first-execution"))
        .await
        .unwrap()
        .unwrap();
    assert!(
        service
            .store
            .as_ref()
            .unwrap()
            .commit_workout_context(original, ActivityAssociation::Existing)
            .await
            .is_err(),
        "durable Started facts cannot grant another receipt"
    );
    assert!(
        service
            .start_workout(
                prepared("ride", "first-execution", ContextMode::Guidance),
                ActivityAssociation::Existing
            )
            .await
            .is_err(),
        "persisted starts reject replay after the buffer drains"
    );
    service
        .action(Action::Finish {
            end_utc_ms: 1_700_000_005_000,
        })
        .await
        .unwrap();
    let database = rusqlite::Connection::open(directory.path().join("owner.sqlite")).unwrap();
    assert_eq!(
        database
            .query_row("SELECT count(*) FROM activities", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.fact.action')='started'",[],|row|row.get::<_,i64>(0)).unwrap(),2);
}

#[tokio::test]
async fn failed_context_transaction_never_activates_and_retry_keeps_one_activity() {
    let (directory, service) = service().await;
    let database = rusqlite::Connection::open(directory.path().join("owner.sqlite")).unwrap();
    database.execute_batch("CREATE TRIGGER fail_context BEFORE INSERT ON workout_contexts BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(
        service
            .start_workout(
                prepared("ride", "execution", ContextMode::Guidance),
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000
                }
            )
            .await
            .is_err()
    );
    assert!(service.workout_snapshot().is_none());
    assert_eq!(service.status().state, "idle");
    assert_eq!(
        database
            .query_row("SELECT count(*) FROM activities", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    database.execute_batch("DROP TRIGGER fail_context").unwrap();
    assert!(
        service
            .start_workout(
                prepared("ride", "execution", ContextMode::Guidance),
                ActivityAssociation::Create {
                    start_utc_ms: 1_700_000_000_000
                }
            )
            .await
            .is_ok()
    );
    assert_eq!(
        database
            .query_row("SELECT count(*) FROM activities", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn finish_while_attaching_a_workout_to_an_existing_ride_waits_for_actual_recording_finalization()
 {
    let (directory, service) = service().await;
    service
        .action(Action::Start {
            activity_id: "ride".into(),
            start_utc_ms: 1_700_000_000_000,
        })
        .await
        .unwrap();
    let held = service.store.as_ref().unwrap().hold_writer().await;
    let mut start = Box::pin(service.start_workout(
        prepared("ride", "execution", ContextMode::Guidance),
        ActivityAssociation::Existing,
    ));
    assert!(futures::poll!(start.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    let mut finish = Box::pin(service.action(Action::Finish {
        end_utc_ms: 1_700_000_005_000,
    }));
    assert!(futures::poll!(finish.as_mut()).is_pending());
    service
        .action(Action::Preference {
            metric: Metric::HeartRate,
            source: None,
        })
        .await
        .unwrap();
    assert!(futures::poll!(finish.as_mut()).is_pending());
    drop(held);
    assert!(start.await.is_err());
    assert_eq!(finish.await.unwrap().state, "completed");
    let database = rusqlite::Connection::open(directory.path().join("owner.sqlite")).unwrap();
    assert_eq!(
        database
            .query_row("SELECT state FROM activities WHERE id='ride'", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
        "completed"
    );
    assert_eq!(database.query_row("SELECT count(*) FROM activity_events WHERE json_extract(payload,'$.fact.action')='started'",[],|row|row.get::<_,i64>(0)).unwrap(),0);
}
