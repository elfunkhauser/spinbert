use std::cmp::Reverse;
use training_core::ftms::{FtmsError, control::PowerRange, power_preview::PowerPreview};

#[test]
fn fractional_targets_preview_the_change_and_halfway_values_choose_the_upper_grid_point() {
    let range = PowerRange {
        minimum_watts: 50,
        maximum_watts: 600,
        increment_watts: 1,
    };
    assert_eq!(
        range.preview_milliwatts(180750).unwrap(),
        PowerPreview {
            requested_milliwatts: 180750,
            command_watts: 181,
            error_milliwatts: 250
        }
    );
    assert_eq!(range.preview_milliwatts(180500).unwrap().command_watts, 181);
    assert_eq!(range.preview_milliwatts(180499).unwrap().command_watts, 180);
    assert_eq!(
        range.preview_milliwatts(180000).unwrap().error_milliwatts,
        0
    );
}
#[test]
fn the_advertised_maximum_need_not_itself_be_on_the_command_grid() {
    let range = PowerRange {
        minimum_watts: 50,
        maximum_watts: 503,
        increment_watts: 5,
    };
    assert_eq!(
        range.preview_milliwatts(503000).unwrap(),
        PowerPreview {
            requested_milliwatts: 503000,
            command_watts: 500,
            error_milliwatts: -3000
        }
    );
    assert_eq!(
        range.preview_milliwatts(503001),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        range.preview_milliwatts(49999),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        range.ramp_error_bound_milliwatts(500000, 503000).unwrap(),
        3000
    );
}
#[test]
fn invalid_ranges_and_outside_targets_are_rejected_without_clamping() {
    for range in [
        PowerRange {
            minimum_watts: 200,
            maximum_watts: 100,
            increment_watts: 1,
        },
        PowerRange {
            minimum_watts: 0,
            maximum_watts: 100,
            increment_watts: 0,
        },
    ] {
        assert_eq!(
            range.preview_milliwatts(50000),
            Err(FtmsError::InvalidRange)
        );
        assert_eq!(
            range.ramp_error_bound_milliwatts(50000, 50000),
            Err(FtmsError::InvalidRange)
        );
    }
    let range = PowerRange {
        minimum_watts: 50,
        maximum_watts: 600,
        increment_watts: 1,
    };
    assert_eq!(
        range.preview_milliwatts(0),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        range.preview_milliwatts(u32::MAX),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        range.ramp_error_bound_milliwatts(100000, 601000),
        Err(FtmsError::InvalidControlValue)
    );
    assert_eq!(
        PowerRange {
            minimum_watts: 0,
            maximum_watts: 0,
            increment_watts: 1
        }
        .preview_milliwatts(0)
        .unwrap()
        .command_watts,
        0
    );
}
#[test]
fn ramp_error_includes_interior_rounding_but_does_not_inflate_a_short_or_constant_trajectory() {
    let range = PowerRange {
        minimum_watts: 0,
        maximum_watts: 100,
        increment_watts: 1,
    };
    assert_eq!(range.ramp_error_bound_milliwatts(1000, 2000).unwrap(), 500);
    assert_eq!(range.ramp_error_bound_milliwatts(2000, 1000).unwrap(), 500);
    assert_eq!(range.ramp_error_bound_milliwatts(1950, 1960).unwrap(), 50);
    assert_eq!(range.ramp_error_bound_milliwatts(2000, 2000).unwrap(), 0);
    let single = PowerRange {
        minimum_watts: 0,
        maximum_watts: 3,
        increment_watts: 10,
    };
    assert_eq!(single.ramp_error_bound_milliwatts(0, 3000).unwrap(), 3000);
}
#[test]
fn preview_and_ramp_bounds_match_an_independent_literal_grid_oracle_for_every_milliwatt() {
    for (range, commands, low, high) in [
        (
            PowerRange {
                minimum_watts: 0,
                maximum_watts: 10,
                increment_watts: 3,
            },
            vec![0, 3, 6, 9],
            0,
            10000,
        ),
        (
            PowerRange {
                minimum_watts: 2,
                maximum_watts: 17,
                increment_watts: 4,
            },
            vec![2, 6, 10, 14],
            2000,
            17000,
        ),
        (
            PowerRange {
                minimum_watts: -5,
                maximum_watts: 5,
                increment_watts: 2,
            },
            vec![-5, -3, -1, 1, 3, 5],
            0,
            5000,
        ),
    ] {
        let mut maximum = 0;
        for desired in low..=high {
            let expected = commands
                .iter()
                .copied()
                .min_by_key(|watts| {
                    (
                        (i64::from(*watts) * 1000 - i64::from(desired)).unsigned_abs(),
                        Reverse(*watts),
                    )
                })
                .unwrap();
            let actual = range.preview_milliwatts(desired).unwrap();
            assert_eq!(actual.command_watts, expected);
            maximum = maximum.max(actual.error_milliwatts.unsigned_abs());
        }
        assert_eq!(
            range.ramp_error_bound_milliwatts(low, high).unwrap(),
            maximum
        );
        assert_eq!(
            range.ramp_error_bound_milliwatts(high, low).unwrap(),
            maximum
        );
    }
}
