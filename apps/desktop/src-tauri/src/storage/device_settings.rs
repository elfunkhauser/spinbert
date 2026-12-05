use super::{ActivityStore, Database, StoreError};
use rusqlite::{OptionalExtension, params};
use training_core::{
    revolutions::WheelCircumference,
    sources::{Channel, METRICS, SourceId},
    workout::check_id,
};

pub type MetricSources = [Option<SourceId>; METRICS.len()];
const CHANNELS: [Channel; 4] = [
    Channel::Ftms,
    Channel::HeartRate,
    Channel::CyclingPower,
    Channel::Csc,
];

impl ActivityStore {
    pub async fn metric_sources(&self) -> Result<MetricSources, StoreError> {
        self.run(|db| db.metric_sources()).await
    }

    pub async fn save_metric_sources(&self, sources: MetricSources) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| {
            let tx = db.connection.transaction()?;
            tx.execute("DELETE FROM metric_sources", [])?;
            for (slot, source) in sources.into_iter().enumerate() {
                if let Some(source) = source {
                    check_id(&source.device_id).map_err(|_| StoreError::InvalidData)?;
                    let channel = CHANNELS
                        .iter()
                        .position(|c| *c == source.channel)
                        .ok_or(StoreError::InvalidData)?;
                    tx.execute(
                        "INSERT INTO metric_sources(metric,device_id,channel) VALUES(?1,?2,?3)",
                        params![slot as i64, source.device_id, channel as i64],
                    )?;
                }
            }
            Ok(tx.commit()?)
        })
        .await
    }

    pub async fn set_circumference(
        &self,
        device_id: String,
        value: Option<WheelCircumference>,
    ) -> Result<(), StoreError> {
        self.run(move |db| db.set_circumference(&device_id, value))
            .await
    }
    pub async fn circumference(
        &self,
        device_id: String,
    ) -> Result<Option<WheelCircumference>, StoreError> {
        self.run(move |db| db.circumference(&device_id)).await
    }
}

impl Database {
    pub(super) fn metric_sources(&self) -> Result<MetricSources, StoreError> {
        let mut sources = MetricSources::default();
        let mut query = self
            .connection
            .prepare("SELECT metric,device_id,channel FROM metric_sources")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let slot = sources
                .get_mut(usize::from(row.get::<_, u8>(0)?))
                .ok_or(StoreError::Corrupt)?;
            let device_id: String = row.get(1)?;
            check_id(&device_id).map_err(|_| StoreError::Corrupt)?;
            let channel = *CHANNELS
                .get(usize::from(row.get::<_, u8>(2)?))
                .ok_or(StoreError::Corrupt)?;
            *slot = Some(SourceId { device_id, channel });
        }
        Ok(sources)
    }

    pub(super) fn set_circumference(
        &mut self,
        device_id: &str,
        value: Option<WheelCircumference>,
    ) -> Result<(), StoreError> {
        check_id(device_id).map_err(|_| StoreError::InvalidData)?;
        match value {
            Some(value) => {
                self.connection.execute("INSERT INTO device_settings(device_id,wheel_circumference_mm) VALUES(?1,?2) ON CONFLICT(device_id) DO UPDATE SET wheel_circumference_mm=excluded.wheel_circumference_mm", params![device_id,value.mm()])?;
            }
            None => {
                self.connection.execute(
                    "DELETE FROM device_settings WHERE device_id=?1",
                    [device_id],
                )?;
            }
        }
        Ok(())
    }
    pub(super) fn circumference(
        &self,
        device_id: &str,
    ) -> Result<Option<WheelCircumference>, StoreError> {
        let mm: Option<u16> = self
            .connection
            .query_row(
                "SELECT wheel_circumference_mm FROM device_settings WHERE device_id=?1",
                [device_id],
                |r| r.get(0),
            )
            .optional()?;
        mm.map(|mm| WheelCircumference::from_mm(mm).map_err(|_| StoreError::Corrupt))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::{ActivityStore, Database, StoreError, WheelCircumference};
    use rusqlite::Connection;
    #[tokio::test]
    async fn upgrades_v1_and_preserves_explicit_device_settings_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("broken-v1.sqlite");
        let conn = Connection::open(&broken).unwrap();
        conn.execute_batch("PRAGMA user_version=1; CREATE TABLE activities(id TEXT);")
            .unwrap();
        drop(conn);
        assert!(Database::open(broken.clone()).is_err());
        let conn = Connection::open(broken).unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='device_settings'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        drop(conn);
        let path = dir.path().join("settings.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("migrations/001_activity-schema.sql"))
            .unwrap();
        conn.execute("INSERT INTO activities(id,sport,environment,start_utc_ms,state) VALUES('ride','cycling','indoor',0,'recording')", []).unwrap();
        drop(conn);
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert_eq!(store.circumference("sensor".into()).await.unwrap(), None);
        assert_eq!(
            store.set_circumference(" ".into(), None).await,
            Err(StoreError::InvalidData)
        );
        store
            .set_circumference(
                "sensor".into(),
                Some(WheelCircumference::from_mm(2100).unwrap()),
            )
            .await
            .unwrap();
        store.close().await.unwrap();
        let store = ActivityStore::open(path.clone()).await.unwrap();
        assert_eq!(
            store
                .circumference("sensor".into())
                .await
                .unwrap()
                .unwrap()
                .mm(),
            2100
        );
        assert!(
            store
                .with_database(|db| db.samples("ride"))
                .await
                .unwrap()
                .is_empty()
        );
        store
            .set_circumference("sensor".into(), None)
            .await
            .unwrap();
        store.close().await.unwrap();
        let store = ActivityStore::open(path).await.unwrap();
        assert_eq!(store.circumference("sensor".into()).await.unwrap(), None);
        store.close().await.unwrap();
    }
}
