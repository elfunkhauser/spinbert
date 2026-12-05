//! Settings commands use the existing writer without retaining the runtime lock.
use super::{
    history::{StorageContext, storage_error, store},
    *,
};
use training_core::workout::ValidationErrorKind;
use training_desktop::storage::athlete::{SettingsDocument, SettingsError};

fn settings_error(error: SettingsError) -> AppError {
    let message = match error {
        SettingsError::TooLarge => "These athlete settings exceed the supported size.".into(),
        SettingsError::UnsupportedVersion => {
            "Reload athlete settings before saving this unsupported document version.".into()
        }
        SettingsError::InvalidTimestamp => {
            "The effective date is invalid. Reload settings and retry.".into()
        }
        SettingsError::MalformedDocument => {
            "Settings format is invalid. Use whole-number FTP/bpm and complete every zone range."
                .into()
        }
        SettingsError::Validation(error) => {
            let field = match error.field {
                "ftp_watts" => "FTP",
                "maximum_heart_rate_bpm" => "Maximum heart rate",
                "power_zones" => "Power zones",
                "heart_rate_zones" => "Heart-rate zones",
                _ => "Athlete settings",
            };
            let reason = match error.kind {
                ValidationErrorKind::Range { minimum, maximum } if error.path.is_empty() => {
                    format!("must be between {minimum} and {maximum}")
                }
                ValidationErrorKind::Range { .. } => {
                    "have bounds outside the supported range; check the selected units".into()
                }
                ValidationErrorKind::InvertedBand => {
                    "must have lower bounds no greater than upper bounds".into()
                }
                ValidationErrorKind::OverlappingZones => {
                    "must be ordered and must not overlap".into()
                }
                ValidationErrorKind::MixedZoneBasis => {
                    "must use the same units within each zone set".into()
                }
                ValidationErrorKind::Limit { maximum } => {
                    format!("exceed the supported limit of {maximum}")
                }
                ValidationErrorKind::DuplicateId => {
                    "contain a duplicate zone; remove and re-add that zone".into()
                }
                _ => "are incomplete or invalid".into(),
            };
            format!("{field} {reason}.")
        }
    };
    AppError::new(ErrorCode::Protocol, message)
}
#[tauri::command]
pub async fn athlete_settings(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<Option<SettingsDocument>, AppError> {
    let settings = store(&runtime)?
        .athlete_settings_at(utc_ms()?)
        .await
        .map_err(|error| storage_error(error, StorageContext::Athlete))?;
    Ok(settings.as_ref().map(SettingsDocument::from))
}
#[tauri::command]
pub async fn save_athlete_settings(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    document: String,
) -> Result<SettingsDocument, AppError> {
    let settings = SettingsDocument::decode_json(&document).map_err(settings_error)?;
    let result = SettingsDocument::from(&settings);
    store(&runtime)?
        .save_athlete_settings(settings)
        .await
        .map_err(|error| storage_error(error, StorageContext::Athlete))?;
    let weight = store(&runtime)?
        .athlete_settings_at(utc_ms()?)
        .await
        .map_err(|error| storage_error(error, StorageContext::Athlete))?
        .and_then(|settings| settings.snapshot().body_weight_kg);
    runtime.recording_action(Action::BodyWeight(weight)).await?;
    Ok(result)
}

#[tauri::command]
pub async fn set_virtual_speed(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
    enabled: bool,
) -> Result<RecordingStatus, AppError> {
    runtime
        .recording_action(Action::SpeedPreference(enabled))
        .await
}

#[cfg(test)]
mod tests;
