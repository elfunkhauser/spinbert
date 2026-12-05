use super::*;

const SHORT_RIDE_ACTIVE_MS: u64 = 5 * 60 * 1000;

fn source_dto(id: &SourceId, available: bool) -> MetricSource {
    MetricSource {
        device_id: id.device_id.clone(),
        protocol: match id.channel {
            Channel::Ftms => MeasurementProtocol::Ftms,
            Channel::HeartRate => MeasurementProtocol::HeartRate,
            Channel::CyclingPower => MeasurementProtocol::CyclingPower,
            Channel::Csc => MeasurementProtocol::Csc,
        },
        available,
    }
}
pub(super) fn publish_status(status: &Mutex<RecordingStatus>, value: RecordingStatus) {
    if let Ok(mut visible) = status.lock() {
        *visible = value;
    }
}
pub(super) fn project(
    c: &Capture,
    error: &Option<WorkerError>,
    recovered: usize,
    storage: &str,
    sleep_prevention: &str,
    pause_reason: Option<PauseReason>,
    suspend_observation_available: bool,
) -> RecordingStatus {
    let s = c.recording().snapshot();
    let summary = c.summary();
    let [avg_power, avg_heart_rate, avg_cadence, _] = summary.metrics.map(|m| m.map(|s| s.mean));
    let mut settings = std::collections::BTreeMap::<String, WheelSetting>::new();
    for (id, value, observed) in c.sources().wheel_settings() {
        let setting = settings
            .entry(id.device_id.clone())
            .or_insert(WheelSetting {
                device_id: id.device_id.clone(),
                circumference_mm: value.map(|v| v.mm()),
                wheel_observed: false,
            });
        setting.wheel_observed |= observed;
    }
    RecordingStatus {
        virtual_speed: c.sources().virtual_speed().is_some(),
        virtual_speed_needs_weight: false,
        pause_reason,
        suspend_observation_available,
        wheel_settings: settings.into_values().collect(),
        sleep_prevention: sleep_prevention.into(),
        activity_id: s.activity_id,
        state: state_name(s.state).unwrap_or("idle").into(),
        elapsed_ms: s.elapsed_ms.to_string(),
        active_ms: s.active_ms.to_string(),
        confirm_short_ride: matches!(s.state, RecordingState::Recording | RecordingState::Paused)
            && s.active_ms < SHORT_RIDE_ACTIVE_MS,
        persisted_through_ms: c.persisted_elapsed_ms().to_string(),
        pending_fragments: c.samples().len(),
        pending_events: c.events().len(),
        storage: storage.into(),
        error: error.as_ref().map(|(_, message)| message.clone()),
        error_kind: error.as_ref().map(|(kind, _)| *kind),
        recovered_activities: recovered,
        three_second_power: c.sources().three_second_power(),
        ride_totals: RideTotals {
            avg_power,
            avg_heart_rate,
            avg_cadence,
            work_kj: summary.work_kj(),
        },
        metrics: [
            Metric::Power,
            Metric::HeartRate,
            Metric::Cadence,
            Metric::Speed,
            Metric::Distance,
        ]
        .into_iter()
        .zip(["power", "heart_rate", "cadence", "speed", "distance"])
        .map(|(metric, name)| {
            let selected = c.selection().and_then(|s| {
                if metric == Metric::Distance {
                    s.distance_source.as_ref()
                } else {
                    s.metrics[metric as usize].as_ref()
                }
            });
            let source_available = metric != Metric::Distance
                || selected.is_some_and(|last| {
                    last.valid_until_ms > c.now_ms()
                        && c.selection().is_some_and(|selection| {
                            selection
                                .metrics
                                .iter()
                                .flatten()
                                .any(|current| current.source == last.source)
                        })
                });
            let value = if metric == Metric::Distance {
                c.selection()
                    .and_then(|s| s.distance.available().then_some(s.distance.meters))
            } else {
                selected.map(|s| s.sample.value)
            };
            LiveMetric {
                virtual_speed: matches!(metric, Metric::Speed | Metric::Distance)
                    && c.sources().virtual_speed().is_some(),
                metric: name.into(),
                value,
                estimated: (metric == Metric::Distance && value.is_some())
                    || selected.is_some_and(|s| {
                        s.sample.quality == training_core::activity::Quality::Estimated
                    }),
                distance_method: (metric == Metric::Distance)
                    .then(|| {
                        c.selection()
                            .and_then(|s| s.distance.method())
                            .map(Into::into)
                    })
                    .flatten(),
                source: selected.map(|s| source_dto(&s.source.id, source_available)),
                preferred: c.sources().preferences(metric).first().map(|id| {
                    source_dto(
                        id,
                        c.selection().is_some_and(|s| {
                            s.metrics[metric as usize]
                                .as_ref()
                                .is_some_and(|m| &m.source.id == id)
                        }),
                    )
                }),
                candidates: c
                    .sources()
                    .candidates(metric)
                    .into_iter()
                    .map(|(id, available)| source_dto(&id, available))
                    .collect(),
            }
        })
        .collect(),
    }
}

impl Actor {
    pub(super) fn projected(&mut self) -> RecordingStatus {
        // Synchronize the display guard before publishing or acknowledging a recording state.
        if matches!(
            self.capture.recording().state(),
            RecordingState::Recording | RecordingState::Paused
        ) {
            self.display_sleep.get_or_insert_default().update("-d");
        } else {
            self.display_sleep = None;
        }
        let sleep_prevention = if cfg!(mobile) {
            "foreground_display"
        } else {
            match (self.sleep.status(), self.display_sleep.as_ref()) {
                ("active", Some(display)) if display.status() == "active" => "active_with_display",
                (_, Some(_)) => "unavailable",
                (system, None) => system,
            }
        };
        let storage_fault = self.blocked || matches!(self.error, Some((ErrorKind::Storage, _)));
        let storage = match self.store.as_ref() {
            None => "unavailable",
            Some(_) if !storage_fault => "healthy",
            Some(_) if self.capture.recording().state() == RecordingState::Interrupted => "failed",
            Some(_) => "degraded",
        };
        let mut status = project(
            &self.capture,
            &self.error,
            self.recovered,
            storage,
            sleep_prevention,
            self.wake.pause_reason(&self.capture),
            self.wake.available(),
        );
        status.virtual_speed = self.virtual_speed;
        status.virtual_speed_needs_weight = self.virtual_speed && self.body_weight_kg.is_none();
        status
    }
}

#[test]
fn metric_source_protocols_keep_their_wire_names() {
    for (channel, name) in [
        (Channel::Ftms, "ftms"),
        (Channel::HeartRate, "heart_rate"),
        (Channel::CyclingPower, "cycling_power"),
        (Channel::Csc, "csc"),
    ] {
        let source = SourceId {
            device_id: "sensor".into(),
            channel,
        };
        let dto = source_dto(&source, true);
        assert_eq!(serde_json::to_value(dto).unwrap()["protocol"], name);
    }
}

#[test]
fn short_ride_confirmation_uses_active_time_and_stops_at_five_minutes() {
    let status = |capture: &Capture| project(capture, &None, 0, "healthy", "active", None, true);
    let mut capture = Capture::default();
    assert!(!status(&capture).confirm_short_ride);
    capture.start("ride".into(), 0).unwrap();
    let (mut sample, mut event) = (0, 0);
    for now in (5_000..=295_000).step_by(5_000).chain([299_999]) {
        capture.checkpoint(now).unwrap();
        if let Some(last) = capture.samples().back() {
            sample = last.sequence;
        }
        if let Some((last, _)) = capture.events().back() {
            event = *last;
        }
        capture
            .acknowledge(
                "ride",
                sample,
                event,
                now,
                capture.budget_elapsed_ms(),
                false,
            )
            .unwrap();
    }
    capture.pause(299_999).unwrap();
    capture.advance(301_000).unwrap();
    let paused = status(&capture);
    assert_eq!(
        (paused.elapsed_ms.as_str(), paused.active_ms.as_str()),
        ("301000", "299999")
    );
    assert!(paused.confirm_short_ride);
    capture.resume(301_000).unwrap();
    capture.advance(301_001).unwrap();
    let resumed = status(&capture);
    assert_eq!(resumed.active_ms, "300000");
    assert!(!resumed.confirm_short_ride);
}
