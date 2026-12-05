use super::{ActivityStore, Database, StoreError};
use serde::{Deserialize, Serialize, de::IntoDeserializer};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DashboardMetric {
    HeartRate,
    Cadence,
    Speed,
    Distance,
    RideTime,
    PercentFtp,
    AvgPower,
    AvgHeartRate,
    AvgCadence,
    WorkKj,
}

impl ActivityStore {
    pub async fn dashboard_tiles(&self) -> Result<Vec<DashboardMetric>, StoreError> {
        self.run(|db| db.dashboard_tiles()).await
    }

    pub async fn save_dashboard_tiles(
        &self,
        tiles: Vec<DashboardMetric>,
    ) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| {
            let tx = db.connection.transaction()?;
            tx.execute("DELETE FROM dashboard_tiles", [])?;
            {
                let mut insert = tx.prepare("INSERT INTO dashboard_tiles VALUES (?1, ?2)")?;
                for (position, metric) in tiles.into_iter().enumerate() {
                    let Ok(serde_json::Value::String(metric)) = serde_json::to_value(metric) else {
                        return Err(StoreError::InvalidData);
                    };
                    insert.execute((position as i64, metric))?;
                }
            }
            Ok(tx.commit()?)
        })
        .await
    }
}

impl Database {
    pub(super) fn dashboard_tiles(&self) -> Result<Vec<DashboardMetric>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT position, metric FROM dashboard_tiles ORDER BY position")?;
        let mut rows = statement.query([])?;
        let mut tiles = Vec::new();
        while let Some(row) = rows.next()? {
            if row.get::<_, i64>(0)? != tiles.len() as i64 {
                return Err(StoreError::InvalidData);
            }
            let metric = row
                .get_ref(1)?
                .as_str()
                .map_err(|_| StoreError::InvalidData)?;
            tiles.push(
                DashboardMetric::deserialize(metric.into_deserializer())
                    .map_err(|_: serde::de::value::Error| StoreError::InvalidData)?,
            );
        }
        Ok(tiles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ordered_tiles_survive_replacement_reopen_and_failed_writes() {
        use DashboardMetric::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.sqlite");
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert!(store.dashboard_tiles().await.unwrap().is_empty());
        store
            .save_dashboard_tiles(vec![Cadence, Speed])
            .await
            .unwrap();
        store
            .save_dashboard_tiles(vec![Speed, Distance, HeartRate])
            .await
            .unwrap();
        assert!(
            store
                .save_dashboard_tiles(vec![Cadence, Cadence])
                .await
                .is_err()
        );
        store.close().await.unwrap();

        let store = ActivityStore::open(path).await.unwrap();
        assert_eq!(
            store.dashboard_tiles().await.unwrap(),
            [Speed, Distance, HeartRate]
        );
        store.save_dashboard_tiles(vec![]).await.unwrap();
        assert!(store.dashboard_tiles().await.unwrap().is_empty());
        store.close().await.unwrap();
    }
}
