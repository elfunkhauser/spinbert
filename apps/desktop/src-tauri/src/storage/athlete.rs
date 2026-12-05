use super::{
    ActivityStore, Database, StoreError, check_table_bounds, insert_immutable, validate_rows,
};
pub use crate::workout_document::BandDocument;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use training_core::workout::{
    AthleteSettings, AthleteSettingsDraft, ValidationError, Zone, ZoneBand,
};
use ts_rs::TS;

pub const MAX_SETTINGS_BYTES: usize = 65536;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsDocument {
    pub version: u16,
    pub revision: String,
    /// Decimal string: preserve full SQLite i64 precision through JavaScript.
    pub effective_utc_ms: String,
    pub ftp_watts: Option<u32>,
    pub body_weight_kg: Option<u32>,
    pub maximum_heart_rate_bpm: Option<u32>,
    pub power_zones: Vec<ZoneDocument>,
    pub heart_rate_zones: Vec<ZoneDocument>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ZoneDocument {
    pub id: String,
    pub band: ZoneBandDocument,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ZoneBandDocument {
    Absolute(BandDocument),
    RelativeBasisPoints(BandDocument),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    UnsupportedVersion,
    TooLarge,
    MalformedDocument,
    InvalidTimestamp,
    Validation(ValidationError),
}
impl SettingsDocument {
    pub fn decode_json(document: &str) -> Result<AthleteSettings, SettingsError> {
        if document.len() > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge);
        }
        serde_json::from_str::<Self>(document)
            .map_err(|_| SettingsError::MalformedDocument)?
            .into_core()
    }
    fn into_core(self) -> Result<AthleteSettings, SettingsError> {
        if self.version != 1 {
            return Err(SettingsError::UnsupportedVersion);
        }
        let time = self
            .effective_utc_ms
            .parse::<i64>()
            .map_err(|_| SettingsError::InvalidTimestamp)?;
        if time.to_string() != self.effective_utc_ms {
            return Err(SettingsError::InvalidTimestamp);
        }
        let zones = |values: Vec<ZoneDocument>| {
            values
                .into_iter()
                .map(|z| Zone {
                    id: z.id,
                    band: match z.band {
                        ZoneBandDocument::Absolute(band) => ZoneBand::Absolute(band.into()),
                        ZoneBandDocument::RelativeBasisPoints(band) => {
                            ZoneBand::RelativeBasisPoints(band.into())
                        }
                    },
                })
                .collect()
        };
        AthleteSettings::validate(AthleteSettingsDraft {
            revision: self.revision,
            effective_utc_ms: time,
            ftp_watts: self.ftp_watts,
            body_weight_kg: self.body_weight_kg,
            maximum_heart_rate_bpm: self.maximum_heart_rate_bpm,
            power_zones: zones(self.power_zones),
            heart_rate_zones: zones(self.heart_rate_zones),
        })
        .map_err(SettingsError::Validation)
    }
}
impl From<&AthleteSettings> for SettingsDocument {
    fn from(settings: &AthleteSettings) -> Self {
        let value = settings.snapshot();
        let zones = |values: &[Zone]| {
            values
                .iter()
                .map(|z| ZoneDocument {
                    id: z.id.clone(),
                    band: match z.band {
                        ZoneBand::Absolute(band) => ZoneBandDocument::Absolute(band.into()),
                        ZoneBand::RelativeBasisPoints(band) => {
                            ZoneBandDocument::RelativeBasisPoints(band.into())
                        }
                    },
                })
                .collect()
        };
        Self {
            version: 1,
            revision: value.revision.clone(),
            effective_utc_ms: value.effective_utc_ms.to_string(),
            ftp_watts: value.ftp_watts,
            body_weight_kg: value.body_weight_kg,
            maximum_heart_rate_bpm: value.maximum_heart_rate_bpm,
            power_zones: zones(&value.power_zones),
            heart_rate_zones: zones(&value.heart_rate_zones),
        }
    }
}
fn decode(
    revision: String,
    effective: i64,
    document: String,
) -> Result<AthleteSettings, StoreError> {
    let settings = SettingsDocument::decode_json(&document).map_err(|_| StoreError::InvalidData)?;
    if settings.snapshot().revision != revision || settings.snapshot().effective_utc_ms != effective
    {
        return Err(StoreError::InvalidData);
    }
    Ok(settings)
}
impl ActivityStore {
    pub async fn save_athlete_settings(&self, settings: AthleteSettings) -> Result<(), StoreError> {
        self.run_with_maintenance_permit(move |db| db.save_athlete_settings(settings))
            .await
    }
    pub async fn athlete_settings_at(
        &self,
        utc_ms: i64,
    ) -> Result<Option<AthleteSettings>, StoreError> {
        self.run(move |db| db.athlete_settings_at(utc_ms)).await
    }
}
pub(super) fn read_revision(
    connection: &Connection,
    revision: &str,
) -> Result<Option<AthleteSettings>, StoreError> {
    let row = connection
        .query_row(
            "SELECT effective_utc_ms,document FROM athlete_settings WHERE revision=?1",
            [revision],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    row.map(|(time, doc)| decode(revision.to_owned(), time, doc))
        .transpose()
}
impl Database {
    pub(super) fn save_athlete_settings(
        &mut self,
        settings: AthleteSettings,
    ) -> Result<(), StoreError> {
        let document = serde_json::to_string(&SettingsDocument::from(&settings))
            .map_err(|_| StoreError::InvalidData)?;
        if document.len() > MAX_SETTINGS_BYTES {
            return Err(StoreError::InvalidData);
        }
        let value = settings.snapshot();
        insert_immutable(
            read_revision(&self.connection, &value.revision)?,
            &settings,
            || {
                self.connection.execute(
                "INSERT INTO athlete_settings(revision,effective_utc_ms,document) VALUES(?1,?2,?3)",
                params![value.revision, value.effective_utc_ms, document],
            )
            },
        )
    }
    pub(super) fn athlete_settings_at(
        &self,
        utc_ms: i64,
    ) -> Result<Option<AthleteSettings>, StoreError> {
        let row = self.connection.query_row(
            "SELECT revision,effective_utc_ms,document FROM athlete_settings WHERE effective_utc_ms<=?1 ORDER BY effective_utc_ms DESC,sequence DESC LIMIT 1",
            [utc_ms], |r| Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?))).optional()?;
        row.map(|(revision, time, doc)| decode(revision, time, doc))
            .transpose()
    }
    pub(super) fn validate_athlete_settings(&self) -> Result<(), StoreError> {
        check_table_bounds(
            &self.connection,
            "athlete_settings",
            "document",
            100_000,
            MAX_SETTINGS_BYTES,
        )?;
        validate_rows(
            &self.connection,
            "SELECT revision,effective_utc_ms,document FROM athlete_settings ORDER BY sequence",
            |row| decode(row.get(0)?, row.get(1)?, row.get(2)?).map(|_| ()),
        )
    }
}
#[cfg(test)]
mod tests;
