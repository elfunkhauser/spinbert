use crate::ble::{BleError, ConnectionInfo, DeviceSummary};
use serde::Serialize;
use training_core::session::{ConnectionState, Freshness, SessionSnapshot};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", content = "reason", rename_all = "snake_case")]
pub enum ErrorCode {
    Bluetooth(BleError),
    Protocol,
    TrainerControl,
    Storage,
    Integration,
    Internal,
    Cancelled,
}

impl From<crate::recording_service::RecordingErrorKind> for ErrorCode {
    fn from(kind: crate::recording_service::RecordingErrorKind) -> Self {
        use crate::recording_service::RecordingErrorKind;
        match kind {
            RecordingErrorKind::Storage => Self::Storage,
            RecordingErrorKind::TrainerControl => Self::TrainerControl,
            RecordingErrorKind::Internal => Self::Internal,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn internal() -> Self {
        Self::new(
            ErrorCode::Internal,
            "The native session failed. Restart the desktop app to recover.",
        )
    }
}
impl From<BleError> for AppError {
    fn from(error: BleError) -> Self {
        Self::new(ErrorCode::Bluetooth(error), error.to_string())
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionDto {
    Disconnected,
    Connecting,
    Connected,
}
#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FreshnessDto {
    Missing,
    Fresh,
    Stale,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInformation {
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub serial_number: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDto {
    pub generation: String,
    pub sequence: String,
    pub connection: ConnectionDto,
    pub freshness: FreshnessDto,
    pub device: Option<DeviceSummary>,
    pub device_information: Option<DeviceInformation>,
    pub power_watts: Option<i16>,
    pub sample_received_at_ms: Option<String>,
    pub received_packets: String,
    pub diagnostic_count: String,
    pub error: Option<AppError>,
    pub latency_probe: bool,
    pub foreground_recovery: Option<String>,
    pub recording: Option<crate::recording_service::RecordingStatus>,
    pub sensors: Vec<crate::sensors::SensorStatus>,
    pub workout: Option<training_desktop::workout_status::WorkoutStatus>,
    pub trainer_control: Option<crate::runtime::manual_control::TrainerControl>,
}

impl SnapshotDto {
    pub fn project(
        core: &SessionSnapshot,
        sequence: u64,
        info: Option<&ConnectionInfo>,
        error: Option<&AppError>,
    ) -> Self {
        Self {
            generation: core.generation.to_string(),
            sequence: sequence.to_string(),
            connection: match core.connection {
                ConnectionState::Disconnected => ConnectionDto::Disconnected,
                ConnectionState::Connecting => ConnectionDto::Connecting,
                ConnectionState::Connected => ConnectionDto::Connected,
            },
            freshness: match core.freshness {
                Freshness::Missing => FreshnessDto::Missing,
                Freshness::Fresh => FreshnessDto::Fresh,
                Freshness::Stale => FreshnessDto::Stale,
            },
            device: info.map(|info| info.device.clone()),
            device_information: info
                .filter(|_| core.connection == ConnectionState::Connected)
                .map(|info| DeviceInformation {
                    manufacturer: info.manufacturer.clone(),
                    model: info.model.clone(),
                    firmware: info.firmware.clone(),
                    serial_number: info.serial_number.as_ref().and_then(|ids| ids.serial.clone()),
                }),
            power_watts: core.power.map(|sample| sample.watts),
            sample_received_at_ms: core.power.map(|sample| sample.received_at_ms.to_string()),
            received_packets: core.received_packets.to_string(),
            diagnostic_count: core.diagnostic_count.to_string(),
            latency_probe: false,
            foreground_recovery: None,
            recording: None,
            sensors: Vec::new(),
            trainer_control: None,
            workout: None,
            error: error.cloned().or_else(|| {
                core.diagnostic.as_ref().map(|_| AppError::new(ErrorCode::Protocol, "Trainer measurements could not be read. Waiting for compatible power data."))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ble::CharacteristicSummary;
    use training_core::ftms::PowerSample;

    #[test]
    fn generate_bindings() {
        use training_desktop::storage::history::comparison::{
            ComparisonMetric, ComparisonValue, RideComparison, SavedComparison,
        };

        let config = ts_rs::Config::new();
        let types = [
            crate::phone_remote::SeenInterval::decl(&config),
            crate::phone_remote::PhoneCommand::decl(&config),
            crate::phone_remote::PhoneWorkout::decl(&config),
            crate::phone_remote::LaptopState::decl(&config),
            crate::phone_remote::LaptopMode::decl(&config),
            crate::phone_remote::PhoneStatus::decl(&config),
            crate::phone_remote::PhoneResult::decl(&config),
            crate::phone_remote::PhoneRequest::decl(&config),
            crate::phone_remote::PhoneSettings::decl(&config),
            crate::phone_remote::server::Change::decl(&config),
            crate::ble::input::Side::decl(&config),
            crate::ble::input::InputButton::decl(&config),
            crate::ble::input::InputEvent::decl(&config),
            training_desktop::storage::control_history_view::ControlHistoryOffsets::decl(&config),
            training_desktop::storage::control_history_view::HistoricalBaseline::decl(&config),
            training_desktop::storage::control_history_view::HistoricalEventDetail::decl(&config),
            training_desktop::storage::control_history_view::HistoricalEvent::decl(&config),
            training_desktop::storage::control_history_view::HistoricalReceipt::decl(&config),
            training_desktop::storage::control_history_view::HistoricalProcedure::decl(&config),
            training_desktop::storage::control_history_view::HistoricalWorkoutRef::decl(&config),
            training_desktop::storage::control_history_view::ControlHistoryPage::decl(&config),
            training_desktop::storage::control_history::ProcedureOrigin::decl(&config),
            crate::runtime::control_history::SavedWorkoutPlan::decl(&config),
            training_desktop::workout_conversion::ConversionNotice::decl(&config),
            crate::runtime::workout_files::WorkoutFileDirection::decl(&config),
            crate::runtime::workout_files::WorkoutFileFormat::decl(&config),
            crate::runtime::workout_files::WorkoutFileExport::decl(&config),
            crate::runtime::workout_files::WorkoutFilePreview::decl(&config),
            crate::runtime::workout_files::WorkoutFileResult::decl(&config),
            crate::runtime::workout_execution::WorkoutSelection::decl(&config),
            crate::runtime::workout_execution::PrepareWorkout::decl(&config),
            crate::runtime::workout_execution::WorkoutPreparation::decl(&config),
            crate::runtime::workout_execution::WorkoutCommand::decl(&config),
            training_desktop::workout_status::WorkoutRunState::decl(&config),
            training_desktop::workout_status::WorkoutMode::decl(&config),
            training_desktop::workout_status::WorkoutEnding::decl(&config),
            training_desktop::workout_status::WorkoutTargetStatus::decl(&config),
            training_desktop::workout_status::WorkoutIntervalStatus::decl(&config),
            training_desktop::workout_status::WorkoutStatus::decl(&config),
            crate::runtime::workouts::WorkoutIntervalPreview::decl(&config),
            crate::runtime::workouts::WorkoutPreview::decl(&config),
            crate::runtime::workouts::WorkoutType::decl(&config),
            crate::runtime::workouts::BuiltInWorkout::<()>::decl(&config),
            training_desktop::workout_preflight::ErgChoiceDocument::decl(&config),
            training_desktop::workout_preflight::CommandPowerPreview::decl(&config),
            training_desktop::workout_preflight::PointPowerPreview::decl(&config),
            training_desktop::workout_preflight::RampPowerPreview::decl(&config),
            training_desktop::workout_preflight::StepPowerPreview::decl(&config),
            training_desktop::workout_preflight::ErgPreview::decl(&config),
            training_desktop::storage::workouts::WorkoutListing::decl(&config),
            training_desktop::workout_document::WorkoutDocument::decl(&config),
            training_desktop::workout_document::HeaderDocument::decl(&config),
            training_desktop::workout_document::SportDocument::decl(&config),
            training_desktop::workout_document::NodeDocument::decl(&config),
            training_desktop::workout_document::RepeatDocument::decl(&config),
            training_desktop::workout_document::StepDocument::decl(&config),
            training_desktop::workout_document::PrescriptionDocument::decl(&config),
            training_desktop::workout_document::ConstantDocument::decl(&config),
            training_desktop::workout_document::RampDocument::decl(&config),
            training_desktop::workout_document::EndDocument::decl(&config),
            training_desktop::workout_document::TargetDocument::decl(&config),
            training_desktop::workout_document::PowerDocument::decl(&config),
            training_desktop::workout_document::HeartRateDocument::decl(&config),
            training_desktop::workout_document::EndpointsDocument::decl(&config),
            training_desktop::workout_document::RampEndpointsDocument::decl(&config),
            training_desktop::workout_document::CueDocument::decl(&config),
            training_desktop::workout_document::CueTimingDocument::decl(&config),
            training_desktop::storage::athlete::BandDocument::decl(&config),
            training_desktop::storage::athlete::ZoneBandDocument::decl(&config),
            training_desktop::storage::athlete::ZoneDocument::decl(&config),
            training_desktop::storage::athlete::SettingsDocument::decl(&config),
            training_desktop::storage::dashboard_sections::DashboardSection::decl(&config),
            training_desktop::storage::dashboard_sections::WorkoutPlacement::decl(&config),
            training_desktop::storage::dashboard_tiles::DashboardMetric::decl(&config),
            crate::activity_export::ActivityExportFormat::decl(&config),
            crate::runtime::history::ActivityExportResult::decl(&config),
            crate::runtime::strava::StravaStatus::decl(&config),
            crate::runtime::storage_transfer::StorageTransferResult::decl(&config),
            training_desktop::storage::history::SavedRide::decl(&config),
            training_desktop::storage::history::SavedMetric::decl(&config),
            training_desktop::storage::history::DistanceMethod::decl(&config),
            training_desktop::storage::history::RampFtpEstimate::decl(&config),
            training_desktop::storage::history::FtpTestResult::decl(&config),
            training_desktop::storage::history::SavedActivity::decl(&config),
            training_desktop::storage::history::SeriesBucket::decl(&config),
            training_desktop::storage::history::RideSeries::decl(&config),
            ComparisonMetric::decl(&config),
            ComparisonValue::<(), ()>::decl(&config),
            RideComparison::decl(&config),
            SavedComparison::decl(&config),
            training_desktop::storage::history::WeekTotal::decl(&config),
            crate::recording_service::MetricSource::decl(&config),
            crate::recording_service::LiveMetric::decl(&config),
            crate::recording_service::WheelSetting::decl(&config),
            crate::recording_service::PauseReason::decl(&config),
            crate::recording_service::RideTotals::decl(&config),
            crate::recording_service::RecordingStatus::decl(&config),
            crate::sensors::MeasurementProtocol::decl(&config),
            crate::sensors::SensorRole::decl(&config),
            crate::sensors::SensorStatus::decl(&config),
            BleError::decl(&config),
            DeviceSummary::decl(&config),
            CharacteristicSummary::decl(&config),
            ConnectionInfo::decl(&config),
            ErrorCode::decl(&config),
            AppError::decl(&config),
            ConnectionDto::decl(&config),
            FreshnessDto::decl(&config),
            crate::runtime::manual_control::TrainerIntent::decl(&config),
            crate::runtime::manual_control::TrainerCommand::decl(&config),
            crate::runtime::manual_control::TargetPowerRange::decl(&config),
            crate::runtime::manual_control::SlopeRange::decl(&config),
            crate::runtime::manual_control::SlopeControl::decl(&config),
            crate::runtime::manual_control::ResistanceControl::decl(&config),
            crate::runtime::manual_control::TrainerControl::decl(&config),
            DeviceInformation::decl(&config),
            SnapshotDto::decl(&config),
        ];
        use training_core::workout::MAX_WORKOUT_NAME_CHARS;
        use training_desktop::storage::{
            control_history::CONTROL_PROCEDURE_PAGE_SIZE,
            control_history_view::CONTROL_EVENT_PAGE_SIZE, history::SAVED_RIDE_PAGE_SIZE,
            workout_contexts::WORKOUT_CONTEXT_PAGE_SIZE, workouts::WORKOUT_LIBRARY_PAGE_SIZE,
        };
        let output = format!(
            "// Generated from Rust DTOs. Run cargo test -p training-desktop generate_bindings.\n\
             export const savedRidePageSize = {SAVED_RIDE_PAGE_SIZE};\n\
             export const workoutLibraryPageSize = {WORKOUT_LIBRARY_PAGE_SIZE};\n\
             export const maxWorkoutNameChars = {MAX_WORKOUT_NAME_CHARS};\n\
             export const controlEventPageSize = {CONTROL_EVENT_PAGE_SIZE};\n\
             export const controlProcedurePageSize = {CONTROL_PROCEDURE_PAGE_SIZE};\n\
             export const workoutContextPageSize = {WORKOUT_CONTEXT_PAGE_SIZE};\n{}\n",
            types
                .into_iter()
                .map(|decl| format!("export {decl}"))
                .map(|decl| decl
                    .lines()
                    .map(str::trim_end)
                    .collect::<Vec<_>>()
                    .join("\n"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/generated/bindings.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, output).unwrap();
    }

    #[test]
    fn local_device_information_is_connection_bound_and_serial_is_excluded_from_inspection() {
        let mut core = training_core::session::Session::default().snapshot();
        core.connection = ConnectionState::Connected;
        let mut info = crate::simulator::info();
        info.manufacturer = Some("Synthetic manufacturer".into());
        info.model = Some("Synthetic model".into());
        info.firmware = Some("test-1".into());
        info.serial_number = Some(crate::ble::DeviceIdentifiers {
            serial: Some("private-synthetic-serial".into()),
            ..Default::default()
        });
        let local =
            serde_json::to_value(SnapshotDto::project(&core, 1, Some(&info), None)).unwrap();
        assert_eq!(
            local["deviceInformation"],
            serde_json::json!({
                "manufacturer": "Synthetic manufacturer", "model": "Synthetic model",
                "firmware": "test-1", "serialNumber": "private-synthetic-serial"
            })
        );
        let inspection = serde_json::to_value(&info).unwrap();
        assert!(inspection.get("serialNumber").is_none());
        assert!(!inspection.to_string().contains("private-synthetic-serial"));
        core.connection = ConnectionState::Disconnected;
        let disconnected =
            serde_json::to_value(SnapshotDto::project(&core, 2, Some(&info), None)).unwrap();
        assert!(disconnected["deviceInformation"].is_null());
        core.connection = ConnectionState::Connected;
        let missing = serde_json::to_value(SnapshotDto::project(
            &core,
            3,
            Some(&crate::simulator::info()),
            None,
        ))
        .unwrap();
        assert_eq!(
            missing["deviceInformation"],
            serde_json::json!({
                "manufacturer": null, "model": null, "firmware": null, "serialNumber": null
            })
        );
    }

    #[test]
    fn json_preserves_null_signed_units_and_large_integer_strings() {
        let core = SessionSnapshot {
            generation: u64::MAX,
            connection: ConnectionState::Connected,
            freshness: Freshness::Fresh,
            power: Some(PowerSample {
                watts: -20,
                received_at_ms: u64::MAX,
            }),
            received_packets: u64::MAX,
            diagnostic_count: 0,
            diagnostic: None,
        };
        let value =
            serde_json::to_value(SnapshotDto::project(&core, u64::MAX, None, None)).unwrap();
        assert_eq!(value["generation"], u64::MAX.to_string());
        assert_eq!(value["sampleReceivedAtMs"], u64::MAX.to_string());
        assert_eq!(value["powerWatts"], -20);
        assert_eq!(value["connection"], "connected");
        assert_eq!(value["freshness"], "fresh");
        assert_eq!(value["device"], serde_json::Value::Null);
        let empty = serde_json::to_value(SnapshotDto::project(
            &training_core::session::Session::default().snapshot(),
            0,
            None,
            None,
        ))
        .unwrap();
        assert_eq!(empty["powerWatts"], serde_json::Value::Null);
    }

    #[test]
    fn bluetooth_permission_errors_explain_which_permission_to_allow() {
        let error = serde_json::to_value(AppError::from(BleError::PermissionDenied)).unwrap();
        assert_eq!(
            error["code"],
            serde_json::json!({"type":"bluetooth", "reason":"permission_denied"})
        );
        assert_eq!(
            error["message"],
            "Allow Bluetooth access in system settings, then retry."
        );

        let error =
            serde_json::to_value(AppError::from(BleError::LocationPermissionDenied)).unwrap();
        assert_eq!(
            error,
            serde_json::json!({
                "code": {"type":"bluetooth", "reason":"location_permission_denied"},
                "message": "Allow Location for Spinbert in system settings and turn on Location, then retry."
            })
        );
    }
}
