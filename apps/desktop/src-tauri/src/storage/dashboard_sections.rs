use super::{ActivityStore, Database, StoreError};
use serde::{Deserialize, Serialize, de::IntoDeserializer};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DashboardSection {
    LiveMetrics,
    WorkoutProgress,
    ActivityRecording,
    Trainer,
    Equipment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum WorkoutPlacement {
    Main,
    RightColumn,
}

impl ActivityStore {
    pub async fn workout_placement(&self) -> Result<WorkoutPlacement, StoreError> {
        self.run(|db| db.workout_placement()).await
    }

    pub async fn save_workout_placement(
        &self,
        placement: WorkoutPlacement,
    ) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| {
            db.connection.execute(
                "UPDATE workout_placement SET right_column=?1 WHERE id=1",
                [placement == WorkoutPlacement::RightColumn],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn hidden_dashboard_sections(&self) -> Result<Vec<DashboardSection>, StoreError> {
        self.run(|db| db.hidden_dashboard_sections()).await
    }

    pub async fn save_hidden_dashboard_sections(
        &self,
        sections: &[DashboardSection],
    ) -> Result<(), StoreError> {
        let sections = sections.to_vec();
        self.run_with_maintenance_permit(move |db| {
            let tx = db.connection.transaction()?;
            tx.execute("DELETE FROM hidden_dashboard_sections", [])?;
            {
                let mut insert =
                    tx.prepare("INSERT OR IGNORE INTO hidden_dashboard_sections VALUES (?1)")?;
                for section in sections {
                    let Ok(serde_json::Value::String(section)) = serde_json::to_value(section)
                    else {
                        return Err(StoreError::InvalidData);
                    };
                    insert.execute([section])?;
                }
            }
            Ok(tx.commit()?)
        })
        .await
    }
}

impl Database {
    pub(super) fn workout_placement(&self) -> Result<WorkoutPlacement, StoreError> {
        match self.connection.query_row(
            "SELECT right_column FROM workout_placement WHERE id=1",
            [],
            |row| row.get::<_, i64>(0),
        )? {
            0 => Ok(WorkoutPlacement::Main),
            1 => Ok(WorkoutPlacement::RightColumn),
            _ => Err(StoreError::InvalidData),
        }
    }

    pub(super) fn hidden_dashboard_sections(&self) -> Result<Vec<DashboardSection>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT section FROM hidden_dashboard_sections ORDER BY section")?;
        statement
            .query_and_then([], |row| {
                let section = row
                    .get_ref(0)?
                    .as_str()
                    .map_err(|_| StoreError::InvalidData)?;
                DashboardSection::deserialize(section.into_deserializer())
                    .map_err(|_: serde::de::value::Error| StoreError::InvalidData)
            })?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workout_placement_defaults_to_main_and_survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert_eq!(
            store.workout_placement().await.unwrap(),
            WorkoutPlacement::Main
        );
        store
            .save_workout_placement(WorkoutPlacement::RightColumn)
            .await
            .unwrap();
        store.close().await.unwrap();
        let store = ActivityStore::open(path).await.unwrap();
        assert_eq!(
            store.workout_placement().await.unwrap(),
            WorkoutPlacement::RightColumn
        );
        store
            .save_workout_placement(WorkoutPlacement::Main)
            .await
            .unwrap();
        assert_eq!(
            store.workout_placement().await.unwrap(),
            WorkoutPlacement::Main
        );
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn hidden_sections_replace_previous_selection_and_survive_reopen() {
        use DashboardSection::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert!(store.hidden_dashboard_sections().await.unwrap().is_empty());
        store
            .save_hidden_dashboard_sections(&[LiveMetrics, WorkoutProgress])
            .await
            .unwrap();
        assert_eq!(
            store.hidden_dashboard_sections().await.unwrap(),
            [LiveMetrics, WorkoutProgress]
        );
        store
            .save_hidden_dashboard_sections(&[Trainer, Equipment, Trainer, ActivityRecording])
            .await
            .unwrap();
        store.close().await.unwrap();

        let store = ActivityStore::open(path).await.unwrap();
        assert_eq!(
            store.hidden_dashboard_sections().await.unwrap(),
            [ActivityRecording, Equipment, Trainer]
        );
        store.save_hidden_dashboard_sections(&[]).await.unwrap();
        assert!(store.hidden_dashboard_sections().await.unwrap().is_empty());
        store.close().await.unwrap();
    }
}
