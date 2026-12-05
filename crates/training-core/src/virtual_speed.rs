//! Steady-state road speed, independent of trainer-reported speed.

/// Calculate virtual speed in metres per second from watts, rider kg and grade
/// as a fraction (0.05 is a 5% climb). Total mass includes a fixed 9 kg bike.
/// Uses Crr = 0.005, air density = 1.225 kg/m³, gravity = 9.81 m/s² and
/// CdA = 0.32 m², a representative road position assumption rounded from
/// Steve Gribble's calculator defaults: Cd 0.63 × frontal area 5.4788 ft²
/// (0.509 m²), https://www.gribble.org/cycling/power_v_speed.html
/// (defaults: https://www.gribble.org/cycling/js/power_v_speed.js).
/// This fixed approximation excludes wind, acceleration and drivetrain losses.
///
/// Zero/negative power returns zero even downhill (no coasting simulation).
/// Invalid/non-finite inputs return zero. Positive-power downhill solutions use
/// the forward equilibrium. Output is capped at 40 m/s (144 km/h).
pub fn speed_mps(power_watts: f64, rider_kg: f64, grade: f64) -> f64 {
    if !power_watts.is_finite()
        || !rider_kg.is_finite()
        || !grade.is_finite()
        || power_watts <= 0.0
        || rider_kg <= 0.0
    {
        return 0.0;
    }
    let theta = grade.atan();
    let resistance = (rider_kg + 9.0) * 9.81 * (0.005 * theta.cos() + theta.sin());
    if !resistance.is_finite() {
        return 0.0;
    }
    let mut lower = 0.0;
    let mut upper = 40.0;
    // For positive power there is exactly one positive crossing, also downhill:
    // the cubic starts below the requested power and eventually increases.
    for _ in 0..64 {
        let speed = (lower + upper) / 2.0;
        let required = speed * (resistance + 0.5 * 1.225 * 0.32 * speed * speed);
        if required < power_watts {
            lower = speed;
        } else {
            upper = speed;
        }
    }
    (lower + upper) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_road_speeds() {
        // Independently calculated cubic roots, m/s, rounded to 3 decimals.
        for (grade, expected) in [(0.0, 9.373), (0.05, 4.116), (-0.05, 15.909)] {
            assert!((speed_mps(200.0, 75.0, grade) - expected).abs() < 0.001);
        }
    }

    #[test]
    fn no_power_and_invalid_inputs_stop_and_extremes_remain_bounded() {
        for grade in [-0.05, 0.0, 0.05] {
            assert_eq!(speed_mps(0.0, 75.0, grade), 0.0);
            assert_eq!(speed_mps(-100.0, 75.0, grade), 0.0);
        }
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(speed_mps(invalid, 75.0, 0.0), 0.0);
            assert_eq!(speed_mps(200.0, invalid, 0.0), 0.0);
            assert_eq!(speed_mps(200.0, 75.0, invalid), 0.0);
        }
        assert_eq!(speed_mps(200.0, 0.0, 0.0), 0.0);
        assert_eq!(speed_mps(f64::MAX, 75.0, -1.0), 40.0);
        assert!(speed_mps(200.0, f64::MAX, -f64::MAX).is_finite());
    }
}
