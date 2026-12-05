//! Atomic context/activity association. Readback is historical data, not a start receipt.
use super::{
    ActivityStore, Database, StoreError, athlete, check_table_bounds, integer,
    recording::insert_activity, validate_rows, workouts,
};
use crate::workout_context::PreparedContext;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

pub const WORKOUT_CONTEXT_PAGE_SIZE: u32 = 20;

#[derive(Debug, Clone, Copy)]
pub enum ActivityAssociation {
    Create { start_utc_ms: i64 },
    Existing,
}
#[derive(Debug)]
pub struct CommittedContext {
    context: PreparedContext,
}
impl CommittedContext {
    pub fn context(&self) -> &PreparedContext {
        &self.context
    }
    pub fn into_context(self) -> PreparedContext {
        self.context
    }
}
pub(super) fn decode(
    execution: String,
    activity: String,
    workout: String,
    prepared: i64,
    document: String,
) -> Result<PreparedContext, StoreError> {
    let context = PreparedContext::decode_json(&document).map_err(|_| StoreError::InvalidData)?;
    if context.execution_id() != execution
        || context.activity_id() != activity
        || context.plan().workout().header().id != workout
        || context.plan().prepared_at_utc_ms() != prepared
    {
        return Err(StoreError::InvalidData);
    }
    Ok(context)
}
impl ActivityStore {
    pub async fn commit_workout_context(
        &self,
        context: PreparedContext,
        association: ActivityAssociation,
    ) -> Result<CommittedContext, StoreError> {
        self.run_with_maintenance_permit(move |db| db.commit_workout_context(context, association))
            .await
    }
}
pub(super) fn read_context(
    connection: &Connection,
    execution_id: &str,
) -> Result<Option<PreparedContext>, StoreError> {
    let row:Option<(String,String,i64,String)>=connection.query_row("SELECT activity_id,workout_id,prepared_utc_ms,document FROM workout_contexts WHERE execution_id=?1",[execution_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    row.map(|(activity, workout, prepared, document)| {
        decode(
            execution_id.to_owned(),
            activity,
            workout,
            prepared,
            document,
        )
    })
    .transpose()
}
pub(super) const WORKOUT_START_EVENT: &str =
    "json_extract(payload,'$.kind')='workout' AND json_extract(payload,'$.fact.action')='started'";

pub(super) fn started(
    connection: &Connection,
    activity_id: &str,
    execution_id: &str,
    before: Option<u64>,
) -> Result<bool, StoreError> {
    Ok(connection.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM activity_events WHERE activity_id=?1 AND json_extract(payload,'$.executionId')=?2 AND {WORKOUT_START_EVENT} AND (?3 IS NULL OR sequence<?3))"),
        params![activity_id,execution_id,before.map(integer).transpose()?],|row|row.get(0),
    )?)
}
pub(super) type BindingContexts = BTreeMap<String, Option<(String, String, u64)>>;

pub(super) fn valid_binding_event(
    connection: &Connection,
    contexts: &mut BindingContexts,
    activity_id: &str,
    sequence: u64,
    value: &serde_json::Value,
) -> Result<bool, StoreError> {
    let Some(binding) = crate::storage::events::workout_binding_events::decode(value) else {
        return Ok(false);
    };
    let context = match contexts.entry(binding.execution_id().into()) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => {
            let context = read_context(connection, binding.execution_id())?.and_then(|context| {
                let initial = context.erg_preview()?;
                Some((
                    context.activity_id().into(),
                    initial.device_id().into(),
                    initial.generation(),
                ))
            });
            entry.insert(context)
        }
    };
    let Some((context_activity, device, generation)) = context.as_ref() else {
        return Ok(false);
    };
    if context_activity != activity_id
        || device != binding.device_id()
        || binding.generation() <= *generation
        || !started(
            connection,
            activity_id,
            binding.execution_id(),
            Some(sequence),
        )?
    {
        return Ok(false);
    }
    let previous: Option<String>=connection.query_row(
        "SELECT payload FROM activity_events WHERE activity_id=?1 AND sequence<?2 AND json_extract(payload,'$.kind')='workout_binding' AND json_extract(payload,'$.executionId')=?3 ORDER BY sequence DESC LIMIT 1",
        params![activity_id,integer(sequence)?,binding.execution_id()],|row|row.get(0),
    ).optional()?;
    if let Some(previous) = previous {
        let value: serde_json::Value =
            serde_json::from_str(&previous).map_err(|_| StoreError::InvalidData)?;
        let Some(previous) = crate::storage::events::workout_binding_events::decode(&value) else {
            return Ok(false);
        };
        // Another explicitly requested attempt on the same connection is allowed after cancellation.
        if binding.generation() < previous.generation() {
            return Ok(false);
        }
    }
    Ok(true)
}
impl Database {
    pub(super) fn commit_workout_context(
        &mut self,
        context: PreparedContext,
        association: ActivityAssociation,
    ) -> Result<CommittedContext, StoreError> {
        let document = context.encode_json().map_err(|_| StoreError::InvalidData)?;
        let existing = self.workout_context(context.execution_id())?;
        if existing
            .as_ref()
            .is_some_and(|previous| previous != &context)
        {
            return Err(StoreError::InvalidData);
        }
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if started(&tx, context.activity_id(), context.execution_id(), None)? {
            return Err(StoreError::InvalidData);
        }
        let athlete = context.plan().settings();
        if athlete::read_revision(&tx, &athlete.snapshot().revision)?
            .as_ref()
            .is_some_and(|stored| stored != athlete)
        {
            return Err(StoreError::InvalidData);
        }
        let activity: Option<(String, i64)> = tx
            .query_row(
                "SELECT state,start_utc_ms FROM activities WHERE id=?1",
                [context.activity_id()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match (association, activity) {
            (ActivityAssociation::Create { start_utc_ms }, None) => {
                insert_activity(&tx, context.activity_id(), start_utc_ms)?;
            }
            (ActivityAssociation::Create { start_utc_ms }, Some((state, stored_start)))
                if existing.is_some()
                    && stored_start == start_utc_ms
                    && matches!(state.as_str(), "recording" | "paused") => {}
            (ActivityAssociation::Existing, Some((state, _)))
                if matches!(state.as_str(), "recording" | "paused") => {}
            _ => return Err(StoreError::InvalidData),
        }
        workouts::save_revision(&tx, context.plan().workout())?;
        if existing.is_none() {
            tx.execute("INSERT INTO workout_contexts(execution_id,activity_id,workout_id,prepared_utc_ms,document) VALUES(?1,?2,?3,?4,?5)",params![context.execution_id(),context.activity_id(),context.plan().workout().header().id,context.plan().prepared_at_utc_ms(),document])?;
        }
        tx.commit()?;
        Ok(CommittedContext { context })
    }
    pub(crate) fn workout_context(
        &self,
        execution_id: &str,
    ) -> Result<Option<PreparedContext>, StoreError> {
        read_context(&self.connection, execution_id)
    }
    #[cfg(test)]
    pub(crate) fn workout_context_ids(
        &self,
        activity_id: &str,
        offset: u32,
    ) -> Result<Vec<String>, StoreError> {
        let mut query=self.connection.prepare("SELECT execution_id FROM workout_contexts WHERE activity_id=?1 ORDER BY sequence LIMIT ?3 OFFSET ?2")?;
        Ok(query
            .query_map(
                params![activity_id, offset, WORKOUT_CONTEXT_PAGE_SIZE],
                |r| r.get(0),
            )?
            .collect::<Result<_, _>>()?)
    }
    pub(super) fn validate_workout_contexts(&self) -> Result<(), StoreError> {
        check_table_bounds(
            &self.connection,
            "workout_contexts",
            "document",
            100_000,
            training_core::workout::MAX_CONTEXT_BYTES,
        )?;
        validate_rows(
            &self.connection,
            "SELECT execution_id,activity_id,workout_id,prepared_utc_ms,document FROM workout_contexts ORDER BY sequence",
            |row| {
                decode(
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                )
                .map(|_| ())
            },
        )
    }
}
#[cfg(test)]
pub(super) mod tests;
