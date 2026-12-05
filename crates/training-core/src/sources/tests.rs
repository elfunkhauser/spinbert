use super::*;
use crate::ftms::PowerSample;

fn id(device: &str, channel: Channel) -> SourceId {
    SourceId {
        device_id: device.into(),
        channel,
    }
}
fn sample(value: f64, at: u64) -> MetricSample {
    MetricSample {
        value,
        received_at_ms: at,
        quality: Quality::Estimated,
    }
}
fn power(watts: i16, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        power: Some(PowerSample {
            watts,
            received_at_ms: at,
        }),
        ..Default::default()
    })
}
fn distance(meters: f64, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        distance: Some(sample(meters, at)),
        ..Default::default()
    })
}
fn setup() -> (SourceSelector, SourceId, SourceId) {
    let mut s = SourceSelector::default();
    let a = id("a", Channel::Ftms);
    let b = id("b", Channel::Ftms);
    s.connect(a.clone(), 1, 0).unwrap();
    s.connect(b.clone(), 1, 0).unwrap();
    (s, a, b)
}
fn value(u: &SelectionUpdate, metric: Metric) -> Option<f64> {
    u.metrics[metric as usize].as_ref().map(|v| v.sample.value)
}

#[test]
fn virtual_speed_uses_instant_power_weight_and_grade_and_ignores_reported_distance() {
    let (mut s, a, _) = setup();
    s.set_virtual_speed(Some((75.0, 0.0)), 0).unwrap();
    s.set_active(true, 0).unwrap();
    let update = s
        .receive(
            &a,
            1,
            0,
            &Measurement::Ftms(IndoorBikeRecord {
                power: Some(PowerSample {
                    watts: 200,
                    received_at_ms: 0,
                }),
                speed: Some(sample(20.0, 0)),
                distance: Some(sample(1000.0, 0)),
                ..Default::default()
            }),
        )
        .unwrap();
    assert!((value(&update, Metric::Speed).unwrap() - 9.373).abs() < 0.001);
    assert_eq!(update.trainer_speed.unwrap().sample.value, 20.0);
    let update = s.tick(1000).unwrap();
    assert!((update.distance.meters - 9.373).abs() < 0.001);
    assert_eq!(update.distance.method(), Some(DistanceMethod::VirtualSpeed));
    let update = s.set_virtual_speed(Some((75.0, 0.05)), 1000).unwrap();
    assert!((value(&update, Metric::Speed).unwrap() - 4.116).abs() < 0.001);
    let update = s.set_virtual_speed(None, 2000).unwrap();
    assert_eq!(value(&update, Metric::Speed), Some(20.0));
    assert!((update.distance.meters - 13.489).abs() < 0.002);
}

#[test]
fn priority_fallback_recovery_is_continuous_and_not_averaged() {
    let (mut s, a, b) = setup();
    s.set_preferences(Metric::Power, vec![a.clone(), b.clone()], 0)
        .unwrap();
    s.receive(&a, 1, 0, &power(200, 0)).unwrap();
    let u = s.receive(&b, 1, 1000, &power(100, 1000)).unwrap();
    assert_eq!(value(&u, Metric::Power), Some(200.0));
    let u = s.tick(3000).unwrap();
    assert_eq!(value(&u, Metric::Power), Some(100.0));
    assert_eq!(u.changes[0].previous.as_ref().unwrap().id, a);
    assert_eq!(u.changes[0].next.as_ref().unwrap().id, b);
    assert_eq!(
        value(
            &s.receive(&a, 1, 3100, &power(220, 3100)).unwrap(),
            Metric::Power
        ),
        Some(100.0)
    );
    s.receive(&b, 1, 3900, &power(110, 3900)).unwrap();
    assert_eq!(value(&s.tick(5099).unwrap(), Metric::Power), Some(110.0));
    assert_eq!(value(&s.tick(5100).unwrap(), Metric::Power), Some(220.0));
    let u = s.tick(6100).unwrap();
    assert_eq!(value(&u, Metric::Power), Some(110.0));
    let u = s.tick(6900).unwrap();
    assert_eq!(value(&u, Metric::Power), None);
    assert!(u.changes[0].next.is_none());
    assert!(s.tick(6901).unwrap().changes.is_empty());
}

#[test]
fn virtual_speed_keeps_power_gaps_and_pause_boundaries_and_labels_mode_changes() {
    let (mut s, a, b) = setup();
    s.set_virtual_speed(Some((75.0, 0.0)), 0).unwrap();
    s.set_active(true, 0).unwrap();
    s.change_preferences(Metric::Distance, vec![b.clone()], true, 0)
        .unwrap();
    s.receive(&a, 1, 0, &power(200, 0)).unwrap();
    // A separate fresh trainer speed never fills a virtual power gap.
    s.receive(
        &b,
        1,
        2000,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(20.0, 2000)),
            ..Default::default()
        }),
    )
    .unwrap();
    let expired = s.tick(3000).unwrap();
    assert_eq!(value(&expired, Metric::Speed), None);
    assert_eq!(expired.distance.coverage_ms, 3000);
    assert_eq!(s.tick(4000).unwrap().distance, expired.distance);
    s.receive(&a, 1, 4000, &power(200, 4000)).unwrap();
    let zero = s.receive(&a, 1, 4500, &power(0, 4500)).unwrap();
    assert_eq!(value(&zero, Metric::Speed), Some(0.0));
    assert!(s.three_second_power().unwrap() > 0.0);
    s.set_active(false, 5000).unwrap();
    let paused = s.tick(6000).unwrap().distance;
    assert_eq!(paused.coverage_ms, 4000);
    assert!((paused.meters - 32.8055).abs() < 0.003);
    s.set_active(true, 6000).unwrap();
    s.set_virtual_speed(None, 6000).unwrap();
    s.receive(&b, 1, 6000, &distance(1000.0, 6000)).unwrap();
    let mixed = s
        .receive(&b, 1, 7000, &distance(1010.0, 7000))
        .unwrap()
        .distance;
    assert_eq!(mixed.method(), Some(DistanceMethod::MixedVirtual));
    assert_eq!(mixed.coverage_ms, 5000);
    assert!((mixed.meters - paused.meters - 10.0).abs() < 0.001);
}
#[test]
fn recovery_clock_resets_after_a_stale_interval() {
    let (mut s, a, b) = setup();
    s.receive(&b, 1, 0, &power(100, 0)).unwrap();
    s.receive(&a, 1, 100, &power(200, 100)).unwrap();
    s.receive(&b, 1, 3000, &power(110, 3000)).unwrap();
    s.tick(3100).unwrap();
    assert_eq!(
        value(
            &s.receive(&a, 1, 3200, &power(210, 3200)).unwrap(),
            Metric::Power
        ),
        Some(110.0)
    );
    assert_eq!(value(&s.tick(5199).unwrap(), Metric::Power), Some(110.0));
    assert_eq!(value(&s.tick(5200).unwrap(), Metric::Power), Some(210.0));
}
#[test]
fn hr_contact_and_zero_do_not_fabricate_valid_hr_or_extend_expiry() {
    let mut s = SourceSelector::default();
    let h = id("strap", Channel::HeartRate);
    s.connect(h.clone(), 1, 0).unwrap();
    let mut hr = crate::heart_rate::decode_measurement(&[0, 100]).unwrap();
    s.receive(&h, 1, 0, &Measurement::HeartRate(hr.clone()))
        .unwrap();
    assert_eq!(
        value(&s.tick(4999).unwrap(), Metric::HeartRate),
        Some(100.0)
    );
    assert_eq!(value(&s.tick(5000).unwrap(), Metric::HeartRate), None);
    hr.sensor_contact = SensorContact::NotDetected;
    assert_eq!(
        value(
            &s.receive(&h, 1, 5100, &Measurement::HeartRate(hr.clone()))
                .unwrap(),
            Metric::HeartRate
        ),
        None
    );
    hr.sensor_contact = SensorContact::Detected;
    hr.beats_per_minute = 0;
    assert_eq!(
        value(
            &s.receive(&h, 1, 5200, &Measurement::HeartRate(hr)).unwrap(),
            Metric::HeartRate
        ),
        None
    );
}
#[test]
fn equal_timestamps_missing_fields_and_old_generations_do_not_refresh() {
    let (mut s, a, _) = setup();
    s.receive(&a, 1, 0, &power(-20, 0)).unwrap();
    assert_eq!(
        value(
            &s.receive(&a, 1, 100, &power(200, 0)).unwrap(),
            Metric::Power
        ),
        Some(-20.0)
    );
    s.receive(&a, 1, 200, &Measurement::Ftms(IndoorBikeRecord::default()))
        .unwrap();
    assert_eq!(value(&s.tick(3000).unwrap(), Metric::Power), None);
    s.disconnect(&a, 1, 3100).unwrap();
    s.connect(a.clone(), 2, 3100).unwrap();
    assert_eq!(
        value(
            &s.receive(&a, 1, 3200, &power(900, 3200)).unwrap(),
            Metric::Power
        ),
        None
    );
    s.receive(&a, 2, 3300, &power(0, 3300)).unwrap();
    assert_eq!(
        value(&s.disconnect(&a, 1, 3400).unwrap(), Metric::Power),
        Some(0.0)
    );
    assert_eq!(s.connect(a, 2, 3400), Err(SourceError::InvalidGeneration));
}
#[test]
fn source_channels_are_distinct_and_configured_choice_is_explicit() {
    let mut s = SourceSelector::default();
    let trainer = id("same-peer", Channel::Ftms);
    let cps = id("same-peer", Channel::CyclingPower);
    s.connect(trainer.clone(), 1, 0).unwrap();
    s.connect(cps.clone(), 1, 0).unwrap();
    s.receive(&trainer, 1, 0, &power(180, 0)).unwrap();
    let p = crate::cycling_power::decode_measurement(&[0, 0, 200, 0]).unwrap();
    let u = s
        .receive(&cps, 1, 100, &Measurement::CyclingPower(p))
        .unwrap();
    assert_eq!(value(&u, Metric::Power), Some(180.0));
    let u = s
        .set_preferences(Metric::Power, vec![cps.clone(), trainer.clone()], 100)
        .unwrap();
    assert_eq!(value(&u, Metric::Power), Some(200.0));
    assert_eq!(u.changes[0].reason, ChangeReason::Preference);
    assert_eq!(
        s.set_preferences(Metric::Power, vec![cps.clone(), cps], 100),
        Err(SourceError::InvalidSource)
    );
    assert_eq!(
        s.receive(&trainer, 1, 101, &Measurement::CyclingPower(p)),
        Err(SourceError::InvalidMeasurement)
    );
}
#[test]
fn preference_change_does_not_bypass_another_metrics_recovery_window() {
    let (mut s, a, b) = setup();
    s.receive(
        &b,
        1,
        0,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(5.0, 0)),
            ..Default::default()
        }),
    )
    .unwrap();
    s.receive(
        &a,
        1,
        100,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(7.0, 100)),
            ..Default::default()
        }),
    )
    .unwrap();
    let u = s.set_preferences(Metric::Power, vec![a], 100).unwrap();
    assert_eq!(value(&u, Metric::Speed), Some(5.0));
}
#[test]
fn distance_switch_10km_to_3km_baselines_do_not_change_session_total() {
    let (mut s, a, b) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &distance(8000.0, 0)).unwrap();
    // Increment in bounded 2-second spans, without inventing implausible travel.
    for i in 1..=20 {
        s.receive(
            &a,
            1,
            i * 2000,
            &distance(8000.0 + i as f64 * 100.0, i * 2000),
        )
        .unwrap();
    }
    assert_eq!(s.tick(40_000).unwrap().distance.meters, 2000.0);
    s.receive(&b, 1, 40_000, &distance(3000.0, 40_000)).unwrap();
    let u = s
        .set_preferences(Metric::Distance, vec![b.clone(), a], 40_000)
        .unwrap();
    assert_eq!(u.distance.meters, 2000.0);
    let u = s.receive(&b, 1, 41_000, &distance(3010.0, 41_000)).unwrap();
    assert_eq!(u.distance.meters, 2010.0);
    assert_eq!(s.tick(41_500).unwrap().distance, u.distance);
    let reset = s.receive(&b, 1, 42_000, &distance(0.0, 42_000)).unwrap();
    assert_eq!(reset.distance.meters, 2010.0);
    assert_eq!(
        reset.changes.last().unwrap().reason,
        ChangeReason::DistanceDiscontinuity
    );
    assert_eq!(
        s.receive(&b, 1, 43_000, &distance(10.0, 43_000))
            .unwrap()
            .distance
            .meters,
        2020.0
    );
}
#[test]
fn pause_resume_stale_and_reconnect_do_not_bridge_distance() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &distance(1000.0, 0)).unwrap();
    let u = s.receive(&a, 1, 1000, &distance(1010.0, 1000)).unwrap();
    assert_eq!(u.distance.coverage_ms, 1000);
    s.set_active(false, 1100).unwrap();
    s.receive(&a, 1, 2000, &distance(1200.0, 2000)).unwrap();
    s.set_active(true, 2500).unwrap();
    s.receive(&a, 1, 3000, &distance(1300.0, 3000)).unwrap();
    let u = s.receive(&a, 1, 4000, &distance(1310.0, 4000)).unwrap();
    assert_eq!(u.distance.meters, 20.0);
    assert_eq!(u.distance.coverage_ms, 2000);
    s.tick(7000).unwrap();
    s.receive(&a, 1, 8000, &distance(2000.0, 8000)).unwrap();
    assert_eq!(
        s.receive(&a, 1, 9000, &distance(2010.0, 9000))
            .unwrap()
            .distance
            .meters,
        30.0
    );
    s.disconnect(&a, 1, 9100).unwrap();
    s.connect(a.clone(), 2, 9100).unwrap();
    s.receive(&a, 2, 9200, &distance(50_000.0, 9200)).unwrap();
    assert_eq!(
        s.receive(&a, 2, 10_200, &distance(50_010.0, 10_200))
            .unwrap()
            .distance
            .meters,
        40.0
    );
}
#[test]
fn recovered_distance_source_cannot_bridge_before_its_selection() {
    let (mut s, a, b) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&b, 1, 0, &distance(3000.0, 0)).unwrap();
    s.receive(&b, 1, 1000, &distance(3010.0, 1000)).unwrap();
    s.receive(&a, 1, 1100, &distance(10_000.0, 1100)).unwrap();
    s.receive(&b, 1, 3000, &distance(3030.0, 3000)).unwrap();
    let u = s.tick(3100).unwrap();
    assert_eq!(u.distance.meters, 30.0);
    s.receive(&a, 1, 3200, &distance(10_020.0, 3200)).unwrap();
    assert_eq!(
        s.receive(&a, 1, 4200, &distance(10_030.0, 4200))
            .unwrap()
            .distance
            .meters,
        40.0
    );
}
#[test]
fn implausible_cumulative_jump_and_negative_non_power_values_are_gaps() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &distance(0.0, 0)).unwrap();
    let u = s
        .receive(&a, 1, 1000, &distance(1_000_000.0, 1000))
        .unwrap();
    assert!(!u.distance.available());
    assert_eq!(
        u.changes.last().unwrap().reason,
        ChangeReason::DistanceDiscontinuity
    );
    let u = s.receive(&a, 1, 2000, &distance(f64::NAN, 2000)).unwrap();
    assert_eq!(value(&u, Metric::Distance), None);
    let u = s
        .receive(
            &a,
            1,
            2100,
            &Measurement::Ftms(IndoorBikeRecord {
                speed: Some(sample(-1.0, 2100)),
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(value(&u, Metric::Speed), None);
}
#[test]
fn csc_and_cps_use_shared_counter_rules_and_require_circumference() {
    for channel in [Channel::Csc, Channel::CyclingPower] {
        let mut s = SourceSelector::default();
        let wheel = id("wheel", channel);
        s.connect(wheel.clone(), 1, 0).unwrap();
        s.set_active(true, 0).unwrap();
        let ticks = if channel == Channel::Csc { 1024 } else { 2048 };
        let packet = |count, time| {
            if channel == Channel::Csc {
                Measurement::Csc(CscMeasurement {
                    wheel: Some(CounterReading {
                        revolutions: count,
                        event_time: time,
                    }),
                    crank: None,
                })
            } else {
                let mut p = crate::cycling_power::decode_measurement(&[0, 0, 100, 0]).unwrap();
                p.wheel = Some(crate::cycling_power::WheelRevolutions {
                    cumulative: count,
                    last_event_2048ths: time,
                });
                Measurement::CyclingPower(p)
            }
        };
        s.receive(&wheel, 1, 0, &packet(100, 0)).unwrap();
        let u = s.receive(&wheel, 1, 1000, &packet(102, ticks)).unwrap();
        assert_eq!(value(&u, Metric::Speed), None);
        assert!(!u.distance.available());
        s.set_circumference(
            &wheel,
            Some(WheelCircumference::from_mm(2100).unwrap()),
            1000,
        )
        .unwrap();
        s.receive(&wheel, 1, 1100, &packet(102, ticks)).unwrap();
        s.receive(&wheel, 1, 2100, &packet(104, 2 * ticks)).unwrap();
        let u = s.receive(&wheel, 1, 3100, &packet(106, 3 * ticks)).unwrap();
        assert_eq!(value(&u, Metric::Speed), Some(4.2));
        assert_eq!(u.distance.meters, 4.2);
        assert_eq!(s.tick(3200).unwrap().distance, u.distance);
        s.set_circumference(
            &wheel,
            Some(WheelCircumference::from_mm(2200).unwrap()),
            3300,
        )
        .unwrap();
        s.receive(&wheel, 1, 3400, &packet(106, 3 * ticks)).unwrap();
        s.receive(&wheel, 1, 4400, &packet(108, 4 * ticks)).unwrap();
        let u = s.receive(&wheel, 1, 5400, &packet(110, 5 * ticks)).unwrap();
        assert!((u.distance.meters - 8.6).abs() < 1e-9);
    }
}
#[test]
fn first_revolution_after_stopping_preserves_distance_without_emitting_rates() {
    let mut selector = SourceSelector::default();
    let sensor = id("wheel-and-crank", Channel::Csc);
    selector.connect(sensor.clone(), 1, 0).unwrap();
    selector
        .set_circumference(&sensor, Some(WheelCircumference::from_mm(2000).unwrap()), 0)
        .unwrap();
    selector.set_active(true, 0).unwrap();
    let packet = |revolutions, event_time| {
        let reading = Some(CounterReading {
            revolutions,
            event_time,
        });
        Measurement::Csc(CscMeasurement {
            wheel: reading,
            crank: reading,
        })
    };
    selector.receive(&sensor, 1, 0, &packet(100, 0)).unwrap();
    selector
        .receive(&sensor, 1, 1000, &packet(101, 1024))
        .unwrap();
    for second in 2..=8 {
        selector
            .receive(&sensor, 1, second * 1000, &packet(101, 1024))
            .unwrap();
    }
    let stopped = selector
        .receive(&sensor, 1, 9000, &packet(101, 1024))
        .unwrap();
    assert_eq!(value(&stopped, Metric::Cadence), Some(0.0));
    assert_eq!(value(&stopped, Metric::Speed), Some(0.0));

    let first = selector
        .receive(&sensor, 1, 10000, &packet(102, 10240))
        .unwrap();
    assert_eq!(value(&first, Metric::Cadence), None);
    assert_eq!(value(&first, Metric::Speed), None);
    assert_eq!(first.distance.meters, stopped.distance.meters + 2.0);

    let second = selector
        .receive(&sensor, 1, 11000, &packet(103, 11264))
        .unwrap();
    assert_eq!(value(&second, Metric::Cadence), Some(60.0));
    assert_eq!(value(&second, Metric::Speed), Some(2.0));
    assert_eq!(second.distance.meters, first.distance.meters + 2.0);
}

#[test]
fn zero_distance_has_coverage_but_missing_distance_has_none() {
    let (mut s, a, _) = setup();
    assert!(!s.tick(0).unwrap().distance.available());
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &distance(100.0, 0)).unwrap();
    let u = s.receive(&a, 1, 1000, &distance(100.0, 1000)).unwrap();
    assert!(u.distance.available());
    assert_eq!(u.distance.meters, 0.0);
    assert_eq!(u.distance.coverage_ms, 1000);
    s.reset_distance(1000).unwrap();
    assert!(!s.tick(1000).unwrap().distance.available());
}
#[test]
fn invalid_time_and_capacity_fail_without_unbounded_growth() {
    let mut s = SourceSelector::default();
    for i in 0..128 {
        s.connect(id(&format!("peer-{i}"), Channel::Ftms), 1, 0)
            .unwrap();
    }
    assert_eq!(
        s.connect(id("overflow", Channel::Ftms), 1, 0),
        Err(SourceError::Capacity)
    );
    let a = id("peer-0", Channel::Ftms);
    assert_eq!(
        s.receive(&a, 1, 0, &power(100, 1)),
        Err(SourceError::InvalidMeasurement)
    );
    s.tick(100).unwrap();
    assert_eq!(s.tick(99), Err(SourceError::ClockWentBackwards));
    assert_eq!(s.tick(100).unwrap().metrics, [None, None, None, None, None]);
}

#[test]
fn cps_calibration_flag_withdraws_power_and_other_metrics_remain_independent() {
    let mut s = SourceSelector::default();
    let meter = id("meter", Channel::CyclingPower);
    let trainer = id("trainer", Channel::Ftms);
    let hr = id("strap", Channel::HeartRate);
    for source in [&meter, &trainer, &hr] {
        s.connect(source.clone(), 1, 0).unwrap();
    }
    s.set_preferences(Metric::Power, vec![meter.clone(), trainer.clone()], 0)
        .unwrap();
    let mut p = crate::cycling_power::decode_measurement(&[0, 0, 200, 0]).unwrap();
    s.receive(&meter, 1, 0, &Measurement::CyclingPower(p))
        .unwrap();
    s.receive(&trainer, 1, 100, &power(150, 100)).unwrap();
    let h = crate::heart_rate::decode_measurement(&[6, 110]).unwrap();
    s.receive(&hr, 1, 100, &Measurement::HeartRate(h)).unwrap();
    p.offset_compensation_required = true;
    let u = s
        .receive(&meter, 1, 200, &Measurement::CyclingPower(p))
        .unwrap();
    assert_eq!(value(&u, Metric::Power), Some(150.0));
    assert_eq!(value(&u, Metric::HeartRate), Some(110.0));
    let u = s.disconnect(&trainer, 1, 300).unwrap();
    assert_eq!(value(&u, Metric::Power), None);
    assert_eq!(value(&u, Metric::HeartRate), Some(110.0));
}
#[test]
fn crank_without_wheel_calibration_produces_only_supported_metrics() {
    let mut s = SourceSelector::default();
    let crank = id("crank", Channel::Csc);
    s.connect(crank.clone(), 1, 0).unwrap();
    let packet = |revolutions, event_time| {
        Measurement::Csc(CscMeasurement {
            wheel: None,
            crank: Some(CounterReading {
                revolutions,
                event_time,
            }),
        })
    };
    s.receive(&crank, 1, 0, &packet(100, 0)).unwrap();
    let u = s.receive(&crank, 1, 1000, &packet(101, 1024)).unwrap();
    assert_eq!(value(&u, Metric::Cadence), Some(60.0));
    assert_eq!(value(&u, Metric::Speed), None);
    assert_eq!(value(&u, Metric::Distance), None);
    assert_eq!(
        s.receive(&crank, 1, 1100, &packet(65536, 2048)),
        Err(SourceError::InvalidMeasurement)
    );
    assert_eq!(value(&s.tick(1100).unwrap(), Metric::Cadence), Some(60.0));
    assert_eq!(value(&s.tick(4000).unwrap(), Metric::Cadence), None);
}

#[test]
fn each_ftms_field_keeps_its_own_receipt_and_expiry() {
    let (mut s, a, _) = setup();
    s.receive(
        &a,
        1,
        1000,
        &Measurement::Ftms(IndoorBikeRecord {
            power: Some(PowerSample {
                watts: 180,
                received_at_ms: 0,
            }),
            speed: Some(sample(5.0, 900)),
            ..Default::default()
        }),
    )
    .unwrap();
    let u = s.tick(3000).unwrap();
    assert_eq!(value(&u, Metric::Power), None);
    assert_eq!(value(&u, Metric::Speed), Some(5.0));
    assert_eq!(
        u.metrics[Metric::Speed as usize]
            .as_ref()
            .unwrap()
            .valid_until_ms,
        3900
    );
    let u = s
        .receive(
            &a,
            1,
            3001,
            &Measurement::Ftms(IndoorBikeRecord {
                speed: Some(sample(6.0, 3001)),
                ..Default::default()
            }),
        )
        .unwrap();
    assert_eq!(value(&u, Metric::Power), None);
    assert_eq!(value(&s.tick(6001).unwrap(), Metric::Speed), None);
}

#[test]
fn wheel_changes_ignore_delayed_baselines_without_losing_power_or_cadence() {
    for channel in [Channel::Csc, Channel::CyclingPower] {
        let mut selector = SourceSelector::default();
        let source = id("wheel", channel);
        selector.connect(source.clone(), 1, 0).unwrap();
        selector
            .set_circumference(&source, Some(WheelCircumference::from_mm(2000).unwrap()), 0)
            .unwrap();
        let ticks = if channel == Channel::Csc { 1024 } else { 2048 };
        let packet = |count: u16, time: u16| {
            let crank = CounterReading {
                revolutions: count.into(),
                event_time: time / (ticks / 1024),
            };
            if channel == Channel::Csc {
                Measurement::Csc(CscMeasurement {
                    wheel: Some(CounterReading {
                        revolutions: count.into(),
                        event_time: time,
                    }),
                    crank: Some(crank),
                })
            } else {
                let mut p = crate::cycling_power::decode_measurement(&[0, 0, 100, 0]).unwrap();
                p.wheel = Some(crate::cycling_power::WheelRevolutions {
                    cumulative: count.into(),
                    last_event_2048ths: time,
                });
                p.crank = Some(crate::cycling_power::CrankRevolutions {
                    cumulative: count,
                    last_event_1024ths: crank.event_time,
                });
                Measurement::CyclingPower(p)
            }
        };
        selector.receive(&source, 1, 500, &packet(10, 0)).unwrap();
        assert!(selector.wheel_settings().next().unwrap().2);
        selector
            .set_circumference(
                &source,
                Some(WheelCircumference::from_mm(3000).unwrap()),
                1500,
            )
            .unwrap();
        let late = selector
            .receive_at(&source, 1, 1000, 1600, &packet(11, ticks))
            .unwrap();
        assert_eq!(value(&late, Metric::Speed), None);
        assert_eq!(value(&late, Metric::Cadence), Some(60.0));
        if channel == Channel::CyclingPower {
            assert_eq!(value(&late, Metric::Power), Some(100.0));
        }
        let equal_boundary = selector
            .receive_at(&source, 1, 1500, 1650, &packet(11, ticks))
            .unwrap();
        assert_eq!(value(&equal_boundary, Metric::Speed), None);
        let first = selector
            .receive(&source, 1, 1700, &packet(12, 2 * ticks))
            .unwrap();
        assert_eq!(value(&first, Metric::Speed), None);
        let second = selector
            .receive(&source, 1, 2700, &packet(13, 3 * ticks))
            .unwrap();
        assert_eq!(value(&second, Metric::Speed), Some(3.0));
        selector
            .set_circumference(
                &source,
                Some(WheelCircumference::from_mm(3000).unwrap()),
                2800,
            )
            .unwrap();
        assert_eq!(
            value(
                &selector
                    .receive(&source, 1, 3700, &packet(14, 4 * ticks))
                    .unwrap(),
                Metric::Speed
            ),
            Some(3.0)
        );
        let cleared = selector.set_circumference(&source, None, 3800).unwrap();
        assert_eq!(value(&cleared, Metric::Speed), None);
        assert!(!cleared.distance.available());
    }
}

#[test]
fn sleep_requires_new_generation_and_strict_outer_and_embedded_receipts() {
    let (mut s, a, _) = setup();
    s.set_preferences(Metric::Power, vec![a.clone()], 0)
        .unwrap();
    s.receive(&a, 1, 0, &power(100, 0)).unwrap();
    let invalidated = s.invalidate(1100).unwrap();
    assert!(invalidated.metrics.iter().all(Option::is_none));
    assert_eq!(s.preferences(Metric::Power), std::slice::from_ref(&a));
    assert_eq!(
        s.connect(a.clone(), 1, 1101),
        Err(SourceError::InvalidGeneration)
    );
    assert_eq!(
        value(
            &s.receive(&a, 1, 1101, &power(900, 1101)).unwrap(),
            Metric::Power
        ),
        None
    );
    s.connect(a.clone(), 2, 1101).unwrap();
    assert_eq!(
        value(
            &s.receive_at(&a, 2, 1100, 1102, &power(900, 1102)).unwrap(),
            Metric::Power
        ),
        None
    );
    let mixed = s
        .receive(
            &a,
            2,
            1103,
            &Measurement::Ftms(IndoorBikeRecord {
                power: Some(PowerSample {
                    watts: 900,
                    received_at_ms: 1100,
                }),
                speed: Some(sample(5.0, 1103)),
                cadence: Some(sample(60.0, 1099)),
                distance: Some(sample(1000.0, 1100)),
            }),
        )
        .unwrap();
    assert_eq!(value(&mixed, Metric::Power), None);
    assert_eq!(value(&mixed, Metric::Speed), Some(5.0));
    assert_eq!(value(&mixed, Metric::Cadence), None);
    assert_eq!(value(&mixed, Metric::Distance), None);
    let brand_new = id("new", Channel::Ftms);
    s.connect(brand_new.clone(), 1, 1104).unwrap();
    assert_eq!(
        value(
            &s.receive(&brand_new, 1, 1105, &power(900, 1100)).unwrap(),
            Metric::Power
        ),
        None
    );
    assert_eq!(
        value(
            &s.receive(&a, 2, 1106, &power(200, 1106)).unwrap(),
            Metric::Power
        ),
        Some(200.0)
    );
}

#[test]
fn sleep_and_resume_reset_counter_baselines_without_resetting_distance_or_settings() {
    let mut s = SourceSelector::default();
    let sensor = id("wheel", Channel::Csc);
    s.connect(sensor.clone(), 1, 0).unwrap();
    let circumference = Some(WheelCircumference::from_mm(2000).unwrap());
    s.set_circumference(&sensor, circumference, 0).unwrap();
    s.set_active(true, 0).unwrap();
    let packet = |count, time| {
        Measurement::Csc(CscMeasurement {
            wheel: Some(CounterReading {
                revolutions: count,
                event_time: time,
            }),
            crank: Some(CounterReading {
                revolutions: count,
                event_time: time,
            }),
        })
    };
    for i in 0..3 {
        s.receive(
            &sensor,
            1,
            100 + i * 1000,
            &packet(100 + i as u32, (i * 1024) as u16),
        )
        .unwrap();
    }
    assert_eq!(s.tick(2100).unwrap().distance.meters, 2.0);
    s.set_active(false, 2100).unwrap();
    let invalidated = s.invalidate(2200).unwrap();
    assert_eq!(invalidated.distance.meters, 2.0);
    assert_eq!(s.streams[&sensor].wheel_meters, 4.0);
    assert_eq!(s.streams[&sensor].wheel.circumference(), circumference);
    assert!(s.streams[&sensor].wheel_observed);
    s.connect(sensor.clone(), 2, 2201).unwrap();
    s.receive(&sensor, 2, 2202, &packet(500, 4000)).unwrap();
    s.receive(&sensor, 2, 2302, &packet(501, 4100)).unwrap();
    s.set_active(true, 2500).unwrap();
    assert_eq!(s.wheel_settings().next().unwrap().1, circumference);
    let first = s.receive(&sensor, 2, 3000, &packet(900, 5000)).unwrap();
    assert_eq!(value(&first, Metric::Speed), None);
    assert_eq!(value(&first, Metric::Cadence), None);
    s.receive(&sensor, 2, 4000, &packet(901, 6024)).unwrap();
    let resumed = s.receive(&sensor, 2, 5000, &packet(902, 7048)).unwrap();
    assert_eq!(value(&resumed, Metric::Speed), Some(2.0));
    assert_eq!(value(&resumed, Metric::Cadence), Some(60.0));
    assert_eq!(resumed.distance.meters, 4.0);
}

fn speed(meters_per_second: f64, at: u64) -> Measurement {
    Measurement::Ftms(IndoorBikeRecord {
        speed: Some(sample(meters_per_second, at)),
        ..Default::default()
    })
}

#[test]
fn speed_time_distance_uses_covered_intervals_not_render_frequency() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    for second in 1..=600 {
        let at = second * 1_000;
        s.tick(at - 500).unwrap();
        s.receive(&a, 1, at, &speed(10.0, at)).unwrap();
        s.tick(at).unwrap();
    }
    let distance = s.tick(600_000).unwrap().distance;
    assert_eq!(distance.meters, 6_000.0);
    assert_eq!(distance.coverage_ms, 600_000);
    assert_eq!(distance.calculated_coverage_ms, 600_000);
    assert_eq!(distance.method(), Some(DistanceMethod::SpeedTime));

    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    for second in 0..=120 {
        let at = second * 1_000;
        s.receive(&a, 1, at, &speed(if second < 60 { 5.0 } else { 10.0 }, at))
            .unwrap();
    }
    assert_eq!(s.tick(120_000).unwrap().distance.meters, 900.0);
}

#[test]
fn calculated_distance_stops_at_expiry_and_retains_its_last_source() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    let u = s.tick(10_000).unwrap();
    assert_eq!(u.distance.meters, 30.0);
    assert_eq!(u.distance.coverage_ms, 3_000);
    assert!(u.metrics[Metric::Speed as usize].is_none());
    assert_eq!(u.distance_source.unwrap().source.id, a);
    assert_eq!(s.tick(20_000).unwrap().distance.meters, 30.0);
    s.receive(&a, 1, 20_000, &speed(10.0, 20_000)).unwrap();
    assert_eq!(s.tick(21_000).unwrap().distance.meters, 40.0);
    assert!(s.tick(20_999).is_err());
    assert_eq!(s.tick(21_000).unwrap().distance.meters, 40.0);
    s.disconnect(&a, 1, 21_000).unwrap();
    assert_eq!(s.tick(24_000).unwrap().distance.meters, 40.0);
    s.connect(a.clone(), 2, 24_000).unwrap();
    s.receive(&a, 1, 24_000, &speed(99.0, 24_000)).unwrap();
    s.receive(&a, 2, 24_000, &speed(10.0, 24_000)).unwrap();
    let reconnected = s.tick(25_000).unwrap();
    assert_eq!(reconnected.distance.meters, 50.0);
    assert_eq!(reconnected.distance_source.unwrap().source.generation, 2);
}

#[test]
fn reported_distance_wins_and_cannot_recount_a_calculated_span() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    let report = |meters, at| {
        Measurement::Ftms(IndoorBikeRecord {
            distance: Some(sample(meters, at)),
            speed: Some(sample(20.0, at)),
            ..Default::default()
        })
    };
    s.receive(&a, 1, 0, &report(0.0, 0)).unwrap();
    let first = s.receive(&a, 1, 1_000, &report(5.0, 1_000)).unwrap();
    assert_eq!(first.distance.meters, 5.0);
    assert_eq!(first.distance.method(), Some(DistanceMethod::Device));
    s.receive(&a, 1, 2_000, &speed(20.0, 2_000)).unwrap();
    assert_eq!(s.tick(4_000).unwrap().distance.meters, 5.0);
    let calculated = s.tick(5_000).unwrap();
    assert_eq!(calculated.distance.meters, 25.0);
    assert_eq!(calculated.distance.coverage_ms, 2_000);
    assert_eq!(calculated.distance.calculated_coverage_ms, 1_000);
    assert_eq!(calculated.distance.method(), Some(DistanceMethod::Mixed));
    let baseline = s.receive(&a, 1, 5_000, &report(50.0, 5_000)).unwrap();
    assert_eq!(baseline.distance.meters, 25.0);
    let next = s.receive(&a, 1, 6_000, &report(55.0, 6_000)).unwrap();
    assert_eq!(next.distance.meters, 30.0);
    assert_eq!(next.distance.coverage_ms, 3_000);
    assert_eq!(next.distance.calculated_coverage_ms, 1_000);
}

#[test]
fn calculated_distance_excludes_pause_and_sleep() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    s.tick(1_000).unwrap();
    s.set_active(false, 1_000).unwrap();
    assert_eq!(s.tick(10_000).unwrap().distance.meters, 10.0);
    s.set_active(true, 10_000).unwrap();
    s.receive(&a, 1, 10_000, &speed(10.0, 10_000)).unwrap();
    assert_eq!(s.tick(11_000).unwrap().distance.meters, 20.0);
    assert_eq!(s.invalidate(40_000).unwrap().distance.meters, 20.0);
    s.reset_distance(40_000).unwrap();
    assert_eq!(s.tick(40_000).unwrap().distance, DistanceTotal::default());
}

#[test]
fn calculated_distance_uses_selected_speed_and_preserves_known_zero() {
    let (mut s, a, b) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    s.receive(&b, 1, 0, &speed(20.0, 0)).unwrap();
    assert_eq!(s.tick(1_000).unwrap().distance.meters, 10.0);
    s.set_preferences(Metric::Speed, vec![b.clone()], 1_000)
        .unwrap();
    let u = s.tick(1_500).unwrap();
    assert_eq!(u.distance.meters, 20.0);
    assert_eq!(u.distance_source.unwrap().source.id, b);
    s.disconnect(&b, 1, 1_500).unwrap();
    let u = s.tick(2_000).unwrap();
    assert_eq!(u.distance.meters, 25.0);
    assert_eq!(u.distance_source.unwrap().source.id, a);
    assert_eq!(s.set_active(false, 2_500).unwrap().distance.meters, 30.0);

    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(0.0, 0)).unwrap();
    let zero = s.tick(1_000).unwrap().distance;
    assert!(zero.available());
    assert_eq!(zero.meters, 0.0);
    assert_eq!(zero.coverage_ms, 1_000);
    s.receive(&a, 1, 1_000, &speed(1e300, 1_000)).unwrap();
    assert_eq!(s.tick(2_000).unwrap().distance, zero);
}

#[test]
fn canonical_distance_coverage_is_disjoint_monotonic_and_not_recreated_by_observation() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    let first = s.tick(1000).unwrap();
    let coverage = first.distance_coverage[0];
    assert_eq!(coverage.sequence, 1);
    assert_eq!(coverage.start_ms, 0);
    assert_eq!(coverage.end_ms, 1000);
    assert_eq!(coverage.millimeters(), 10000);
    assert_eq!(coverage.method, DistanceMethod::SpeedTime);
    assert_eq!(first.clone().distance_coverage[0], coverage);
    assert!(s.tick(1000).unwrap().distance_coverage.is_empty());
    let second = s.tick(2000).unwrap().distance_coverage[0];
    assert_eq!(second.sequence, 2);
    assert_eq!(second.start_ms, 1000);
    assert_eq!(second.millimeters(), 10000);
    let paused = s.set_active(false, 2500).unwrap().distance_coverage[0];
    assert_eq!(paused.millimeters(), 5000);
    assert!(s.tick(3000).unwrap().distance_coverage.is_empty());
    s.reset_distance(3000).unwrap();
    s.set_active(true, 3000).unwrap();
    s.receive(&a, 1, 3000, &speed(10.0, 3000)).unwrap();
    let next = s.tick(3500).unwrap().distance_coverage[0];
    assert!(next.sequence > paused.sequence);
    assert_eq!(next.start_ms, 3000);
    assert_eq!(next.millimeters(), 5000);
}
#[test]
fn clipping_calculated_coverage_at_both_ends_preserves_rounded_distance() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(
        &a,
        1,
        0,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(0.001, 0)),
            ..Default::default()
        }),
    )
    .unwrap();
    let coverage = s.tick(1000).unwrap().distance_coverage[0];
    assert_eq!(coverage.millimeters(), 1);
    assert_eq!(coverage.millimeters_between(0, 250), Some(0));
    assert_eq!(coverage.millimeters_between(250, 500), Some(1));
    assert_eq!(coverage.millimeters_between(500, 1000), Some(0));
    assert_eq!(coverage.millimeters_between(1000, 1200), None);
    let mut counted = coverage.millimeters();
    for at in (2000..=5000).step_by(1000) {
        counted += s
            .receive(&a, 1, at, &speed(0.001, at))
            .unwrap()
            .distance_coverage[0]
            .millimeters();
    }
    assert_eq!(counted, 5);
}
#[test]
fn sparse_reported_coverage_cannot_invent_a_partial_crossing_or_replay_a_late_span() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(&a, 1, 0, &distance(100.0, 0)).unwrap();
    let first = s
        .receive(&a, 1, 1000, &distance(110.0, 1000))
        .unwrap()
        .distance_coverage[0];
    assert_eq!(first.method, DistanceMethod::Device);
    assert_eq!(first.millimeters(), 10000);
    assert_eq!(first.millimeters_between(500, 1000), None);
    assert!(
        s.receive(&a, 1, 1000, &distance(110.0, 1000))
            .unwrap()
            .distance_coverage
            .is_empty()
    );
    s.receive(
        &a,
        1,
        2000,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(10.0, 2000)),
            ..Default::default()
        }),
    )
    .unwrap();
    // Old reported distance expires at 4 seconds. Speed covers 4–5 seconds.
    let calculated = s.tick(5000).unwrap();
    assert_eq!(calculated.distance.meters, 20.0);
    assert_eq!(calculated.distance_coverage[0].start_ms, 4000);
    let delayed = s
        .receive_at(&a, 1, 4500, 5000, &distance(140.0, 4500))
        .unwrap();
    assert!(delayed.distance_coverage.is_empty());
    let crossing = s.receive(&a, 1, 5500, &distance(150.0, 5500)).unwrap();
    assert!(crossing.distance_coverage.is_empty());
    assert_eq!(crossing.distance.meters, 20.0);
    let new = s.receive(&a, 1, 6000, &distance(155.0, 6000)).unwrap();
    assert_eq!(new.distance.meters, 25.0);
    assert_eq!(new.distance_coverage[0].start_ms, 5500);
    assert_eq!(new.distance_coverage[0].millimeters(), 5000);
}
#[test]
fn sub_millimeter_rounding_is_carried_across_canonical_spans_and_zero_is_covered() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    s.receive(
        &a,
        1,
        0,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(0.0005, 0)),
            ..Default::default()
        }),
    )
    .unwrap();
    let values = (1..=4)
        .map(|second| {
            let at = second * 1000;
            s.receive(&a, 1, at, &speed(0.0005, at))
                .unwrap()
                .distance_coverage[0]
                .millimeters()
        })
        .collect::<Vec<_>>();
    assert_eq!(values, vec![1, 0, 1, 0]);
    s.receive(
        &a,
        1,
        4001,
        &Measurement::Ftms(IndoorBikeRecord {
            speed: Some(sample(0.0, 4001)),
            ..Default::default()
        }),
    )
    .unwrap();
    let zero = s.tick(4500).unwrap();
    assert_eq!(zero.distance_coverage[0].millimeters(), 0);
    assert!(zero.distance.available());
}

#[test]
fn live_distance_availability_does_not_confuse_a_retained_total_with_fresh_input() {
    let (mut s, a, _) = setup();
    s.set_active(true, 0).unwrap();
    let initial = s.receive(&a, 1, 0, &speed(10.0, 0)).unwrap();
    assert!(initial.distance_input_available(0));
    let measured = s.tick(1000).unwrap();
    assert!(measured.distance.available());
    assert!(measured.distance_input_available(2999));
    assert!(!measured.distance_input_available(3000));
    let stale = s.tick(4000).unwrap();
    assert!(stale.distance.available());
    assert!(!stale.distance_input_available(4000));
    let unusable = s.receive(&a, 1, 4001, &speed(100.1, 4001)).unwrap();
    assert!(!unusable.distance_input_available(4001));
    let counter = s.receive(&a, 1, 4002, &distance(100.0, 4002)).unwrap();
    assert!(counter.distance_input_available(4002));
}

#[test]
fn combined_meter_reports_one_power_and_crank_cadence_across_an_independent_trainer_drop() {
    let mut selector = SourceSelector::default();
    let trainer = id("trainer", Channel::Ftms);
    let meter = id("linked pedals", Channel::CyclingPower);
    selector.connect(trainer.clone(), 1, 0).unwrap();
    selector.connect(meter.clone(), 1, 0).unwrap();
    selector
        .set_preferences(Metric::Power, vec![meter.clone(), trainer.clone()], 0)
        .unwrap();
    // Left-referenced balance and crank torque precede the crank counter.
    let packet = |bytes: &[u8]| {
        Measurement::CyclingPower(crate::cycling_power::decode_measurement(bytes).unwrap())
    };
    let first = packet(&[0x2f, 0, 200, 0, 96, 32, 0, 0xff, 0xff, 0, 0xfc]);
    let second = packet(&[0x20, 0, 204, 0, 0, 0, 0, 0]);
    selector.receive(&meter, 1, 1, &first).unwrap();
    selector.receive(&trainer, 1, 2, &power(180, 2)).unwrap();
    let live = selector.receive(&meter, 1, 1001, &second).unwrap();
    assert_eq!(value(&live, Metric::Power), Some(204.0));
    assert_eq!(value(&live, Metric::Cadence), Some(60.0));
    let live = selector.disconnect(&trainer, 1, 1002).unwrap();
    assert_eq!(value(&live, Metric::Power), Some(204.0));
    selector.connect(trainer.clone(), 2, 1100).unwrap();
    selector
        .receive(&trainer, 2, 1101, &power(179, 1101))
        .unwrap();
    let fallback = selector.disconnect(&meter, 1, 1200).unwrap();
    assert_eq!(value(&fallback, Metric::Power), Some(179.0));
    assert_eq!(value(&fallback, Metric::Cadence), None);
    selector.connect(meter.clone(), 2, 1300).unwrap();
    selector.receive(&meter, 2, 1301, &first).unwrap();
    selector.receive(&meter, 2, 2301, &second).unwrap();
    let recovered = selector.tick(3301).unwrap();
    assert_eq!(value(&recovered, Metric::Power), Some(204.0));
    assert_eq!(value(&recovered, Metric::Cadence), Some(60.0));
}

#[test]
fn combined_csc_packet_uses_wheel_setting_and_resets_counters_after_silence() {
    let mut selector = SourceSelector::default();
    let sensor = id("wheel and crank", Channel::Csc);
    selector.connect(sensor.clone(), 1, 0).unwrap();
    selector
        .set_circumference(&sensor, Some(WheelCircumference::from_mm(2250).unwrap()), 0)
        .unwrap();
    selector.set_active(true, 0).unwrap();
    let packet = |bytes: &[u8]| Measurement::Csc(crate::csc::decode_measurement(bytes).unwrap());
    let first = packet(&[3, 5, 0, 0, 0, 0, 0xfc, 0xff, 0xff, 0, 0xfc]);
    let second = packet(&[3, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    selector.receive(&sensor, 1, 1, &first).unwrap();
    let moving = selector.receive(&sensor, 1, 1001, &second).unwrap();
    assert_eq!(value(&moving, Metric::Speed), Some(4.5));
    assert_eq!(value(&moving, Metric::Cadence), Some(60.0));
    let stale = selector.receive(&sensor, 1, 7000, &packet(&[0])).unwrap();
    assert_eq!(value(&stale, Metric::Speed), None);
    assert_eq!(value(&stale, Metric::Cadence), None);
    selector.receive(&sensor, 1, 7001, &first).unwrap();
    let fresh = selector.receive(&sensor, 1, 8001, &second).unwrap();
    assert_eq!(value(&fresh, Metric::Speed), Some(4.5));
    selector.disconnect(&sensor, 1, 8100).unwrap();
    let connected = selector.connect(sensor.clone(), 2, 8200).unwrap();
    // Both counters advance by a plausible one-second interval across reconnect.
    let next = packet(&[3, 9, 0, 0, 0, 0, 4, 1, 0, 0, 4]);
    let baseline = selector.receive(&sensor, 2, 9001, &next).unwrap();
    assert_eq!(baseline.distance.meters, connected.distance.meters);
    assert!(baseline.distance_coverage.is_empty());
    assert_eq!(value(&baseline, Metric::Cadence), None);
    assert_eq!(value(&baseline, Metric::Speed), None);
    let next = packet(&[3, 11, 0, 0, 0, 0, 8, 2, 0, 0, 8]);
    let recovered = selector.receive(&sensor, 2, 10001, &next).unwrap();
    assert_eq!(value(&recovered, Metric::Cadence), Some(60.0));
    assert_eq!(value(&recovered, Metric::Speed), Some(4.5));
}
