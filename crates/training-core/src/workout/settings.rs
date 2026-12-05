use super::{Band, ValidationError, ValidationErrorKind};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneBand {
    /// Watts in power_zones, bpm in heart_rate_zones.
    Absolute(Band),
    /// Percentage of FTP or maximum HR, with 10,000 representing 100%.
    RelativeBasisPoints(Band),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub id: String,
    pub band: ZoneBand,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AthleteSettingsDraft {
    pub revision: String,
    pub effective_utc_ms: i64,
    pub ftp_watts: Option<u32>,
    /// Optional body weight in whole kilograms.
    pub body_weight_kg: Option<u32>,
    pub maximum_heart_rate_bpm: Option<u32>,
    pub power_zones: Vec<Zone>,
    pub heart_rate_zones: Vec<Zone>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AthleteSettings(AthleteSettingsDraft);
impl AthleteSettings {
    pub fn validate(draft: AthleteSettingsDraft) -> Result<Self, ValidationError> {
        id(&draft.revision, "settings_revision", None)?;
        if let Some(weight) = draft.body_weight_kg
            && !(30..=250).contains(&weight)
        {
            return Err(error(
                "body_weight_kg",
                None,
                ValidationErrorKind::Range {
                    minimum: 30,
                    maximum: 250,
                },
            ));
        }
        for (field, value, maximum) in [
            ("ftp_watts", draft.ftp_watts, super::MAX_FTP_WATTS),
            (
                "maximum_heart_rate_bpm",
                draft.maximum_heart_rate_bpm,
                super::MAX_HR_BPM,
            ),
        ] {
            if let Some(value) = value
                && !(1..=maximum).contains(&value)
            {
                return Err(error(
                    field,
                    None,
                    ValidationErrorKind::Range {
                        minimum: 1,
                        maximum: u64::from(maximum),
                    },
                ));
            }
        }
        zones(&draft.power_zones, Family::Power)?;
        zones(&draft.heart_rate_zones, Family::HeartRate)?;
        Ok(Self(draft))
    }
    pub fn snapshot(&self) -> &AthleteSettingsDraft {
        &self.0
    }
}
#[derive(Clone, Copy)]
enum Family {
    Power,
    HeartRate,
}
fn error(field: &'static str, index: Option<usize>, kind: ValidationErrorKind) -> ValidationError {
    ValidationError {
        field,
        path: index.into_iter().collect(),
        kind,
    }
}
fn id(value: &str, field: &'static str, index: Option<usize>) -> Result<(), ValidationError> {
    super::check_id(value).map_err(|kind| error(field, index, kind))
}
fn zones(zones: &[Zone], family: Family) -> Result<(), ValidationError> {
    let (field, abs_min, abs_max, rel_min, rel_max) = match family {
        Family::Power => (
            "power_zones",
            0,
            super::MAX_POWER_WATTS,
            0,
            super::MAX_POWER_BASIS_POINTS,
        ),
        Family::HeartRate => (
            "heart_rate_zones",
            1,
            super::MAX_HR_BPM,
            super::MIN_HR_BASIS_POINTS,
            super::MAX_HR_BASIS_POINTS,
        ),
    };
    if zones.len() > 32 {
        return Err(error(
            field,
            None,
            ValidationErrorKind::Limit { maximum: 32 },
        ));
    }
    let mut ids = BTreeSet::new();
    let mut previous = None;
    for (index, zone) in zones.iter().enumerate() {
        id(&zone.id, field, Some(index))?;
        if !ids.insert(&zone.id) {
            return Err(error(field, Some(index), ValidationErrorKind::DuplicateId));
        }
        let (band, relative, minimum, maximum) = match zone.band {
            ZoneBand::Absolute(band) => (band, false, abs_min, abs_max),
            ZoneBand::RelativeBasisPoints(band) => (band, true, rel_min, rel_max),
        };
        band.check(minimum, maximum)
            .map_err(|kind| error(field, Some(index), kind))?;
        if let Some((upper, previous_relative)) = previous {
            if relative != previous_relative {
                return Err(error(
                    field,
                    Some(index),
                    ValidationErrorKind::MixedZoneBasis,
                ));
            }
            if band.lower < upper {
                return Err(error(
                    field,
                    Some(index),
                    ValidationErrorKind::OverlappingZones,
                ));
            }
        }
        previous = Some((band.upper, relative));
    }
    Ok(())
}
