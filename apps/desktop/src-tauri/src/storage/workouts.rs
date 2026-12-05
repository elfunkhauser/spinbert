use super::{
    ActivityStore, Database, StoreError, check_table_bounds, insert_immutable, validate_rows,
};
use crate::workout_document::WorkoutDocument;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use training_core::workout::Workout;
use ts_rs::TS;

pub const WORKOUT_LIBRARY_PAGE_SIZE: u32 = 20;
pub const BUILT_IN_WORKOUT_PREFIX: &str = "spinbert-";
pub(crate) const RAMP_TEST_ID: &str = "spinbert-ramp-test-v3";
pub(crate) const TWENTY_MINUTE_TEST_ID: &str = "spinbert-20-minute-test-v1";
pub(crate) const TEST_COOLDOWN_SECONDS: u64 = 600;

pub(crate) fn twenty_minute_block(plan: &training_core::workout::ResolvedWorkout) -> Option<usize> {
    // The immutable protocol ends with the scored effort followed by cool-down.
    if plan.workout().header().id != TWENTY_MINUTE_TEST_ID {
        return None;
    }
    plan.occurrences().len().checked_sub(2)
}
pub(crate) fn is_ramp_test(id: &str) -> bool {
    id == RAMP_TEST_ID
        || id
            .strip_prefix(RAMP_TEST_ID)
            .and_then(|suffix| suffix.strip_prefix('-'))
            .is_some_and(|cap| cap.parse::<u32>().is_ok())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WorkoutListing {
    pub id: String,
    pub name: String,
}
fn decode(id: String, document: String) -> Result<Workout, StoreError> {
    let workout = WorkoutDocument::decode_json(&document).map_err(|_| StoreError::InvalidData)?;
    if workout.header().id != id {
        return Err(StoreError::InvalidData);
    }
    Ok(workout)
}
impl ActivityStore {
    /// The document ID is immutable. Editing retains step IDs but needs a new document ID.
    pub async fn save_workout(
        &self,
        workout: Workout,
        replaces: Option<String>,
    ) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| db.save_workout(workout, replaces.as_deref()))
            .await
    }
    pub async fn delete_workout(&self, id: String, deleted_utc_ms: i64) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| {
            delete_revision(&db.connection, &id, Some(deleted_utc_ms))
        })
        .await
    }
    pub async fn workout_revision(&self, id: String) -> Result<Option<Workout>, StoreError> {
        self.run(move |db| db.workout_revision(&id)).await
    }
    /// At most twenty small listing entries; documents are validated one at a time.
    pub async fn workout_revisions(&self, offset: u32) -> Result<Vec<WorkoutListing>, StoreError> {
        self.run(move |db| db.workout_revisions(offset)).await
    }
}
fn read_revision(connection: &Connection, id: &str) -> Result<Option<Workout>, StoreError> {
    let document: Option<String> = connection
        .query_row(
            "SELECT document FROM workout_revisions WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    document
        .map(|document| decode(id.to_owned(), document))
        .transpose()
}
pub(super) fn save_revision(connection: &Connection, workout: &Workout) -> Result<(), StoreError> {
    let document = WorkoutDocument::encode_json(workout).map_err(|_| StoreError::InvalidData)?;
    let id = &workout.header().id;
    insert_immutable(read_revision(connection, id)?, workout, || {
        connection.execute(
            "INSERT INTO workout_revisions(id,document) VALUES(?1,?2)",
            params![id, document],
        )
    })
}
fn delete_revision(
    connection: &Connection,
    id: &str,
    deleted_utc_ms: Option<i64>,
) -> Result<(), StoreError> {
    connection.execute(
        "INSERT OR IGNORE INTO deleted_workouts(workout_id,deleted_utc_ms)
         SELECT id,COALESCE(?2, CAST(unixepoch('subsec') * 1000 AS INTEGER))
         FROM workout_revisions WHERE id=?1",
        params![id, deleted_utc_ms],
    )?;
    Ok(())
}

impl Database {
    fn save_workout(&mut self, workout: Workout, replaces: Option<&str>) -> Result<(), StoreError> {
        let Some(id) = replaces else {
            return save_revision(&self.connection, &workout);
        };
        if id == workout.header().id {
            return Err(StoreError::InvalidData);
        }
        let tx = self.connection.transaction()?;
        delete_revision(&tx, id, None)?;
        save_revision(&tx, &workout)?;
        tx.commit()?;
        Ok(())
    }
    pub(super) fn workout_revision(&self, id: &str) -> Result<Option<Workout>, StoreError> {
        read_revision(&self.connection, id)
    }
    pub(super) fn workout_revisions(&self, offset: u32) -> Result<Vec<WorkoutListing>, StoreError> {
        let mut query = self.connection.prepare(
            "SELECT id,document FROM workout_revisions
             WHERE id NOT GLOB ?3
             AND NOT EXISTS (SELECT 1 FROM deleted_workouts WHERE workout_id=workout_revisions.id)
             ORDER BY sequence DESC LIMIT ?2 OFFSET ?1",
        )?;
        let mut rows = query.query(params![
            offset,
            WORKOUT_LIBRARY_PAGE_SIZE,
            format!("{BUILT_IN_WORKOUT_PREFIX}*")
        ])?;
        let mut listings = Vec::new();
        while let Some(row) = rows.next()? {
            let workout = decode(row.get(0)?, row.get(1)?)?;
            listings.push(WorkoutListing {
                id: workout.header().id.clone(),
                name: workout.header().name.clone(),
            });
        }
        Ok(listings)
    }
    pub(super) fn validate_workout_revisions(&self) -> Result<(), StoreError> {
        check_table_bounds(
            &self.connection,
            "workout_revisions",
            "document",
            100_000,
            training_core::workout::MAX_DOCUMENT_BYTES,
        )?;
        validate_rows(
            &self.connection,
            "SELECT id,document FROM workout_revisions ORDER BY sequence",
            |row| decode(row.get(0)?, row.get(1)?).map(|_| ()),
        )
    }
}
#[cfg(test)]
mod tests;
