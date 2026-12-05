use crate::activity_export::{ActivityExportFormat, EncodedActivity, ExportInput, TimerMark};
pub mod comparison;
mod ramp;

use super::{
    Database, StoreError, integer, recording, unsigned,
    workout_contexts::WORKOUT_START_EVENT,
    workouts::{TWENTY_MINUTE_TEST_ID, is_ramp_test},
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use training_core::{
    activity::{ActivitySample, ActivitySummary, MetricValue, Quality},
    recording::RecordingState,
    workout::check_id,
};
use training_core::{analysis, recording::RecordingEventKind};
use ts_rs::TS;

pub const SAVED_RIDE_PAGE_SIZE: u32 = 50;

const SAVED_RIDE_FILTER: &str = "state IN ('completed','interrupted')";

fn is_ftp_test(id: &str) -> bool {
    is_ramp_test(id) || id == "spinbert-ramp-test-v2" || id == TWENTY_MINUTE_TEST_ID
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SavedRide {
    pub id: String,
    #[serde(with = "decimal_string")]
    #[ts(type = "string")]
    pub start_utc_ms: i64,
    pub state: String,
    #[serde(with = "decimal_string")]
    #[ts(type = "string")]
    pub elapsed_ms: u64,
    #[serde(with = "decimal_string")]
    #[ts(type = "string")]
    pub active_ms: u64,
    pub interruption_reason: Option<String>,
    pub workout_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SavedMetric {
    pub metric: String,
    pub mean: Option<f64>,
    pub coverage_ms: String,
    pub missing_active_ms: String,
    pub estimated: bool,
    pub sources: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DistanceMethod {
    Device,
    SpeedTime,
    Mixed,
    VirtualSpeed,
    MixedVirtual,
}
impl From<training_core::sources::DistanceMethod> for DistanceMethod {
    fn from(method: training_core::sources::DistanceMethod) -> Self {
        match method {
            training_core::sources::DistanceMethod::Device => Self::Device,
            training_core::sources::DistanceMethod::SpeedTime => Self::SpeedTime,
            training_core::sources::DistanceMethod::Mixed => Self::Mixed,
            training_core::sources::DistanceMethod::VirtualSpeed => Self::VirtualSpeed,
            training_core::sources::DistanceMethod::MixedVirtual => Self::MixedVirtual,
        }
    }
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RampFtpEstimate {
    pub ftp_watts: u32,
    pub best_minute_watts: u32,
    pub reached_ceiling: bool,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum FtpTestResult {
    Ramp(RampFtpEstimate),
    TwentyMinute { ftp_watts: u32, average_watts: u32 },
    Invalid { reason: String },
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SavedActivity {
    pub ride: SavedRide,
    pub paused_ms: String,
    pub metrics: Vec<SavedMetric>,
    pub work_kj: Option<f64>,
    pub distance_m: Option<f64>,
    pub distance_coverage_ms: String,
    pub distance_method: Option<DistanceMethod>,
    pub distance_sources: Vec<String>,
    pub ramp_ftp_estimate: Option<FtpTestResult>,
}

struct ActivityData {
    activity: SavedActivity,
    samples: Vec<ActivitySample>,
    summary: analysis::RideSummary,
}
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SeriesBucket {
    pub mean: f64,
    pub coverage_ms: String,
    pub estimated: bool,
}
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RideSeries {
    pub bucket_ms: String,
    pub pause_spans: Vec<(String, String)>,
    pub power: Vec<Option<SeriesBucket>>,
    pub heart_rate: Vec<Option<SeriesBucket>>,
    pub cadence: Vec<Option<SeriesBucket>>,
    pub speed: Vec<Option<SeriesBucket>>,
}
impl From<analysis::RideSeries> for RideSeries {
    fn from(series: analysis::RideSeries) -> Self {
        let buckets = |values: Vec<Option<analysis::Bucket>>| {
            values
                .into_iter()
                .map(|bucket| {
                    bucket.map(|bucket| SeriesBucket {
                        mean: bucket.mean,
                        coverage_ms: bucket.coverage_ms.to_string(),
                        estimated: bucket.estimated,
                    })
                })
                .collect()
        };
        Self {
            bucket_ms: series.bucket_ms.to_string(),
            pause_spans: series
                .pause_spans
                .into_iter()
                .map(|(start, end)| (start.to_string(), end.to_string()))
                .collect(),
            power: buckets(series.power),
            heart_rate: buckets(series.heart_rate),
            cadence: buckets(series.cadence),
            speed: buckets(series.speed),
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WeekTotal {
    #[serde(with = "decimal_string")]
    #[ts(type = "string")]
    pub start_utc_ms: i64,
    pub ride_count: u32,
    #[serde(with = "decimal_string")]
    #[ts(type = "string")]
    pub active_ms: u64,
    pub distance_m: Option<f64>,
    pub distance_includes_estimated: bool,
    pub rides_without_distance: u32,
}
impl From<analysis::WeekTotal> for WeekTotal {
    fn from(total: analysis::WeekTotal) -> Self {
        Self {
            start_utc_ms: total.start_utc_ms,
            ride_count: total.ride_count,
            active_ms: total.active_ms,
            distance_m: total.distance_m,
            distance_includes_estimated: total.distance_includes_estimated,
            rides_without_distance: total.rides_without_distance,
        }
    }
}

mod decimal_string {
    pub fn serialize<T: std::fmt::Display, S: serde::Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }
}

fn ride(row: &rusqlite::Row<'_>) -> rusqlite::Result<SavedRide> {
    Ok(SavedRide {
        id: row.get(0)?,
        start_utc_ms: row.get(1)?,
        state: row.get(2)?,
        elapsed_ms: unsigned(row, 3)?,
        active_ms: unsigned(row, 4)?,
        interruption_reason: row.get(5)?,
        workout_id: row.get(6)?,
    })
}

fn saved_ride_query(filter: &str) -> String {
    format!(
        "SELECT ride.id,ride.start_utc_ms,ride.state,ride.elapsed_ms,ride.active_ms,
                ride.interruption_reason,workout.workout_id
         FROM (
             SELECT id,start_utc_ms,state,elapsed_ms,active_ms,interruption_reason
             FROM activities WHERE {SAVED_RIDE_FILTER} {filter}
         ) AS ride
         LEFT JOIN workout_contexts AS workout ON workout.sequence = (
             SELECT context.sequence FROM workout_contexts AS context
             WHERE context.activity_id=ride.id AND EXISTS (
                 SELECT 1 FROM activity_events
                 WHERE activity_id=context.activity_id
                   AND json_extract(payload,'$.executionId')=context.execution_id
                   AND {WORKOUT_START_EVENT}
             )
             ORDER BY context.sequence DESC LIMIT 1
         )
         ORDER BY ride.start_utc_ms DESC,ride.id DESC"
    )
}

impl Database {
    pub(super) fn delete_activity(&mut self, id: &str, discarding: bool) -> Result<(), StoreError> {
        check_id(id).map_err(|_| StoreError::InvalidData)?;
        let (first, second) = if discarding {
            ("recording", "paused")
        } else {
            ("completed", "interrupted")
        };
        let removed = self.connection.execute(
            "DELETE FROM activities WHERE id=?1 AND state IN (?2,?3)",
            [id, first, second],
        )?;
        if removed != 1 {
            return Err(StoreError::InvalidData);
        }
        Ok(())
    }

    pub(super) fn export_activity(
        &self,
        id: &str,
        format: ActivityExportFormat,
    ) -> Result<EncodedActivity, StoreError> {
        use RecordingEventKind::*;

        let ActivityData {
            activity: detail,
            samples,
            ..
        } = self.activity_data(id)?;
        let mut timers: Vec<_> = self
            .timer_events(id)?
            .into_iter()
            .filter_map(|(elapsed_ms, kind)| {
                let running = match kind {
                    Started | Resumed => true,
                    Paused | FinishRequested | Interrupted => false,
                    Gap | Completed => return None,
                };
                Some(TimerMark {
                    elapsed_ms,
                    running,
                })
            })
            .collect();
        let elapsed = detail.ride.elapsed_ms;
        let state = match detail.ride.state.as_str() {
            "completed" => RecordingState::Completed,
            "interrupted" => RecordingState::Interrupted,
            _ => return Err(StoreError::InvalidData),
        };
        if state == RecordingState::Interrupted && timers.last().is_some_and(|t| t.running) {
            timers.push(TimerMark {
                elapsed_ms: elapsed,
                running: false,
            });
        }
        let sources = detail
            .metrics
            .iter()
            .flat_map(|m| m.sources.clone())
            .chain(detail.distance_sources.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let input = ExportInput {
            start_utc_ms: detail.ride.start_utc_ms,
            elapsed_ms: elapsed,
            active_ms: detail.ride.active_ms,
            samples,
            timers,
            sources,
            interrupted: state == RecordingState::Interrupted,
        };
        let mut encoded = match format {
            ActivityExportFormat::Fit => crate::fit_export::encode(&input),
            ActivityExportFormat::Tcx => crate::tcx_export::encode(&input),
            ActivityExportFormat::Csv => crate::csv_export::encode(&input),
        }
        .map_err(StoreError::Export)?;
        match detail.distance_method {
            Some(DistanceMethod::SpeedTime) => encoded.warnings.push("Distance was calculated from speed and active time. Other apps may not display this origin.".into()),
            Some(DistanceMethod::Mixed) => encoded.warnings.push("Distance was partly calculated from speed and active time. Other apps may not display this origin.".into()),
            Some(DistanceMethod::VirtualSpeed) => encoded.warnings.push("Distance was calculated from virtual speed and active time. Other apps may not display this origin.".into()),
            Some(DistanceMethod::MixedVirtual) => encoded.warnings.push("Distance was partly calculated from virtual speed and active time. Other apps may not display this origin.".into()),
            Some(DistanceMethod::Device) | None => {}
        }
        Ok(encoded)
    }

    fn timer_events(&self, id: &str) -> Result<Vec<(u64, RecordingEventKind)>, StoreError> {
        let mut timers = Vec::new();
        let mut stmt = self.connection.prepare("SELECT sequence,elapsed_ms,payload FROM activity_events WHERE activity_id=?1 ORDER BY sequence")?;
        let mut rows = stmt.query([id])?;
        let mut count = 0_u64;
        while let Some(row) = rows.next()? {
            count += 1;
            if unsigned(row, 0)? != count {
                return Err(StoreError::InvalidData);
            }
            let payload: String = row.get(2)?;
            let payload: serde_json::Value =
                serde_json::from_str(&payload).map_err(|_| StoreError::InvalidData)?;
            if payload.get("version").and_then(|v| v.as_u64()) != Some(1) {
                return Err(StoreError::InvalidData);
            }
            if payload.get("kind").and_then(|v| v.as_str()) == Some("timer") {
                let kind = recording::timer_action(&payload).ok_or(StoreError::InvalidData)?;
                timers.push((unsigned(row, 1)?, kind));
            }
        }
        let expected: u64 = self.connection.query_row(
            "SELECT event_sequence FROM activities WHERE id=?1",
            [id],
            |r| unsigned(r, 0),
        )?;
        if count != expected {
            return Err(StoreError::InvalidData);
        }
        Ok(timers)
    }
    pub(super) fn rides(&self, offset: u32) -> Result<Vec<SavedRide>, StoreError> {
        let mut stmt = self.connection.prepare(&saved_ride_query(
            "ORDER BY start_utc_ms DESC,id DESC LIMIT ?2 OFFSET ?1",
        ))?;
        stmt.query_map([offset, SAVED_RIDE_PAGE_SIZE], ride)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
    pub(super) fn weekly_totals(
        &self,
        week_starts_utc_ms: &[i64],
    ) -> Result<Vec<analysis::WeekTotal>, StoreError> {
        if week_starts_utc_ms.len().saturating_sub(1) > 53 {
            return Err(StoreError::InvalidWeekBoundaries);
        }
        let range = analysis::week_range(week_starts_utc_ms)
            .map_err(|_| StoreError::InvalidWeekBoundaries)?;
        let mut stmt = self.connection.prepare(&format!(
            "SELECT id,start_utc_ms,active_ms FROM activities
             WHERE {SAVED_RIDE_FILTER} AND start_utc_ms >= ?1 AND start_utc_ms < ?2
             ORDER BY start_utc_ms,id"
        ))?;
        let rides = stmt.query_map(params![range.start, range.end], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?, unsigned(row, 2)?))
        })?;
        let mut inputs = Vec::new();
        for ride in rides {
            let (id, start_utc_ms, active_ms) = ride?;
            let samples = self.read_samples(
                &id,
                "AND distance_m IS NOT NULL ORDER BY sequence DESC LIMIT 1",
            )?;
            let (distance, method) = self.activity_distance(&id, &samples, active_ms)?;
            inputs.push(analysis::WeeklyRide {
                start_utc_ms,
                active_ms,
                distance_m: distance.map(|d| d.value),
                distance_estimated: matches!(
                    method,
                    Some(
                        DistanceMethod::SpeedTime
                            | DistanceMethod::Mixed
                            | DistanceMethod::VirtualSpeed
                            | DistanceMethod::MixedVirtual
                    )
                ),
            });
        }
        analysis::weekly_totals(&inputs, week_starts_utc_ms).map_err(|error| match error {
            analysis::WeeklyTotalsError::InvalidBoundaries => StoreError::InvalidWeekBoundaries,
            analysis::WeeklyTotalsError::Overflow => StoreError::InvalidData,
        })
    }
    pub(super) fn activity(&self, id: &str) -> Result<SavedActivity, StoreError> {
        self.activity_data(id).map(|data| data.activity)
    }
    pub(super) fn activity_series(
        &self,
        id: &str,
        bucket_ms: Option<u64>,
    ) -> Result<analysis::RideSeries, StoreError> {
        let (ride, samples) = self.saved_ride_samples(id)?;
        let timers = self.timer_events(id)?;
        analysis::series(&samples, ride.elapsed_ms, &timers, bucket_ms).map_err(|error| match error
        {
            analysis::SeriesError::InvalidBucketWidth => StoreError::InvalidBucketWidth,
            analysis::SeriesError::Activity(_) => StoreError::InvalidData,
        })
    }
    fn saved_ride_samples(&self, id: &str) -> Result<(SavedRide, Vec<ActivitySample>), StoreError> {
        let ride = self
            .connection
            .query_row(&saved_ride_query("AND id=?1"), [id], ride)
            .optional()?
            .ok_or(StoreError::InvalidData)?;
        let version: i64 =
            self.connection
                .query_row("SELECT version FROM activities WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
        if version != 1 {
            return Err(StoreError::UnsupportedVersion(version));
        }
        if ride.active_ms > ride.elapsed_ms {
            return Err(StoreError::InvalidData);
        }
        let samples = self.samples(id)?;
        if samples.last().is_some_and(|s| s.end_ms > ride.elapsed_ms) {
            return Err(StoreError::InvalidData);
        }
        let expected: u64 = self.connection.query_row(
            "SELECT sample_sequence FROM activities WHERE id=?1",
            [id],
            |r| unsigned(r, 0),
        )?;
        if samples.len() as u64 != expected
            || samples
                .iter()
                .enumerate()
                .any(|(i, s)| s.sequence != i as u64 + 1)
        {
            return Err(StoreError::InvalidData);
        }
        Ok((ride, samples))
    }
    fn activity_data(&self, id: &str) -> Result<ActivityData, StoreError> {
        let (ride, samples) = self.saved_ride_samples(id)?;
        let active = ride.active_ms;
        let paused = ride.elapsed_ms - active;
        let mut sources_by_id = std::collections::BTreeMap::new();
        let mut stmt = self
            .connection
            .prepare("SELECT id,metadata FROM activity_sources WHERE activity_id=?1")?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let source: String = row.get(0)?;
            let json: String = row.get(1)?;
            let metadata: serde_json::Value =
                serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
            let label = match (
                metadata.get("device").and_then(|v| v.as_str()),
                metadata.get("channel").and_then(|v| v.as_str()),
            ) {
                (Some(device), Some(channel)) => format!("{device} · {channel}"),
                _ => source.clone(),
            };
            sources_by_id.insert(source, label);
        }
        let source_label = |id: &str| {
            sources_by_id
                .get(id)
                .cloned()
                .ok_or(StoreError::InvalidData)
        };
        let activity_summary =
            ActivitySummary::from_samples(&samples).map_err(|_| StoreError::InvalidData)?;
        for raw in samples
            .iter()
            .filter_map(|sample| sample.trainer_speed.as_ref())
        {
            source_label(&raw.source_id)?;
        }
        let mut metrics = Vec::new();
        for (index, name) in ["power", "heart_rate", "cadence", "speed"]
            .into_iter()
            .enumerate()
        {
            let coverage = activity_summary.metrics[index].map_or(0, |s| s.coverage_ms);
            let missing = active
                .checked_sub(coverage)
                .ok_or(StoreError::InvalidData)?;
            let fields: Vec<_> = samples.iter().filter_map(|s| s.metrics()[index]).collect();
            let sources: std::collections::BTreeSet<_> = fields
                .iter()
                .map(|f| source_label(&f.source_id))
                .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
            metrics.push(SavedMetric {
                metric: name.into(),
                mean: activity_summary.metrics[index].map(|s| s.mean),
                coverage_ms: coverage.to_string(),
                missing_active_ms: missing.to_string(),
                estimated: fields.iter().any(|f| f.quality == Quality::Estimated),
                sources: sources.into_iter().collect(),
            });
        }
        let distance_sources = samples
            .iter()
            .filter_map(|s| s.distance.as_ref())
            .map(|f| source_label(&f.source_id))
            .collect::<Result<std::collections::BTreeSet<_>, _>>()?
            .into_iter()
            .collect();
        let (distance, distance_method) = self.activity_distance(id, &samples, active)?;
        let summary = analysis::RideSummary {
            elapsed_ms: ride.elapsed_ms,
            active_ms: active,
            metrics: activity_summary.metrics,
            distance_m: distance.map(|d| d.value),
        };
        let ramp_ftp_estimate = if ride.workout_id.as_deref().is_some_and(is_ftp_test) {
            self.ramp_result(id, None, &samples)?
        } else {
            None
        };
        Ok(ActivityData {
            activity: SavedActivity {
                ride,
                paused_ms: paused.to_string(),
                metrics,
                work_kj: activity_summary.work_kj(),
                distance_m: summary.distance_m,
                distance_coverage_ms: distance.map_or(0, |d| d.coverage_ms).to_string(),
                distance_method,
                distance_sources,
                ramp_ftp_estimate,
            },
            samples,
            summary,
        })
    }

    fn activity_distance<'a>(
        &self,
        id: &str,
        samples: &'a [ActivitySample],
        active_ms: u64,
    ) -> Result<(Option<&'a MetricValue>, Option<DistanceMethod>), StoreError> {
        let last_distance = samples.iter().rev().find_map(|sample| {
            sample
                .distance
                .as_ref()
                .map(|distance| (sample.end_ms, distance))
        });
        let (last_distance_end, distance) =
            last_distance.map_or((0, None), |(end, distance)| (end, Some(distance)));
        if distance.is_some_and(|d| d.coverage_ms > active_ms) {
            return Err(StoreError::InvalidData);
        }
        let mut distance_method = None;
        let mut stmt = self.connection.prepare("SELECT payload FROM activity_events WHERE activity_id=?1 AND elapsed_ms<=?2 ORDER BY sequence")?;
        let mut rows = stmt.query(params![id, integer(last_distance_end)?])?;
        while let Some(row) = rows.next()? {
            let payload: String = row.get(0)?;
            let payload: serde_json::Value =
                serde_json::from_str(&payload).map_err(|_| StoreError::InvalidData)?;
            if let Some(method) = payload.get("distanceMethod") {
                if payload.get("version").and_then(|v| v.as_u64()) != Some(1)
                    || payload.get("kind").and_then(|v| v.as_str()) != Some("source")
                    || payload.get("metric").and_then(|v| v.as_str()) != Some("Distance")
                {
                    return Err(StoreError::InvalidData);
                }
                distance_method = Some(
                    serde_json::from_value(method.clone()).map_err(|_| StoreError::InvalidData)?,
                );
            }
        }
        Ok((distance, distance.and(distance_method)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Database, RideSeries, SavedRide, StoreError, WeekTotal, analysis};
    use crate::storage::{ActivityStore, SampleBatch, StoredEvent};
    use rusqlite::params;
    use serde_json::json;
    use training_core::{
        activity::{ActivitySample, MetricValue, Quality},
        recording::RecordingState,
    };

    #[tokio::test]
    async fn weekly_totals_include_completed_and_interrupted_rides_after_reopen() {
        use super::super::tests::{batch, sample};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rides.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        let starts = [1_766_962_800_000, 1_767_567_600_000, 1_768_172_400_000];
        for (id, start, state, distance) in [
            (
                "completed",
                starts[0],
                RecordingState::Completed,
                Some((8.0, "device")),
            ),
            (
                "interrupted",
                starts[1],
                RecordingState::Interrupted,
                Some((5.5, "mixed")),
            ),
            (
                "no-distance",
                starts[1] + 10,
                RecordingState::Completed,
                None,
            ),
            (
                "outside",
                starts[2],
                RecordingState::Completed,
                Some((10.0, "speed_time")),
            ),
        ] {
            store.create(id.into(), start).await.unwrap();
            store
                .with_database(move |db| db.source(id, "trainer", &serde_json::json!({})))
                .await
                .unwrap();
            let mut first = sample(1, "trainer");
            let mut events = vec![];
            if let Some((value, method)) = distance {
                first.distance = Some(MetricValue {
                    value,
                    coverage_ms: 1_000,
                    source_id: "trainer".into(),
                    quality: Quality::Estimated,
                });
                events.push(StoredEvent {
                    sequence: 1,
                    elapsed_ms: 1_000,
                    payload: json!({"version": 1, "kind": "source", "metric": "Distance", "distanceMethod": method}),
                });
            }
            store
                .append(
                    id.into(),
                    SampleBatch {
                        events,
                        state,
                        elapsed_ms: 2_500,
                        end_utc_ms: (state == RecordingState::Completed).then_some(start + 2_500),
                        ..batch(vec![first, sample(2, "trainer")])
                    },
                )
                .await
                .unwrap();
        }
        store.close().await.unwrap();
        let store = ActivityStore::open(path).await.unwrap();
        store
            .create("still-recording".into(), starts[1])
            .await
            .unwrap();
        let totals = store.weekly_totals(starts.to_vec()).await.unwrap();
        assert_eq!(
            serde_json::to_value(totals).unwrap(),
            json!([
                {"startUtcMs": "1766962800000", "rideCount": 1, "activeMs": "2000", "distanceM": 8.0,
                    "distanceIncludesEstimated": false, "ridesWithoutDistance": 0},
                {"startUtcMs": "1767567600000", "rideCount": 2, "activeMs": "4000", "distanceM": 5.5,
                    "distanceIncludesEstimated": true, "ridesWithoutDistance": 1}
            ])
        );
        assert_eq!(
            store.weekly_totals((0..54).collect()).await.unwrap().len(),
            53
        );
        assert!(matches!(
            store.weekly_totals((0..55).collect()).await,
            Err(StoreError::InvalidWeekBoundaries)
        ));
        store.close().await.unwrap();
    }

    #[test]
    fn weekly_totals_serialize_full_width_milliseconds_and_missing_distance() {
        let total = WeekTotal::from(analysis::WeekTotal {
            start_utc_ms: i64::MIN,
            active_ms: u64::MAX,
            ride_count: 1,
            rides_without_distance: 1,
            ..analysis::WeekTotal::default()
        });
        assert_eq!(
            serde_json::to_value(total).unwrap(),
            serde_json::json!({
                "startUtcMs": "-9223372036854775808", "rideCount": 1,
                "activeMs": "18446744073709551615", "distanceM": null,
                "distanceIncludesEstimated": false, "ridesWithoutDistance": 1
            })
        );
    }

    #[test]
    fn deletion_cascades_only_selected_saved_ride_and_rolls_back_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::open(dir.path().join("rides.sqlite")).unwrap();
        for id in ["selected", "other", "interrupted"] {
            db.create(id, 1000).unwrap();
            db.connection
                .execute(
                    "UPDATE activities SET state=?2 WHERE id=?1",
                    params![
                        id,
                        if id == "interrupted" {
                            "interrupted"
                        } else {
                            "completed"
                        }
                    ],
                )
                .unwrap();
            db.source(id, "power", &serde_json::json!({})).unwrap();
            db.connection
                .execute("INSERT INTO activity_events VALUES(?1,1,0,'{}')", [id])
                .unwrap();
            db.connection
                .execute(
                    "INSERT INTO activity_samples VALUES(?1,1,0,1000,0,NULL,NULL,NULL,'[]',NULL)",
                    [id],
                )
                .unwrap();
        }
        db.create("active", 2000).unwrap();
        assert!(db.delete_activity("active", false).is_err());
        assert!(db.delete_activity("missing", false).is_err());
        db.connection.execute_batch("CREATE TRIGGER fail_delete BEFORE DELETE ON activity_events BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
        assert!(db.delete_activity("selected", false).is_err());
        for table in [
            "activities",
            "activity_samples",
            "activity_events",
            "activity_sources",
        ] {
            assert_eq!(
                db.connection
                    .query_row(
                        &format!(
                            "SELECT count(*) FROM {table} WHERE {}=?1",
                            if table == "activities" {
                                "id"
                            } else {
                                "activity_id"
                            }
                        ),
                        ["selected"],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                1
            );
        }
        db.connection
            .execute_batch("DROP TRIGGER fail_delete;")
            .unwrap();
        db.delete_activity("selected", false).unwrap();
        db.delete_activity("interrupted", false).unwrap();
        for table in [
            "activities",
            "activity_samples",
            "activity_events",
            "activity_sources",
        ] {
            let key = if table == "activities" {
                "id"
            } else {
                "activity_id"
            };
            assert_eq!(
                db.connection
                    .query_row(
                        &format!(
                            "SELECT count(*) FROM {table} WHERE {key} IN ('selected','interrupted')"
                        ),
                        [],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
            assert_eq!(
                db.connection
                    .query_row(
                        &format!("SELECT count(*) FROM {table} WHERE {key}='other'"),
                        [],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                1
            );
        }
        assert!(
            db.connection
                .query_row("SELECT id FROM activities WHERE id='active'", [], |r| {
                    r.get::<_, String>(0)
                })
                .is_ok()
        );
    }
    #[test]
    fn ride_numbers_remain_decimal_strings_at_the_ipc_boundary() {
        let ride = SavedRide {
            id: "ride".into(),
            start_utc_ms: i64::MIN,
            state: "completed".into(),
            elapsed_ms: u64::MAX,
            active_ms: 0,
            interruption_reason: None,
            workout_id: None,
        };
        let json = serde_json::to_value(ride).unwrap();
        assert_eq!(json["startUtcMs"], "-9223372036854775808");
        assert_eq!(json["elapsedMs"], "18446744073709551615");
        assert_eq!(json["activeMs"], "0");
    }
    #[test]
    fn series_preserves_decimal_times_and_missing_buckets_at_the_ipc_boundary() {
        let series = RideSeries::from(analysis::RideSeries {
            bucket_ms: u64::MAX,
            pause_spans: vec![(u64::MAX - 1, u64::MAX)],
            power: vec![Some(analysis::Bucket {
                mean: 0.0,
                coverage_ms: u64::MAX,
                estimated: false,
            })],
            heart_rate: vec![None],
            cadence: vec![None],
            speed: vec![None],
        });
        assert_eq!(
            serde_json::to_value(series).unwrap(),
            serde_json::json!({
                "bucketMs": "18446744073709551615",
                "pauseSpans": [["18446744073709551614", "18446744073709551615"]],
                "power": [{ "mean": 0.0, "coverageMs": "18446744073709551615", "estimated": false }],
                "heartRate": [null],
                "cadence": [null],
                "speed": [null]
            })
        );
    }
    #[tokio::test]
    async fn saved_summary_preserves_zero_partial_coverage_gaps_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rides.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert!(store.rides(0).await.unwrap().is_empty());
        store.create("ride".into(), 1000).await.unwrap();
        store
            .source_metadata(
                "ride".into(),
                "power".into(),
                serde_json::json!({"device":"trainer","channel":"Ftms","generation":"1"}),
            )
            .await
            .unwrap();
        let zero = MetricValue {
            value: 0.0,
            coverage_ms: 250,
            source_id: "power".into(),
            quality: Quality::Measured,
        };
        let first = ActivitySample {
            sequence: 1,
            start_ms: 0,
            end_ms: 500,
            power: Some(zero.clone()),
            heart_rate: None,
            cadence: None,
            speed: None,
            trainer_speed: None,
            distance: None,
        };
        let second = ActivitySample {
            sequence: 2,
            start_ms: 1000,
            end_ms: 1500,
            power: Some(MetricValue {
                value: 200.0,
                coverage_ms: 500,
                ..zero
            }),
            ..first.clone()
        };
        store
            .append(
                "ride".into(),
                SampleBatch {
                    start_utc_ms: None,
                    samples: vec![first, second],
                    events: [
                        (0, "Started"),
                        (500, "Paused"),
                        (1000, "Resumed"),
                        (2000, "FinishRequested"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (elapsed_ms, action))| StoredEvent {
                        sequence: index as u64 + 1,
                        elapsed_ms,
                        payload: serde_json::json!({"version":1,"kind":"timer","action":action}),
                    })
                    .collect(),
                    elapsed_ms: 2000,
                    active_ms: 1500,
                    state: RecordingState::Completed,
                    end_utc_ms: Some(3000),
                },
            )
            .await
            .unwrap();
        store.create("interrupted".into(), 4000).await.unwrap();
        store.recover().await.unwrap();
        store.close().await.unwrap();
        let store = ActivityStore::open(path).await.unwrap();
        let rides = store.rides(0).await.unwrap();
        assert_eq!(rides.len(), 2);
        assert_eq!(rides[0].state, "interrupted");
        let detail = store.activity("ride".into()).await.unwrap();
        assert_eq!(detail.paused_ms, "500");
        assert!((detail.metrics[0].mean.unwrap() - 400.0 / 3.0).abs() < 1e-9);
        assert_eq!(detail.metrics[0].sources, ["trainer · Ftms"]);
        assert_eq!(detail.metrics[0].coverage_ms, "750");
        assert_eq!(detail.metrics[0].missing_active_ms, "750");
        assert_eq!(detail.metrics[1].mean, None);
        assert_eq!(detail.metrics[1].missing_active_ms, "1500");
        assert_eq!(detail.distance_m, None);
        let series = store.activity_series("ride".into(), None).await.unwrap();
        assert_eq!(series.bucket_ms, "1000");
        assert_eq!(series.power.len(), 2);
        assert_eq!(series.power[1].as_ref().unwrap().mean, 200.0);
        assert_eq!(series.pause_spans, [("500".to_owned(), "1000".to_owned())]);
        let series = store
            .activity_series("ride".into(), Some(500))
            .await
            .unwrap();
        assert_eq!(series.bucket_ms, "500");
        assert_eq!(series.power.len(), 4);
        assert!(matches!(
            store.activity_series("ride".into(), Some(0)).await,
            Err(StoreError::InvalidBucketWidth)
        ));
        assert_eq!(
            store.activity("interrupted".into()).await.unwrap().metrics[0].mean,
            None
        );
        assert!(matches!(
            store.activity("missing".into()).await,
            Err(StoreError::InvalidData)
        ));
        assert!(matches!(
            store.activity_series("missing".into(), None).await,
            Err(StoreError::InvalidData)
        ));
        store.close().await.unwrap();
    }
    #[test]
    fn history_pages_and_damaged_activity_do_not_hide_other_rides() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::open(dir.path().join("rides.sqlite")).unwrap();
        for i in 0..52 {
            db.create(&format!("ride-{i:02}"), i).unwrap();
        }
        db.recover().unwrap();
        assert_eq!(db.rides(0).unwrap().len(), 50);
        assert_eq!(db.rides(50).unwrap().len(), 2);
        assert_eq!(db.rides(0).unwrap()[0].id, "ride-51");
        db.source("ride-00", "power", &serde_json::json!({}))
            .unwrap();
        db.connection.execute("INSERT INTO activity_samples VALUES('ride-00',1,0,1000,20,NULL,NULL,NULL,'[]',NULL)", []).unwrap();
        assert!(matches!(
            db.activity("ride-00"),
            Err(StoreError::InvalidData)
        ));
        assert!(db.activity("ride-01").is_ok());
        db.connection.execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE activities SET version=2 WHERE id='ride-02'; PRAGMA ignore_check_constraints=OFF;").unwrap();
        assert!(matches!(
            db.activity("ride-02"),
            Err(StoreError::UnsupportedVersion(2))
        ));
        assert_eq!(db.rides(0).unwrap().len(), 50);
    }
}
