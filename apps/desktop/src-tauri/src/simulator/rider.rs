use std::time::Duration;
use training_core::ftms::targets::{ResistanceLimits, SimulationParameters, Target};

pub(super) const SAMPLE_PERIOD: Duration = Duration::from_millis(500);
const SAMPLE_SECONDS: f64 = 0.5;
const FTP_WATTS: f64 = 320.0;
const MAP_WATTS: f64 = 430.0;

pub(crate) struct Rider {
    seed: u32,
    seconds: f64,
    overload: f64,
    power_watts: f64,
    cadence_rpm: f64,
    distance_m: f64,
}

pub(crate) struct Sample {
    pub power_watts: u16,
    cadence_rpm: f64,
    speed_mps: f64,
    distance_m: u32,
}

impl Sample {
    pub fn bytes(self) -> Vec<u8> {
        let mut bytes = vec![0x54, 0]; // Instantaneous speed, cadence, total distance, power.
        bytes.extend_from_slice(&((self.speed_mps * 360.0).round() as u16).to_le_bytes());
        bytes.extend_from_slice(&((self.cadence_rpm * 2.0).round() as u16).to_le_bytes());
        bytes.extend_from_slice(&self.distance_m.to_le_bytes()[..3]);
        bytes.extend_from_slice(&self.power_watts.to_le_bytes());
        bytes
    }
}

impl Rider {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            seconds: 0.0,
            overload: 0.0,
            power_watts: 175.0,
            cadence_rpm: 90.0,
            distance_m: 0.0,
        }
    }

    pub fn tick(&mut self, target: Option<Target>, resistance: ResistanceLimits) -> Sample {
        self.seconds += SAMPLE_SECONDS;
        // Accumulate fatigue across ramp steps. At MAP the budget lasts 30 seconds.
        let overloaded = match target {
            Some(Target::Power(watts)) if f64::from(watts) > FTP_WATTS => {
                let intensity = ((f64::from(watts) - FTP_WATTS) / (MAP_WATTS - FTP_WATTS)).min(1.0);
                self.overload = (self.overload + SAMPLE_SECONDS * intensity.powi(4)).min(30.0);
                self.overload >= 30.0
            }
            _ => {
                self.overload = (self.overload - SAMPLE_SECONDS).max(0.0);
                false
            }
        };
        let cadence = if overloaded {
            50.0
        } else {
            90.0 + 3.0 * (self.seconds / 13.0).sin()
                + (self.power_watts - 175.0).clamp(-100.0, 140.0) * 0.02
        };
        self.cadence_rpm += (cadence - self.cadence_rpm) * 0.45;
        let speed_mps = self.cadence_rpm * 0.075;
        let watts = match target {
            Some(Target::Power(watts)) if overloaded => (f64::from(watts) * 0.72).min(FTP_WATTS),
            Some(Target::Power(watts)) => f64::from(watts),
            Some(Target::Resistance(level)) => {
                let fraction = f64::from(level - resistance.minimum_tenths)
                    / f64::from(resistance.maximum_tenths - resistance.minimum_tenths);
                (70.0 + 350.0 * fraction) * self.cadence_rpm / 90.0
            }
            Some(Target::Inclination(grade)) => {
                grade_power(SimulationParameters::for_grade(grade * 10), speed_mps)
            }
            Some(Target::Simulation(parameters)) => grade_power(parameters, speed_mps),
            None => 175.0 + 16.0 * (self.seconds / 17.0).sin() + 4.0 * (self.seconds / 7.0).sin(),
        };
        self.power_watts += (watts - self.power_watts) * 0.45;
        self.distance_m += speed_mps * SAMPLE_SECONDS;
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let noise = (f64::from(self.seed) / f64::from(u32::MAX) - 0.5) * 0.05;
        Sample {
            power_watts: (self.power_watts * (1.0 + noise)).round() as u16,
            cadence_rpm: self.cadence_rpm,
            speed_mps,
            distance_m: self.distance_m as u32,
        }
    }
}

fn grade_power(parameters: SimulationParameters, speed_mps: f64) -> f64 {
    let grade = f64::from(parameters.grade_hundredths_percent) / 10_000.0;
    let rolling = f64::from(parameters.rolling_coefficient_ten_thousandths) / 10_000.0;
    let wind = f64::from(parameters.wind_coefficient_hundredths) / 100.0;
    let force = 80.0 * 9.81 * (grade + rolling) + wind * speed_mps.powi(2);
    (force * speed_mps).max(0.0)
}

pub(super) fn next_heart_rate(bpm: f64, watts: u16) -> f64 {
    let effort = (f64::from(watts) / MAP_WATTS).min(1.0);
    let target = 110.0 + 70.0 * effort;
    bpm + (target - bpm) * 0.02
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_io::simulator::CAPABILITIES;
    use training_core::ftms::{NotificationLayout, decode_indoor_bike_with_layout};

    #[test]
    fn erg_converges_to_200_watts_in_three_seconds() {
        let resistance = CAPABILITIES.resistance_limits.unwrap();
        let mut rider = Rider::new(1);
        let first = rider.tick(Some(Target::Power(200)), resistance);
        assert!((175..195).contains(&first.power_watts));
        for _ in 0..5 {
            rider.tick(Some(Target::Power(200)), resistance);
        }
        for _ in 0..10 {
            let sample = rider.tick(Some(Target::Power(200)), resistance);
            assert!((195..=205).contains(&sample.power_watts));
        }
    }

    #[test]
    fn holds_321_watts_for_five_minutes_and_fails_at_450_within_a_minute() {
        let resistance = CAPABILITIES.resistance_limits.unwrap();
        let mut rider = Rider::new(1);
        for tick in 1..=600 {
            let sample = rider.tick(Some(Target::Power(321)), resistance);
            if tick >= 10 {
                assert!((311..=331).contains(&sample.power_watts));
                assert!(sample.cadence_rpm >= 85.0);
            }
        }
        let mut rider = Rider::new(1);
        assert!((1..=120).any(|_| {
            let sample = rider.tick(Some(Target::Power(450)), resistance);
            sample.cadence_rpm < 60.0 && sample.power_watts < 360
        }));
    }

    #[test]
    fn grade_load_rises_monotonically() {
        let resistance = CAPABILITIES.resistance_limits.unwrap();
        let [downhill, flat, uphill] = [-300, 0, 300].map(|grade| {
            let mut rider = Rider::new(1);
            let target = Some(Target::Simulation(SimulationParameters::for_grade(grade)));
            for _ in 0..10 {
                rider.tick(target, resistance);
            }
            rider.tick(target, resistance).power_watts
        });
        assert!(downhill < flat && flat < uphill);
        assert!((150..=200).contains(&flat));
        assert!(uphill - flat > 100);
    }

    #[test]
    fn high_resistance_requires_more_power() {
        let resistance = CAPABILITIES.resistance_limits.unwrap();
        let [low, medium, high] = [10, 105, 200].map(|level| {
            let mut rider = Rider::new(1);
            let target = Some(Target::Resistance(level));
            for _ in 0..10 {
                rider.tick(target, resistance);
            }
            rider.tick(target, resistance).power_watts
        });
        assert!(low < 85 && (225..=265).contains(&medium) && high > 400);
    }

    #[test]
    fn ramp_overload_sustains_low_cadence_and_power_after_twenty_to_forty_seconds() {
        let resistance = CAPABILITIES.resistance_limits.unwrap();
        let mut rider = Rider::new(1);
        for _ in 0..120 {
            let sample = rider.tick(Some(Target::Power(320)), resistance);
            assert!(sample.cadence_rpm >= 85.0);
        }
        let mut first_low = None;
        for step in 1..=100 {
            let target = if step <= 20 { 390 } else { 430 };
            let sample = rider.tick(Some(Target::Power(target)), resistance);
            if sample.cadence_rpm < 60.0 {
                first_low.get_or_insert(step);
                assert!(sample.power_watts < 344);
            } else {
                assert!(first_low.is_none());
            }
        }
        assert!((40..=80).contains(&first_low.unwrap()));
        assert!(100 - first_low.unwrap() >= 20);
    }

    #[test]
    fn seed_reproduces_changing_packets_and_distance_tracks_speed() {
        let packets = |seed| {
            let mut rider = Rider::new(seed);
            (0..240)
                .map(|_| {
                    rider
                        .tick(None, CAPABILITIES.resistance_limits.unwrap())
                        .bytes()
                })
                .collect::<Vec<_>>()
        };
        let first = packets(1);
        assert_eq!(first, packets(1));
        assert_ne!(first, packets(2));
        let samples: Vec<_> = first
            .iter()
            .map(|bytes| {
                decode_indoor_bike_with_layout(bytes, NotificationLayout::Standard).unwrap()
            })
            .collect();
        for pair in samples.windows(2) {
            let sample = pair[1];
            assert!((150..=200).contains(&sample.power_watts.unwrap()));
            let cadence = sample.cadence_rpm.unwrap();
            let speed = sample.speed_mps.unwrap();
            assert!((85.0..=95.0).contains(&cadence));
            assert!((speed - cadence * 0.075).abs() < 0.03);
            let traveled = sample.distance_m.unwrap() - pair[0].distance_m.unwrap();
            assert!((f64::from(traveled) - speed * 0.5).abs() < 1.0);
        }
        assert_ne!(samples[0].power_watts, samples[1].power_watts);
    }

    #[test]
    fn heart_rate_rises_and_falls_over_tens_of_seconds() {
        let mut bpm = next_heart_rate(110.0, 430);
        assert!(bpm < 113.0);
        for _ in 1..60 {
            bpm = next_heart_rate(bpm, 430);
        }
        assert!((155.0..165.0).contains(&bpm));
        for _ in 0..60 {
            bpm = next_heart_rate(bpm, 430);
        }
        assert!((172.0..180.0).contains(&bpm));
        for _ in 0..120 {
            bpm = next_heart_rate(bpm, 0);
        }
        assert!((110.0..118.0).contains(&bpm));
    }
}
