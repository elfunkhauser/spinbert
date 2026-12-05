use training_core::{
    activity::{ActivitySample, MetricSummary, MetricValue, Quality},
    analysis::{
        Bucket, ComparisonValue, RideSummary, SeriesError, WeekTotal, WeeklyRide,
        WeeklyTotalsError, compare, ramp_ftp_estimate, series, weekly_totals,
    },
    recording::RecordingEventKind,
};

#[test]
fn weekly_totals_assign_rides_by_local_monday_and_keep_empty_weeks() {
    // Vienna local midnights, starting Monday 2025-12-29 (ISO week 1 of 2026).
    let starts = [
        1_766_962_800_000,
        1_767_567_600_000,
        1_768_172_400_000,
        1_768_777_200_000,
    ];
    let sunday = WeeklyRide {
        start_utc_ms: starts[1] - 60_000,
        active_ms: 1_800_000,
        distance_m: Some(12_000.0),
        distance_estimated: false,
    };
    let monday = WeeklyRide {
        start_utc_ms: starts[1],
        active_ms: 2_400_000,
        distance_m: Some(20_000.0),
        distance_estimated: true,
    };
    let rides = [
        monday,
        WeeklyRide {
            start_utc_ms: starts[0] - 1,
            ..monday
        },
        sunday,
        WeeklyRide {
            start_utc_ms: starts[1] + 1,
            active_ms: 600_000,
            distance_m: None,
            ..monday
        },
        WeeklyRide {
            start_utc_ms: starts[1] + 2,
            active_ms: 900_000,
            distance_m: Some(7_000.0),
            distance_estimated: false,
        },
        WeeklyRide {
            start_utc_ms: starts[3],
            ..monday
        },
    ];
    assert_eq!(
        weekly_totals(&rides, &starts).unwrap(),
        [
            WeekTotal {
                start_utc_ms: starts[0],
                ride_count: 1,
                active_ms: 1_800_000,
                distance_m: Some(12_000.0),
                distance_includes_estimated: false,
                rides_without_distance: 0,
            },
            WeekTotal {
                start_utc_ms: starts[1],
                ride_count: 3,
                active_ms: 3_900_000,
                distance_m: Some(27_000.0),
                distance_includes_estimated: true,
                rides_without_distance: 1,
            },
            WeekTotal {
                start_utc_ms: starts[2],
                ..WeekTotal::default()
            }
        ]
    );
}

#[test]
fn weekly_totals_distinguish_missing_distance_from_recorded_zero() {
    let missing = WeeklyRide {
        start_utc_ms: 0,
        active_ms: 15,
        distance_m: None,
        distance_estimated: true,
    };
    let zero = WeeklyRide {
        start_utc_ms: 100,
        distance_m: Some(0.0),
        ..missing
    };
    let totals = weekly_totals(&[missing, zero], &[0, 100, 200]).unwrap();
    assert_eq!(totals[0].distance_m, None);
    assert_eq!(totals[0].rides_without_distance, 1);
    assert!(!totals[0].distance_includes_estimated);
    assert_eq!(totals[1].distance_m, Some(0.0));
    assert_eq!(totals[1].rides_without_distance, 0);
    assert!(totals[1].distance_includes_estimated);
}

#[test]
fn weekly_totals_reject_short_duplicate_and_descending_boundaries() {
    for starts in [&[][..], &[0], &[0, 10, 10, 20], &[0, 20, 10, 30]] {
        assert_eq!(
            weekly_totals(&[], starts),
            Err(WeeklyTotalsError::InvalidBoundaries)
        );
    }
}

fn metric(value: f64, coverage_ms: u64, quality: Quality) -> MetricValue {
    MetricValue {
        value,
        coverage_ms,
        source_id: "trainer".into(),
        quality,
    }
}

fn sample(
    sequence: u64,
    start_ms: u64,
    end_ms: u64,
    power: f64,
    coverage_ms: u64,
) -> ActivitySample {
    ActivitySample {
        sequence,
        start_ms,
        end_ms,
        power: Some(metric(power, coverage_ms, Quality::Measured)),
        heart_rate: None,
        cadence: None,
        speed: None,
        trainer_speed: None,
        distance: None,
    }
}

#[test]
fn twenty_minute_test_scores_only_the_block_and_requires_uninterrupted_power() {
    use training_core::analysis::{TwentyMinuteError, score_twenty_minute_effort};
    use training_core::workout::{BoundaryReason, ExecutionFact, PauseReason};

    let advance = |first_ordinal, last_ordinal, at_ms| ExecutionFact::Advanced {
        first_ordinal,
        last_ordinal,
        at_ms,
        observed_at_ms: at_ms + 15,
        reason: BoundaryReason::Time,
        active_start_ms: 0,
        missed_cues: 0,
        covered_mm: 0,
        calculated: false,
    };
    // Both edge bins contain some non-test power. Their coverage is known, their
    // contribution inside the block is not. Rounding 249.6 before scaling gives 238.
    let start = 10_500;
    let end = start + 1_200_000;
    let finish = advance(3, 4, end + 600_000); // one late tick includes the cool-down
    let facts = [advance(0, 2, start), finish.clone()];
    let mut samples: Vec<_> = (10..=1210)
        .map(|i| sample(i, i * 1000, (i + 1) * 1000, 249.6, 1000))
        .collect();
    samples.first_mut().unwrap().power.as_mut().unwrap().value = 1500.0;
    samples.last_mut().unwrap().power.as_mut().unwrap().value = 1500.0;
    let score = |samples: &[ActivitySample], facts: &[ExecutionFact]| {
        score_twenty_minute_effort(samples, facts, 3, 600_000)
    };
    assert_eq!(score(&samples, &facts), Ok((237, 250)));
    assert_eq!(
        score(&samples[1..], &facts),
        Err(TwentyMinuteError::PowerGap)
    );
    assert_eq!(
        score(&samples[..samples.len() - 1], &facts),
        Err(TwentyMinuteError::PowerGap)
    );
    let pause = ExecutionFact::Paused {
        at_ms: start + 1000,
        reason: PauseReason::User,
    };
    assert_eq!(
        score(&samples, &[facts[0].clone(), pause, finish]),
        Err(TwentyMinuteError::Paused)
    );
    assert_eq!(
        score(&samples, &facts[..1]),
        Err(TwentyMinuteError::Incomplete)
    );
    samples[300].power.as_mut().unwrap().coverage_ms = 999;
    assert_eq!(score(&samples, &facts), Err(TwentyMinuteError::PowerGap));
    samples.remove(300);
    assert_eq!(score(&samples, &facts), Err(TwentyMinuteError::PowerGap));
}

#[test]
fn ramp_ftp_requires_continuous_power_and_rounds_from_the_unrounded_mean() {
    let mut samples = (0..60)
        .map(|i| sample(i + 1, i * 1000, (i + 1) * 1000, 337.6, 1000))
        .collect::<Vec<_>>();
    assert_eq!(ramp_ftp_estimate(&samples), Some((253, 338)));
    samples[30].power.as_mut().unwrap().coverage_ms = 999;
    assert_eq!(ramp_ftp_estimate(&samples), None);
    samples.remove(30);
    assert_eq!(ramp_ftp_estimate(&samples), None);
}

#[test]
fn short_ride_uses_one_second_buckets_with_weighted_means_and_gaps() {
    let mut first = sample(1, 0, 500, 100.0, 500);
    first.heart_rate = Some(metric(120.0, 500, Quality::Measured));
    first.speed = Some(metric(4.0, 500, Quality::Measured));
    let mut second = sample(2, 500, 1_000, 200.0, 125);
    second.cadence = Some(metric(80.0, 500, Quality::Measured));
    second.speed = Some(metric(6.0, 500, Quality::Estimated));
    let zero = sample(3, 2_000, 2_500, 0.0, 500);

    let ride = series(&[first, second, zero], 2_500, &[], None).unwrap();
    assert_eq!(ride.bucket_ms, 1_000);
    assert_eq!(
        ride.power,
        [
            Some(Bucket {
                mean: 120.0,
                coverage_ms: 625,
                estimated: false,
            }),
            None,
            Some(Bucket {
                mean: 0.0,
                coverage_ms: 500,
                estimated: false,
            }),
        ]
    );
    assert_eq!(ride.heart_rate[0].unwrap().mean, 120.0);
    assert_eq!(ride.cadence[0].unwrap().mean, 80.0);
    assert_eq!(
        ride.speed,
        [
            Some(Bucket {
                mean: 5.0,
                coverage_ms: 1_000,
                estimated: true,
            }),
            None,
            None,
        ]
    );
}

#[test]
fn timer_pauses_use_elapsed_time_and_include_a_pause_at_the_end() {
    use RecordingEventKind::{Gap, Paused, Resumed, Started};

    let ride = series(
        &[],
        4_000,
        &[
            (0, Started),
            (500, Paused),
            (800, Gap),
            (1_500, Resumed),
            (3_000, Paused),
        ],
        None,
    )
    .unwrap();
    assert_eq!(ride.pause_spans, [(500, 1_500), (3_000, 4_000)]);
    assert_eq!(ride.power, [None; 4]);
}

#[test]
fn fragments_crossing_bucket_boundaries_keep_their_total_coverage() {
    let ride = series(&[sample(1, 750, 1_750, 100.0, 301)], 2_000, &[], None).unwrap();
    assert_eq!(
        ride.power,
        [
            Some(Bucket {
                mean: 100.0,
                coverage_ms: 75,
                estimated: false,
            }),
            Some(Bucket {
                mean: 100.0,
                coverage_ms: 226,
                estimated: false,
            }),
        ]
    );
}

#[test]
fn rounds_default_width_up_and_accepts_an_exact_width_override() {
    let ride = series(&[], 600_001, &[], None).unwrap();
    assert_eq!(ride.bucket_ms, 2_000);
    assert_eq!(ride.power.len(), 301);

    let ride = series(
        &[sample(1, 1_000, 2_000, 150.0, 1_000)],
        2_500,
        &[],
        Some(1_500),
    )
    .unwrap();
    assert_eq!(ride.bucket_ms, 1_500);
    assert_eq!(ride.power.len(), 2);
    assert_eq!(ride.power[0].unwrap().coverage_ms, 500);
    assert_eq!(ride.power[1].unwrap().coverage_ms, 500);

    for width in [0, 1] {
        assert_eq!(
            series(&[], 2_500, &[], Some(width)),
            Err(SeriesError::InvalidBucketWidth)
        );
    }
}

#[test]
fn compares_means_and_totals_in_selected_order_with_the_longer_ride_bucket_width() {
    let power_a = MetricSummary {
        mean: 0.0,
        coverage_ms: 300,
    };
    let power_b = MetricSummary {
        mean: 125.0,
        coverage_ms: 900,
    };
    let cadence = MetricSummary {
        mean: 90.0,
        coverage_ms: 400,
    };
    let heart_rate = MetricSummary {
        mean: 150.0,
        coverage_ms: 550,
    };
    let a = RideSummary {
        elapsed_ms: 600_001,
        active_ms: 8_000,
        metrics: [Some(power_a), None, Some(cadence), None],
        distance_m: Some(500.0),
    };
    let b = RideSummary {
        elapsed_ms: 5_000,
        active_ms: 3_000,
        metrics: [Some(power_b), Some(heart_rate), None, None],
        distance_m: Some(200.0),
    };

    let result = compare(a, b);
    assert_eq!(
        result.power,
        ComparisonValue {
            a: Some(power_a),
            b: Some(power_b),
            delta: Some(125.0)
        }
    );
    assert_eq!(
        result.heart_rate,
        ComparisonValue {
            a: None,
            b: Some(heart_rate),
            delta: None
        }
    );
    assert_eq!(
        result.cadence,
        ComparisonValue {
            a: Some(cadence),
            b: None,
            delta: None
        }
    );
    assert_eq!(
        result.speed,
        ComparisonValue {
            a: None,
            b: None,
            delta: None
        }
    );
    assert_eq!(
        result.active_ms,
        ComparisonValue {
            a: 8_000,
            b: 3_000,
            delta: -5_000
        }
    );
    assert_eq!(
        result.elapsed_ms,
        ComparisonValue {
            a: 600_001,
            b: 5_000,
            delta: -595_001
        }
    );
    assert_eq!(
        result.distance_m,
        ComparisonValue {
            a: Some(500.0),
            b: Some(200.0),
            delta: Some(-300.0)
        }
    );
    assert_eq!(result.bucket_ms, 2_000);
    assert_eq!(compare(b, a).bucket_ms, 2_000);

    let without_distance = compare(
        a,
        RideSummary {
            distance_m: None,
            ..b
        },
    );
    assert_eq!(
        without_distance.distance_m,
        ComparisonValue {
            a: Some(500.0),
            b: None,
            delta: None
        }
    );
}
