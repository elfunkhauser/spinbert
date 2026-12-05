use crate::recording_service::{Action, RecordingService, RecordingStatus, SourceInput};
use std::sync::Arc;
use training_core::heart_rate::{HeartRateMeasurement, SensorContact};
use training_core::sources::{Channel, Measurement, SourceId};
use training_core::{
    ftms::{
        control::{Features, PowerRange},
        procedure::Capabilities,
    },
    workout::{AthleteSettingsDraft, Band, EndCondition, PowerTarget, Prescription, Step, Target},
};

pub(crate) fn athlete(ftp: Option<u32>) -> AthleteSettingsDraft {
    AthleteSettingsDraft {
        revision: "athlete".into(),
        effective_utc_ms: 0,
        ftp_watts: ftp,
        body_weight_kg: None,
        maximum_heart_rate_bpm: None,
        power_zones: vec![],
        heart_rate_zones: vec![],
    }
}

pub(crate) fn watts_step(id: &str, watts: u32) -> Step {
    Step {
        id: id.into(),
        prescription: Prescription::Constant {
            end: EndCondition::TimeMs(60000),
            target: Target::Power(PowerTarget::Watts(Band {
                lower: watts,
                upper: watts,
            })),
        },
        label: String::new(),
        notes: String::new(),
        cadence_rpm: None,
        cues: vec![],
    }
}

pub(crate) fn erg_capabilities() -> Capabilities {
    Capabilities {
        resistance_limits: None,
        inclination_range: None,
        simulation_limits: None,
        features: Features {
            measurement_bits: 1 << 14,
            target_bits: 1 << 3,
        },
        power_range: Some(PowerRange {
            minimum_watts: 50,
            maximum_watts: 600,
            increment_watts: 1,
        }),
    }
}

pub(crate) async fn service() -> (tempfile::TempDir, Arc<RecordingService>) {
    let directory = tempfile::tempdir().unwrap();
    let service = RecordingService::open(
        directory.path().join("owner.sqlite"),
        crate::ElapsedClock::now(),
    )
    .await
    .unwrap();
    (directory, service)
}

pub(crate) async fn start(service: &RecordingService, id: &str) -> Result<RecordingStatus, String> {
    service
        .action(Action::Start {
            activity_id: id.into(),
            start_utc_ms: 1_000,
        })
        .await
}

pub(crate) fn connect(service: &RecordingService, source: SourceId, generation: u64, at_ms: u64) {
    service.note(SourceInput::Connected {
        source,
        generation,
        at_ms,
    });
}

pub(crate) async fn eventually<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(value) = poll() {
                return value;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("test state did not converge")
}

pub(crate) fn field<'a>(
    message: &'a fitparser::FitDataRecord,
    name: &str,
) -> Option<&'a fitparser::Value> {
    message
        .fields()
        .iter()
        .find(|f| f.name() == name)
        .map(|f| f.value())
}

pub(crate) fn send_heart_rate(
    service: &RecordingService,
    device_id: &str,
    at_ms: u64,
    beats_per_minute: u16,
) {
    let source = SourceId {
        device_id: device_id.into(),
        channel: Channel::HeartRate,
    };
    connect(service, source.clone(), 1, at_ms);
    service.note(SourceInput::Data {
        source,
        generation: 1,
        at_ms,
        measurement: Measurement::HeartRate(HeartRateMeasurement {
            beats_per_minute,
            sensor_contact: SensorContact::Detected,
            energy_expended_kj: None,
            rr_intervals_1024ths: vec![],
        }),
    });
}
