use super::super::predefined::ramp_test;
use crate::test_support;
use training_core::{
    activity::{ActivitySample, MetricValue, Quality},
    analysis::score_ramp_effort,
    ftms::{IndoorBikeRecord, MetricSample, PowerSample},
    sources::{Channel, Measurement, SourceId, SourceSelector},
    workout::*,
};

struct Ride {
    run: Execution,
    source: SourceId,
    selector: SourceSelector,
    samples: Vec<ActivitySample>,
    facts: Vec<ExecutionFact>,
    now: u64,
    last_demand: Option<Demand>,
}

impl Ride {
    fn new(max_watts: u32, mode: ExecutionMode) -> Self {
        let mut ride = Self::with_workout(ramp_test(max_watts).unwrap().document, mode);
        ride.run.enable_ramp_test();
        ride
    }

    fn with_workout(workout: Workout, mode: ExecutionMode) -> Self {
        let plan = workout
            .resolve(
                AthleteSettings::validate(test_support::athlete(None)).unwrap(),
                0,
                vec![],
            )
            .unwrap();
        let now = 30_000; // attach to an existing recording
        let (run, change) = Execution::start(
            plan,
            "test".into(),
            mode,
            Progress {
                now_ms: now,
                control_ready: true,
                sources: None,
            },
        )
        .unwrap();
        let source = SourceId {
            device_id: "trainer".into(),
            channel: Channel::Ftms,
        };
        let mut selector = SourceSelector::default();
        selector.connect(source.clone(), 1, 0).unwrap();
        Self {
            run,
            source,
            selector,
            samples: vec![],
            facts: change.facts,
            now,
            last_demand: change.demand,
        }
    }

    fn ride(&mut self, seconds: u64, watts: i16, rpm: Option<f64>) {
        for _ in 0..seconds {
            let now = self.now;
            let reading = self
                .selector
                .receive(
                    &self.source,
                    1,
                    now,
                    &Measurement::Ftms(IndoorBikeRecord {
                        power: Some(PowerSample {
                            watts,
                            received_at_ms: now,
                        }),
                        cadence: rpm.map(|value| MetricSample {
                            value,
                            received_at_ms: now,
                            quality: Quality::Measured,
                        }),
                        ..Default::default()
                    }),
                )
                .unwrap();
            let change = self.run.update(
                Progress {
                    now_ms: now,
                    sources: Some(&reading),
                    control_ready: true,
                },
                WorkoutIntent::Observe,
            );
            self.facts.extend(change.facts);
            self.last_demand = change.demand.or(self.last_demand);
            self.samples.push(ActivitySample {
                sequence: self.samples.len() as u64 + 1,
                start_ms: now,
                end_ms: now + 1000,
                power: Some(MetricValue {
                    value: f64::from(watts),
                    coverage_ms: 1000,
                    quality: Quality::Measured,
                    source_id: "trainer".into(),
                }),
                heart_rate: None,
                cadence: None,
                speed: None,
                trainer_speed: None,
                distance: None,
            });
            self.now += 1000;
        }
    }

    fn action(&mut self, intent: WorkoutIntent<'_>) {
        let change = self.run.update(
            Progress {
                now_ms: self.now,
                control_ready: true,
                sources: None,
            },
            intent,
        );
        assert_eq!(change.rejected, None);
        self.facts.extend(change.facts);
        self.last_demand = change.demand.or(self.last_demand);
    }

    fn warm_up(&mut self) {
        self.ride(180, 0, Some(0.0));
        self.ride(120, 900, Some(90.0));
    }

    fn score(&self) -> Option<((u32, u32), bool)> {
        score_ramp_effort(&self.samples, &self.facts, self.run.plan()).map(|score| {
            (
                (score.ftp_watts, score.best_minute_watts),
                score.reached_ceiling,
            )
        })
    }

    fn in_cooldown(&self) -> bool {
        self.run.snapshot().ordinal == Some(self.run.plan().occurrences().len() - 1)
    }
}

#[test]
fn power_only_failure_at_300_and_cadence_only_failure_at_520_score_the_measured_ramp() {
    for (failure, mode) in [(300, ExecutionMode::Guidance), (520, ExecutionMode::Erg)] {
        let mut ride = Ride::new(2000, mode);
        ride.warm_up();
        for watts in (100..failure).step_by(20) {
            ride.ride(60, watts, (failure == 520).then_some(85.0));
        }
        ride.ride(30, failure, (failure == 520).then_some(85.0));
        let (power, rpm) = if failure == 300 {
            (150, None)
        } else {
            (520, Some(40.0))
        };
        ride.ride(10, power, rpm);
        assert!(!ride.in_cooldown());
        ride.ride(1, power, rpm);
        assert!(ride.in_cooldown());
        assert!(ride.facts.iter().any(|f| matches!(
            f,
            ExecutionFact::RampEnded {
                automatic: true,
                ..
            }
        )));
        if mode == ExecutionMode::Erg {
            assert_eq!(ride.last_demand, Some(Demand::PowerMilliwatts(80_000)));
        }
        ride.ride(300, 1200, Some(95.0));
        assert!(matches!(
            ride.run.snapshot().state,
            ExecutionState::Completed { .. }
        ));
        assert_eq!(
            ride.score(),
            Some(if failure == 300 {
                ((218, 290), false)
            } else {
                ((385, 513), false)
            })
        );
    }
}

#[test]
fn rider_capable_of_1100_finishes_a_1000_watt_trainer_without_a_failure() {
    let mut ride = Ride::new(1000, ExecutionMode::Erg);
    ride.warm_up();
    for watts in (100..=1100).step_by(20) {
        ride.ride(60, watts, Some(90.0));
        ride.action(WorkoutIntent::Observe);
        if ride.in_cooldown() {
            assert_eq!(watts, 1000);
            break;
        }
    }
    assert!(ride.in_cooldown());
    assert_eq!(ride.last_demand, Some(Demand::PowerMilliwatts(80_000)));
    assert_eq!(ride.score(), Some(((750, 1000), true)));
}

#[test]
fn short_dips_pause_and_resume_do_not_stop_or_join_the_effort() {
    let mut ride = Ride::new(2000, ExecutionMode::Erg);
    ride.warm_up();
    ride.ride(30, 100, Some(85.0));
    ride.ride(3, 0, Some(0.0));
    ride.ride(5, 100, Some(85.0));
    ride.ride(7, 0, Some(0.0));
    ride.action(WorkoutIntent::Pause(PauseReason::User));
    ride.ride(120, 950, Some(0.0));
    ride.action(WorkoutIntent::Resume(&ride.run.snapshot().cursor));
    ride.ride(6, 0, Some(0.0));
    ride.ride(30, 120, Some(90.0));
    assert!(!ride.in_cooldown());
    assert_eq!(ride.score(), None);
    ride.ride(60, 120, Some(90.0));
    ride.action(WorkoutIntent::Next(&ride.run.snapshot().cursor));
    assert!(ride.in_cooldown());
    assert_eq!(ride.score(), Some(((90, 120), false)));
}

#[test]
fn manually_finishing_mid_ramp_unloads_erg() {
    let mut ride = Ride::new(2000, ExecutionMode::Erg);
    ride.warm_up();
    ride.ride(60, 100, Some(85.0));
    ride.ride(30, 120, Some(85.0));
    ride.action(WorkoutIntent::Next(&ride.run.snapshot().cursor));
    ride.ride(120, 999, None);
    assert!(ride.in_cooldown());
    assert_eq!(ride.last_demand, Some(Demand::PowerMilliwatts(80_000)));
    assert_eq!(ride.score(), Some(((83, 110), false)));
}

#[tokio::test]
async fn live_and_saved_results_use_the_same_recorded_effort() {
    let mut ramp = Ride::new(1000, ExecutionMode::Guidance);
    ramp.warm_up();
    ramp.ride(60, 100, None);
    ramp.ride(30, 120, None);
    ramp.action(WorkoutIntent::Next(&ramp.run.snapshot().cursor));
    ramp.ride(90, 1000, None);
    assert_saved_result(
        ramp,
        serde_json::json!({
            "kind": "ramp", "ftpWatts": 83, "bestMinuteWatts": 110, "reachedCeiling": false
        }),
    )
    .await;

    let workout = super::super::built_in_workout(crate::storage::workouts::TWENTY_MINUTE_TEST_ID)
        .unwrap()
        .unwrap()
        .document
        .clone();
    let mut ride = Ride::with_workout(workout, ExecutionMode::Guidance);
    ride.ride(2100, 100, None);
    ride.ride(1200, 260, None);
    ride.ride(1, 50, None);
    assert_saved_result(
        ride,
        serde_json::json!({
            "kind": "twenty_minute", "ftpWatts": 247, "averageWatts": 260
        }),
    )
    .await;
}

async fn assert_saved_result(ride: Ride, expected: serde_json::Value) {
    use crate::{
        storage::{
            ActivityStore, SampleBatch, StoredEvent, events::workout_events,
            workout_contexts::ActivityAssociation,
        },
        workout_context::{ContextMode, PreparedContext},
    };
    use training_core::recording::RecordingState;
    let directory = tempfile::tempdir().unwrap();
    let store = ActivityStore::open(directory.path().join("ramp.sqlite"))
        .await
        .unwrap();
    let context = PreparedContext::new(
        "ride".into(),
        "test".into(),
        ride.run.plan().clone(),
        ContextMode::Guidance,
    )
    .unwrap();
    store
        .commit_workout_context(context, ActivityAssociation::Create { start_utc_ms: 0 })
        .await
        .unwrap();
    store
        .source_metadata("ride".into(), "trainer".into(), serde_json::json!({}))
        .await
        .unwrap();
    let mut events = vec![StoredEvent {
        sequence: 1,
        elapsed_ms: 0,
        payload: serde_json::json!({"version":1,"kind":"timer","action":"Started"}),
    }];
    for fact in &ride.facts {
        let at = match fact {
            ExecutionFact::Started { at_ms }
            | ExecutionFact::RampEnded { at_ms, .. }
            | ExecutionFact::Advanced { at_ms, .. } => *at_ms,
            _ => panic!("unexpected fact {fact:?}"),
        };
        events.push(StoredEvent {
            sequence: events.len() as u64 + 1,
            elapsed_ms: at,
            payload: workout_events::payload("test", fact, 0),
        });
    }
    let mut batch = SampleBatch {
        start_utc_ms: None,
        samples: vec![],
        events: vec![],
        elapsed_ms: ride.now,
        active_ms: ride.now,
        state: RecordingState::Recording,
        end_utc_ms: None,
    };
    for samples in ride.samples.chunks(1024) {
        batch.elapsed_ms = samples.last().unwrap().end_ms;
        batch.active_ms = batch.elapsed_ms;
        batch.samples = samples.to_vec();
        let count = events.partition_point(|event| event.elapsed_ms <= batch.elapsed_ms);
        batch.events = events.drain(..count).collect();
        store.append("ride".into(), batch.clone()).await.unwrap();
    }
    let live = store
        .ramp_result("ride".into(), "test".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(serde_json::to_value(live).unwrap(), expected);
    batch.state = RecordingState::Completed;
    batch.samples.clear();
    batch.events.clear();
    batch.end_utc_ms = Some(ride.now as i64);
    store.append("ride".into(), batch).await.unwrap();
    let saved = store
        .activity("ride".into())
        .await
        .unwrap()
        .ramp_ftp_estimate
        .unwrap();
    assert_eq!(serde_json::to_value(saved).unwrap(), expected);
}

#[test]
fn simulated_rider_finishes_the_builtin_ramp_between_400_and_460_watts() {
    use crate::{control_io::simulator::CAPABILITIES, simulator::rider::Rider};
    use training_core::ftms::{
        NotificationLayout, decode_indoor_bike_with_layout, targets::Target,
    };
    let mut ride = Ride::new(600, ExecutionMode::Erg);
    let mut rider = Rider::new(1);
    let resistance = CAPABILITIES.resistance_limits.unwrap();
    for _ in 0..2400 {
        let Some(Demand::PowerMilliwatts(mw)) = ride.last_demand else {
            panic!("missing ramp target")
        };
        let target = (mw / 1000) as i16;
        let setting = Some(Target::Power(target));
        rider.tick(setting, resistance);
        let bytes = rider.tick(setting, resistance).bytes();
        let sample = decode_indoor_bike_with_layout(&bytes, NotificationLayout::Standard).unwrap();
        ride.ride(1, sample.power_watts.unwrap(), sample.cadence_rpm);
        if ride.in_cooldown() {
            assert!(ride.facts.iter().any(|fact| matches!(
                fact,
                ExecutionFact::RampEnded {
                    automatic: true,
                    ..
                }
            )));
            eprintln!("Simulated rider automatically ended the ramp at {target} W");
            assert!((400..=460).contains(&target), "ramp ended at {target} W");
            return;
        }
    }
    panic!("ramp detector did not finish the test");
}
