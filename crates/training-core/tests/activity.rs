use training_core::activity::{ActivitySample, ActivitySummary, MetricValue, Quality, summarize};

fn sample(sequence: u64, value: Option<f64>, coverage_ms: u64) -> ActivitySample {
    ActivitySample {
        sequence,
        start_ms: (sequence - 1) * 1_000,
        end_ms: sequence * 1_000,
        power: value.map(|value| MetricValue {
            value,
            coverage_ms,
            source_id: "trainer".into(),
            quality: Quality::Measured,
        }),
        heart_rate: None,
        cadence: None,
        speed: None,
        trainer_speed: None,
        distance: None,
    }
}

#[test]
fn coverage_weighted_means_preserve_zero_and_missing() {
    let summary = summarize(&[
        sample(1, Some(100.0), 1_000),
        sample(2, Some(200.0), 250),
        sample(3, None, 0),
    ])
    .unwrap();
    assert_eq!(summary[0].unwrap().mean, 120.0);
    assert_eq!(summary[0].unwrap().coverage_ms, 1_250);
    assert!(summary[1].is_none());
    assert_eq!(
        summarize(&[sample(1, Some(0.0), 1_000), sample(2, Some(200.0), 1_000)]).unwrap()[0]
            .unwrap()
            .mean,
        100.0
    );
}

#[test]
fn saved_summary_calculates_work_from_power_coverage() {
    let metric = |source: &str, value, coverage_ms| {
        Some(MetricValue {
            value,
            coverage_ms,
            source_id: source.into(),
            quality: Quality::Measured,
        })
    };
    let mut first = sample(1, Some(100.0), 1_000);
    first.heart_rate = metric("strap", 120.0, 500);
    first.cadence = metric("trainer", 80.0, 250);
    let mut later = sample(3, Some(200.0), 250);
    later.heart_rate = metric("strap", 160.0, 300);
    later.cadence = metric("trainer", 100.0, 750);
    let summary = ActivitySummary::from_samples(&[first, later]).unwrap();
    assert_eq!(
        summary.metrics.map(|metric| metric.map(|m| m.mean)),
        [Some(120.0), Some(135.0), Some(95.0), None]
    );
    assert_eq!(summary.work_kj(), Some(0.15));

    let zero = ActivitySummary::from_samples(&[sample(1, Some(0.0), 250)]).unwrap();
    assert_eq!(zero.work_kj(), Some(0.0));
    let empty = ActivitySummary::from_samples(&[sample(1, None, 0)]).unwrap();
    assert_eq!(empty.metrics, [None; 4]);
    assert_eq!(empty.work_kj(), None);
}

#[test]
fn invalid_coverage_nonfinite_and_overlapping_samples_are_rejected() {
    for s in [
        sample(1, Some(f64::NAN), 1_000),
        sample(1, Some(10.0), 0),
        sample(1, Some(10.0), 1_001),
    ] {
        assert!(s.validate().is_err());
    }
    assert!(summarize(&[sample(1, Some(10.0), 100), sample(1, None, 0)]).is_err());
}
