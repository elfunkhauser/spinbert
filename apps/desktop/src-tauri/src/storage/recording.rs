use super::{ActivityStore, Database, StoreError, integer, unsigned, workout_contexts};
use rusqlite::{Connection, params};
use std::collections::BTreeMap;
use training_core::{
    activity::{ActivitySample, MetricValue, Quality},
    recording::RecordingState,
    workout::check_id,
};

type Metadata = [Option<(u64, String, bool)>; 5];
pub(super) const MAX_ACTIVITIES: u32 = 100_000;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum SampleMetadata {
    Legacy(Metadata),
    WithTrainerSpeed {
        metrics: Metadata,
        trainer_speed: (f64, u64, String, bool),
    },
}

#[derive(Debug, Clone)]
pub struct StoredEvent {
    pub sequence: u64,
    pub elapsed_ms: u64,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct SampleBatch {
    /// Finalize a reserved activity's time anchor with its first committed batch only.
    pub start_utc_ms: Option<i64>,
    pub samples: Vec<ActivitySample>,
    pub events: Vec<StoredEvent>,
    pub elapsed_ms: u64,
    pub active_ms: u64,
    pub state: RecordingState,
    pub end_utc_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedPosition {
    pub activity_id: String,
    pub sample_sequence: u64,
    pub event_sequence: u64,
    pub elapsed_ms: u64,
    pub active_ms: u64,
    pub state: String,
}

pub(crate) fn state_name(state: RecordingState) -> Result<&'static str, StoreError> {
    match state {
        RecordingState::Recording => Ok("recording"),
        RecordingState::Paused => Ok("paused"),
        RecordingState::Finishing => Ok("finishing"),
        RecordingState::Completed => Ok("completed"),
        RecordingState::Interrupted => Ok("interrupted"),
        RecordingState::Idle => Err(StoreError::InvalidData),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "training_core::recording::RecordingEventKind")]
enum TimerActionDocument {
    Started,
    Paused,
    Resumed,
    Gap,
    FinishRequested,
    Completed,
    Interrupted,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub(crate) struct TimerAction(
    #[serde(with = "TimerActionDocument")] pub(crate) training_core::recording::RecordingEventKind,
);

pub(super) fn timer_action(
    payload: &serde_json::Value,
) -> Option<training_core::recording::RecordingEventKind> {
    use serde::Deserialize;
    let action = payload.get("action")?.as_str()?;
    TimerAction::deserialize(
        serde::de::value::StrDeserializer::<serde::de::value::Error>::new(action),
    )
    .ok()
    .map(|action| action.0)
}

pub(super) fn valid_event(
    connection: &Connection,
    binding_contexts: &mut workout_contexts::BindingContexts,
    activity_id: &str,
    sequence: u64,
    elapsed_ms: u64,
    value: &serde_json::Value,
) -> Result<bool, StoreError> {
    if value.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return Ok(false);
    }
    match value.get("kind").and_then(|v| v.as_str()) {
        Some("timer") => Ok(timer_action(value).is_some()),
        Some("source" | "gap" | "clock" | "storage") => Ok(true),
        Some("trainer_baseline") => Ok(sequence == 2
            && elapsed_ms == 0
            && crate::storage::events::trainer_baseline_events::valid(value)),
        Some("trainer_request") => Ok(crate::storage::events::trainer_request_events::valid(value)),
        Some("workout_binding") => workout_contexts::valid_binding_event(
            connection,
            binding_contexts,
            activity_id,
            sequence,
            value,
        ),
        Some("workout") => {
            let Some(execution_id) = crate::storage::events::workout_events::execution_id(value)
            else {
                return Ok(false);
            };
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM workout_contexts WHERE activity_id=?1 AND execution_id=?2)",
                params![activity_id, execution_id],
                |row| row.get(0),
            )?)
        }
        _ => Ok(false),
    }
}
pub(super) const RECOVERY_SQL: &str = "INSERT INTO activity_events(activity_id,sequence,elapsed_ms,payload) SELECT id,event_sequence+1,elapsed_ms,json_object('version',1,'kind','storage','reason','process_recovery') FROM activities WHERE state IN ('recording','paused','finishing'); UPDATE activities SET state='interrupted',interruption_reason='process_recovery',event_sequence=event_sequence+1 WHERE state IN ('recording','paused','finishing');";

impl ActivityStore {
    pub async fn create(&self, id: String, start_utc_ms: i64) -> Result<(), StoreError> {
        self.run(move |db| db.create(&id, start_utc_ms)).await
    }
    pub async fn source_metadata(
        &self,
        activity_id: String,
        source_id: String,
        metadata: serde_json::Value,
    ) -> Result<(), StoreError> {
        self.run(move |db| db.source(&activity_id, &source_id, &metadata))
            .await
    }
    pub async fn recover(&self) -> Result<Vec<CommittedPosition>, StoreError> {
        self.run(move |db| db.recover()).await
    }
    pub async fn append(
        &self,
        activity_id: String,
        batch: SampleBatch,
    ) -> Result<CommittedPosition, StoreError> {
        self.run(move |db| db.append(&activity_id, &batch)).await
    }
}

pub(super) fn insert_activity(
    connection: &Connection,
    id: &str,
    start_utc_ms: i64,
) -> Result<(), StoreError> {
    check_id(id).map_err(|_| StoreError::InvalidData)?;
    connection.execute(
        "INSERT INTO activities(id,sport,environment,start_utc_ms,state)
         VALUES(?1,'cycling','indoor',?2,'recording')",
        params![id, start_utc_ms],
    )?;
    Ok(())
}

impl Database {
    pub(super) fn create(&mut self, id: &str, start_utc_ms: i64) -> Result<(), StoreError> {
        insert_activity(&self.connection, id, start_utc_ms)
    }
    pub(crate) fn source(
        &mut self,
        activity_id: &str,
        source_id: &str,
        metadata: &serde_json::Value,
    ) -> Result<(), StoreError> {
        check_id(source_id).map_err(|_| StoreError::InvalidData)?;
        let json = serde_json::to_string(metadata).map_err(|_| StoreError::InvalidData)?;
        if json.len() > 4096 {
            return Err(StoreError::InvalidData);
        }
        self.connection.execute(
            "INSERT INTO activity_sources(activity_id,id,metadata) VALUES(?1,?2,?3) ON CONFLICT(activity_id,id) DO NOTHING",
            params![activity_id, source_id,json],
        )?;
        Ok(())
    }
    pub(super) fn recover(&mut self) -> Result<Vec<CommittedPosition>, StoreError> {
        let tx = self.connection.transaction()?;
        let unfinished: u32 = tx.query_row(
            "SELECT count(*) FROM (
                SELECT 1 FROM activities WHERE state IN ('recording','paused','finishing') LIMIT ?1
            )",
            [MAX_ACTIVITIES + 1],
            |r| r.get(0),
        )?;
        if unfinished > MAX_ACTIVITIES {
            return Err(StoreError::InvalidData);
        }
        let recovered = {
            let mut stmt=tx.prepare("SELECT id,sample_sequence,event_sequence,elapsed_ms,active_ms FROM activities WHERE state IN ('recording','paused','finishing') ORDER BY id")?;
            stmt.query_map([], |r| {
                Ok(CommittedPosition {
                    activity_id: r.get(0)?,
                    sample_sequence: unsigned(r, 1)?,
                    event_sequence: unsigned(r, 2)? + 1,
                    elapsed_ms: unsigned(r, 3)?,
                    active_ms: unsigned(r, 4)?,
                    state: "interrupted".into(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        tx.execute_batch(RECOVERY_SQL)?;
        tx.commit()?;
        Ok(recovered)
    }
    pub(super) fn append(
        &mut self,
        activity_id: &str,
        batch: &SampleBatch,
    ) -> Result<CommittedPosition, StoreError> {
        if batch.samples.len() > 1_024 || batch.events.len() > 256 {
            return Err(StoreError::InvalidData);
        }
        training_core::activity::summarize(&batch.samples).map_err(|_| StoreError::InvalidData)?;
        let target_state = state_name(batch.state)?;
        if (batch.state == RecordingState::Completed) != batch.end_utc_ms.is_some() {
            return Err(StoreError::InvalidData);
        }
        let tx = self.connection.transaction()?;
        let (mut sequence, mut end, mut event_sequence, old_active, state): (u64, u64, u64, u64, String) = tx.query_row(
            "SELECT sample_sequence,elapsed_ms,event_sequence,active_ms,state FROM activities WHERE id=?1",
            [activity_id],
            |r| Ok((unsigned(r, 0)?, unsigned(r, 1)?, unsigned(r, 2)?, unsigned(r, 3)?, r.get(4)?)),
        )?;
        if let Some(start_utc_ms) = batch.start_utc_ms {
            if sequence != 0
                || event_sequence != 0
                || end != 0
                || old_active != 0
                || state != "recording"
                || (batch.samples.is_empty() && batch.events.is_empty())
            {
                return Err(StoreError::InvalidData);
            }
            tx.execute(
                "UPDATE activities SET start_utc_ms=?1 WHERE id=?2",
                params![start_utc_ms, activity_id],
            )?;
        }
        if matches!(state.as_str(), "completed" | "interrupted") {
            if state == target_state
                && batch.samples.is_empty()
                && batch.events.is_empty()
                && batch.elapsed_ms == end
                && batch.active_ms == old_active
            {
                return Ok(CommittedPosition {
                    activity_id: activity_id.into(),
                    sample_sequence: sequence,
                    event_sequence,
                    elapsed_ms: end,
                    active_ms: old_active,
                    state,
                });
            }
            return Err(StoreError::InvalidData);
        }
        if state == "finishing"
            && !matches!(
                batch.state,
                RecordingState::Finishing | RecordingState::Completed | RecordingState::Interrupted
            )
        {
            return Err(StoreError::InvalidData);
        }
        if batch.elapsed_ms < end
            || batch.active_ms < old_active
            || batch.active_ms > batch.elapsed_ms
        {
            return Err(StoreError::InvalidData);
        }
        for sample in &batch.samples {
            if sample.sequence != sequence.checked_add(1).ok_or(StoreError::InvalidData)?
                || sample.start_ms < end
                || sample.end_ms > batch.elapsed_ms
            {
                return Err(StoreError::InvalidData);
            }
            for field in sample
                .metrics()
                .into_iter()
                .flatten()
                .chain(sample.distance.iter())
                .chain(sample.trainer_speed.iter())
            {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM activity_sources WHERE activity_id=?1 AND id=?2)",
                    params![activity_id, field.source_id],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(StoreError::InvalidData);
                }
            }
            let [power, heart_rate, cadence, speed] = sample.metrics();
            let fields = [power, heart_rate, cadence, speed, sample.distance.as_ref()];
            let metadata: Metadata = fields.map(|f| {
                f.map(|f| {
                    (
                        f.coverage_ms,
                        f.source_id.clone(),
                        f.quality == Quality::Estimated,
                    )
                })
            });
            let metadata = match &sample.trainer_speed {
                Some(raw) => SampleMetadata::WithTrainerSpeed {
                    metrics: metadata,
                    trainer_speed: (
                        raw.value,
                        raw.coverage_ms,
                        raw.source_id.clone(),
                        raw.quality == Quality::Estimated,
                    ),
                },
                None => SampleMetadata::Legacy(metadata),
            };
            let json = serde_json::to_string(&metadata).map_err(|_| StoreError::InvalidData)?;
            let values = fields.map(|f| f.map(|f| f.value));
            tx.execute("INSERT INTO activity_samples(activity_id,sequence,start_ms,end_ms,power,heart_rate,cadence,speed,metadata,distance_m) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![activity_id,integer(sample.sequence)?,integer(sample.start_ms)?,integer(sample.end_ms)?,values[0],values[1],values[2],values[3],json,values[4]])?;
            sequence = sample.sequence;
            end = sample.end_ms;
        }
        let mut binding_contexts = BTreeMap::new();
        for event in &batch.events {
            if event.sequence
                != event_sequence
                    .checked_add(1)
                    .ok_or(StoreError::InvalidData)?
                || event.elapsed_ms > batch.elapsed_ms
                || !valid_event(
                    &tx,
                    &mut binding_contexts,
                    activity_id,
                    event.sequence,
                    event.elapsed_ms,
                    &event.payload,
                )?
            {
                return Err(StoreError::InvalidData);
            }
            let payload =
                serde_json::to_string(&event.payload).map_err(|_| StoreError::InvalidData)?;
            if payload.len() > 4_096 {
                return Err(StoreError::InvalidData);
            }
            tx.execute("INSERT INTO activity_events(activity_id,sequence,elapsed_ms,payload) VALUES(?1,?2,?3,?4)", params![activity_id,integer(event.sequence)?,integer(event.elapsed_ms)?,payload])?;
            event_sequence = event.sequence;
        }
        tx.execute(
            "UPDATE activities SET sample_sequence=?2,elapsed_ms=?3,active_ms=?4,event_sequence=?5,state=?6,end_utc_ms=?7,interruption_reason=CASE WHEN ?6='interrupted' THEN 'storage_or_input_gap' ELSE NULL END WHERE id=?1",
            params![activity_id, integer(sequence)?, integer(batch.elapsed_ms)?, integer(batch.active_ms)?, integer(event_sequence)?,target_state,batch.end_utc_ms],
        )?;
        tx.commit()?;
        Ok(CommittedPosition {
            activity_id: activity_id.into(),
            sample_sequence: sequence,
            event_sequence,
            elapsed_ms: batch.elapsed_ms,
            active_ms: batch.active_ms,
            state: target_state.into(),
        })
    }
    pub(crate) fn samples(&self, activity_id: &str) -> Result<Vec<ActivitySample>, StoreError> {
        self.read_samples(activity_id, "ORDER BY sequence")
    }
    pub(super) fn read_samples(
        &self,
        activity_id: &str,
        filter: &str,
    ) -> Result<Vec<ActivitySample>, StoreError> {
        let mut stmt = self.connection.prepare(&format!(
            "SELECT sequence,start_ms,end_ms,power,heart_rate,cadence,speed,distance_m,metadata
             FROM activity_samples WHERE activity_id=?1 {filter}"
        ))?;
        let mut rows = stmt.query([activity_id])?;
        let mut samples = Vec::new();
        while let Some(row) = rows.next()? {
            let json: String = row.get(8)?;
            let metadata: SampleMetadata =
                serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
            let (metadata, trainer_speed) = match metadata {
                SampleMetadata::Legacy(metrics) => (metrics, None),
                SampleMetadata::WithTrainerSpeed {
                    metrics,
                    trainer_speed: (value, coverage_ms, source_id, estimated),
                } => (
                    metrics,
                    Some(MetricValue {
                        value,
                        coverage_ms,
                        source_id,
                        quality: if estimated {
                            Quality::Estimated
                        } else {
                            Quality::Measured
                        },
                    }),
                ),
            };
            let mut fields: [Option<MetricValue>; 5] = std::array::from_fn(|_| None);
            for (i, meta) in metadata.into_iter().enumerate() {
                let value: Option<f64> = row.get(3 + i)?;
                fields[i] = match (value, meta) {
                    (None, None) => None,
                    (Some(value), Some((coverage_ms, source_id, estimated))) => Some(MetricValue {
                        value,
                        coverage_ms,
                        source_id,
                        quality: if estimated {
                            Quality::Estimated
                        } else {
                            Quality::Measured
                        },
                    }),
                    _ => return Err(StoreError::InvalidData),
                };
            }
            let [power, heart_rate, cadence, speed, distance] = fields;
            samples.push(ActivitySample {
                sequence: unsigned(row, 0)?,
                start_ms: unsigned(row, 1)?,
                end_ms: unsigned(row, 2)?,
                power,
                heart_rate,
                cadence,
                speed,
                trainer_speed,
                distance,
            });
        }
        training_core::activity::summarize(&samples).map_err(|_| StoreError::InvalidData)?;
        Ok(samples)
    }
}
