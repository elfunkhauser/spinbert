use super::{ActivityData, SavedActivity, analysis};
use crate::storage::{Database, StoreError};
use serde::Serialize;
use training_core::activity::MetricSummary;
use ts_rs::TS;

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SavedComparison {
    pub a: SavedActivity,
    pub b: SavedActivity,
    pub comparison: RideComparison,
    pub same_workout: bool,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonMetric {
    pub mean: f64,
    pub coverage_ms: String,
}

#[derive(Debug, Serialize, TS)]
pub struct ComparisonValue<T, D> {
    pub a: T,
    pub b: T,
    pub delta: D,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RideComparison {
    pub bucket_ms: String,
    pub power: ComparisonValue<Option<ComparisonMetric>, Option<f64>>,
    pub heart_rate: ComparisonValue<Option<ComparisonMetric>, Option<f64>>,
    pub cadence: ComparisonValue<Option<ComparisonMetric>, Option<f64>>,
    pub speed: ComparisonValue<Option<ComparisonMetric>, Option<f64>>,
    pub active_ms: ComparisonValue<String, String>,
    pub elapsed_ms: ComparisonValue<String, String>,
    pub distance_m: ComparisonValue<Option<f64>, Option<f64>>,
}

impl From<analysis::RideComparison> for RideComparison {
    fn from(comparison: analysis::RideComparison) -> Self {
        let summary = |value: MetricSummary| ComparisonMetric {
            mean: value.mean,
            coverage_ms: value.coverage_ms.to_string(),
        };
        let metric = |value: analysis::ComparisonValue<Option<MetricSummary>, Option<f64>>| {
            ComparisonValue {
                a: value.a.map(summary),
                b: value.b.map(summary),
                delta: value.delta,
            }
        };
        let time = |value: analysis::ComparisonValue<u64, i128>| ComparisonValue {
            a: value.a.to_string(),
            b: value.b.to_string(),
            delta: value.delta.to_string(),
        };
        let distance = comparison.distance_m;
        Self {
            bucket_ms: comparison.bucket_ms.to_string(),
            power: metric(comparison.power),
            heart_rate: metric(comparison.heart_rate),
            cadence: metric(comparison.cadence),
            speed: metric(comparison.speed),
            active_ms: time(comparison.active_ms),
            elapsed_ms: time(comparison.elapsed_ms),
            distance_m: ComparisonValue {
                a: distance.a,
                b: distance.b,
                delta: distance.delta,
            },
        }
    }
}

impl Database {
    pub(in crate::storage) fn comparison(
        &self,
        id: &str,
        other_id: &str,
    ) -> Result<SavedComparison, StoreError> {
        if id == other_id {
            return Err(StoreError::DuplicateComparisonActivity);
        }
        let (a, a_summary) = {
            let ActivityData {
                activity, summary, ..
            } = self.activity_data(id)?;
            (activity, summary)
        };
        let ActivityData {
            activity: b,
            summary: b_summary,
            ..
        } = self.activity_data(other_id)?;
        let same_workout = a.ride.workout_id.is_some() && a.ride.workout_id == b.ride.workout_id;
        Ok(SavedComparison {
            a,
            b,
            comparison: analysis::compare(a_summary, b_summary).into(),
            same_workout,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::{
        ActivityStore, SampleBatch, StoredEvent,
        workout_contexts::{ActivityAssociation, tests::context},
    };
    use serde_json::json;
    use training_core::workout::ExecutionFact;

    use super::{RideComparison, StoreError, analysis};
    use training_core::{
        activity::{ActivitySample, MetricValue, Quality},
        recording::RecordingState,
    };

    #[tokio::test]
    async fn saved_rides_and_comparisons_use_only_started_revisions_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rides.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        for (id, start_utc_ms, elapsed_ms, power, coverage_ms) in [
            ("a", 100, 600_001, 150.0, 500),
            ("b", 200, 2_000, 0.0, 250),
            ("prepared", 300, 2_000, 100.0, 500),
            ("free", 400, 2_000, 100.0, 500),
        ] {
            store.create(id.into(), start_utc_ms).await.unwrap();
            if id != "free" {
                store
                    .commit_workout_context(
                        context(id, id, "revision-1", 240),
                        ActivityAssociation::Existing,
                    )
                    .await
                    .unwrap();
            }
            if id == "a" {
                store
                    .commit_workout_context(
                        context(id, "later-preparation", "revision-2", 240),
                        ActivityAssociation::Existing,
                    )
                    .await
                    .unwrap();
            }
            let mut events = vec![StoredEvent {
                sequence: 1,
                elapsed_ms: 0,
                payload: json!({"version": 1, "kind": "timer", "action": "Started"}),
            }];
            if matches!(id, "a" | "b") {
                events.push(StoredEvent {
                    sequence: 2,
                    elapsed_ms: 0,
                    payload: crate::storage::events::workout_events::payload(
                        id,
                        &ExecutionFact::Started { at_ms: 0 },
                        0,
                    ),
                });
            }
            store
                .source_metadata(id.into(), "power".into(), json!({}))
                .await
                .unwrap();
            store
                .append(
                    id.into(),
                    SampleBatch {
                        start_utc_ms: None,
                        samples: vec![ActivitySample {
                            sequence: 1,
                            start_ms: 0,
                            end_ms: 1_000,
                            power: Some(MetricValue {
                                value: power,
                                coverage_ms,
                                source_id: "power".into(),
                                quality: Quality::Measured,
                            }),
                            heart_rate: None,
                            cadence: None,
                            speed: None,
                            trainer_speed: None,
                            distance: None,
                        }],
                        events,
                        elapsed_ms,
                        active_ms: 1_000,
                        state: RecordingState::Completed,
                        end_utc_ms: Some(start_utc_ms + i64::try_from(elapsed_ms).unwrap()),
                    },
                )
                .await
                .unwrap();
        }
        store.close().await.unwrap();

        let store = ActivityStore::open(path).await.unwrap();
        let rides = store.rides(0).await.unwrap();
        assert_eq!(
            rides
                .iter()
                .map(|ride| (ride.id.as_str(), ride.workout_id.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("free", None),
                ("prepared", None),
                ("b", Some("revision-1")),
                ("a", Some("revision-1"))
            ]
        );
        let json =
            serde_json::to_value(store.comparison("a".into(), "b".into()).await.unwrap()).unwrap();
        for id in ["a", "b"] {
            let activity = store.activity(id.into()).await.unwrap();
            assert_eq!(json[id], serde_json::to_value(activity).unwrap());
        }
        assert_eq!(json["sameWorkout"], true);
        assert_eq!(json["a"]["ride"]["workoutId"], "revision-1");
        let missing = json!({"a": null, "b": null, "delta": null});
        assert_eq!(
            json["comparison"],
            json!({
                "bucketMs": "2000",
                "power": {"a": {"mean": 150.0, "coverageMs": "500"}, "b": {"mean": 0.0, "coverageMs": "250"}, "delta": -150.0},
                "heartRate": missing,
                "cadence": missing,
                "speed": missing,
                "activeMs": {"a": "1000", "b": "1000", "delta": "0"},
                "elapsedMs": {"a": "600001", "b": "2000", "delta": "-598001"},
                "distanceM": missing,
            })
        );
        for (a, b) in [("a", "prepared"), ("prepared", "free")] {
            assert!(
                !store
                    .comparison(a.into(), b.into())
                    .await
                    .unwrap()
                    .same_workout
            );
        }
        assert!(matches!(
            store.comparison("a".into(), "a".into()).await,
            Err(StoreError::DuplicateComparisonActivity)
        ));
        assert!(matches!(
            store.comparison("a".into(), "missing".into()).await,
            Err(StoreError::InvalidData)
        ));
        store.close().await.unwrap();
    }

    #[test]
    fn comparison_serializes_full_width_durations_and_signed_deltas_as_decimal_strings() {
        let a = analysis::RideSummary {
            elapsed_ms: u64::MAX,
            active_ms: u64::MAX,
            metrics: [None; 4],
            distance_m: None,
        };
        let b = analysis::RideSummary {
            elapsed_ms: 0,
            active_ms: 0,
            ..a
        };
        let json = serde_json::to_value(RideComparison::from(analysis::compare(a, b))).unwrap();
        assert_eq!(
            json["elapsedMs"],
            json!({"a": "18446744073709551615", "b": "0", "delta": "-18446744073709551615"})
        );
    }
}
