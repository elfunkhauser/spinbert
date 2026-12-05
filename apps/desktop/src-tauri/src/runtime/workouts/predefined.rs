//! Spinbert's built-in catalog. Give any changed definition a new workout ID.
use super::{AppError, BUILT_IN_WORKOUT_PREFIX, WorkoutType};
use std::sync::LazyLock;
use training_core::workout::{
    Band, DOCUMENT_VERSION, EndCondition, Header, NodeDraft, PowerEndpoints, PowerTarget,
    Prescription, Sport, Step, Target, ValidationError, Workout, WorkoutDraft,
};
use training_desktop::storage::workouts::{
    RAMP_TEST_ID, TEST_COOLDOWN_SECONDS, TWENTY_MINUTE_TEST_ID,
};

pub(in crate::runtime) struct Entry {
    pub(super) workout_type: WorkoutType,
    pub(in crate::runtime) supports_heart_rate: bool,
    pub(in crate::runtime) document: Workout,
}

const MAX_RAMP_WATTS: u32 = 2000;

static CATALOG: LazyLock<Result<Vec<Entry>, ValidationError>> = LazyLock::new(|| {
    let standard = |workout_type, supports_heart_rate, id, name, notes, intervals| {
        workout(
            (workout_type, supports_heart_rate),
            &format!("{BUILT_IN_WORKOUT_PREFIX}{id}"),
            name,
            notes,
            ramp("warm-up", "Warm-up", 600, 50, 75),
            intervals,
            ramp("cool-down", "Cool-down", 300, 60, 45),
        )
    };
    [
        standard(
            WorkoutType::Vo2max,
            false,
            "norwegian-4x4-v2",
            "Norwegian 4×4",
            "Aim for 90–95% of maximum heart rate late in each effort. Adjust watts to finish all four.",
            sets(4, 180, 55, |set| {
                vec![steady(format!("work-{set}"), "Hard effort", 240, 106, 110)]
            }),
        ),
        standard(
            WorkoutType::Vo2max,
            false,
            "ronnestad-30-15-v2",
            "30/15 (Rønnestad)",
            "Keep the hard efforts consistent. Spin easily during the short recoveries.",
            sets(3, 180, 60, |set| {
                vec![repeat(
                    format!("set-{set}"),
                    12,
                    vec![
                        steady(format!("on-{set}"), "Hard effort", 30, 120, 120),
                        steady(format!("off-{set}"), "Easy spin", 15, 60, 60),
                    ],
                ), steady(format!("last-{set}"), "Hard effort", 30, 120, 120)]
            }),
        ),
        standard(
            WorkoutType::Threshold,
            true,
            "threshold-2x20-v1",
            "Threshold 2×20",
            "Pace both efforts evenly near FTP.",
            sets(2, 300, 55, |set| {
                vec![steady(format!("work-{set}"), "Threshold", 1200, 95, 100)]
            }),
        ),
        standard(
            WorkoutType::SweetSpot,
            true,
            "sweet-spot-3x12-v1",
            "Sweet Spot 3×12",
            "Settle into steady power below threshold.",
            sets(3, 300, 55, |set| {
                vec![steady(format!("work-{set}"), "Sweet spot", 720, 88, 93)]
            }),
        ),
        standard(
            WorkoutType::Threshold,
            false,
            "over-unders-v1",
            "Over-Unders",
            "Alternate just below and above FTP. Keep pedaling through the transitions.",
            sets(3, 300, 55, |set| {
                vec![repeat(
                    format!("set-{set}"),
                    4,
                    vec![
                        steady(format!("under-{set}"), "Under", 120, 95, 95),
                        steady(format!("over-{set}"), "Over", 60, 105, 105),
                    ],
                )]
            }),
        ),
        standard(
            WorkoutType::Endurance,
            true,
            "tempo-2x30-v1",
            "Tempo 2×30",
            "Hold an even tempo through both sustained efforts.",
            sets(2, 300, 60, |set| {
                vec![steady(format!("work-{set}"), "Tempo", 1800, 80, 85)]
            }),
        ),
        endurance("endurance-z2-60-v1", "Endurance Z2 60", 3000),
        endurance("endurance-z2-90-v1", "Endurance Z2 90", 4800),
        ramp_test(MAX_RAMP_WATTS),
        twenty_minute_test(),
    ]
    .into_iter()
    .collect()
});

pub(super) fn catalog() -> Result<&'static [Entry], AppError> {
    CATALOG.as_deref().map_err(|_| AppError::internal())
}

pub(in crate::runtime) fn ramp_test(cap: u32) -> Result<Entry, ValidationError> {
    let cap = cap.min(MAX_RAMP_WATTS);
    let id = if cap == MAX_RAMP_WATTS {
        RAMP_TEST_ID.to_owned()
    } else {
        format!("{RAMP_TEST_ID}-{}", cap / 20 * 20)
    };
    let watts = |id, label, seconds, watts| {
        steady_step(
            id,
            label,
            seconds,
            PowerTarget::Watts(Band {
                lower: watts,
                upper: watts,
            }),
        )
    };
    workout(
        (WorkoutType::Test, false),
        &id,
        "Ramp test",
        "Stay seated and follow the watts. In guidance mode, change gears or resistance yourself. A power source is required for an FTP estimate. Choose Finish ramp at exhaustion.",
        watts("warm-up".into(), "Warm-up", 300, 100),
        (100..=cap)
            .step_by(20)
            .map(|target| NodeDraft::Step(watts(format!("ramp-{target}"), "Test step", 60, target)))
            .collect(),
        watts("cool-down".into(), "Cool-down", 300, 80),
    )
}

fn twenty_minute_test() -> Result<Entry, ValidationError> {
    let open = |id, label, seconds| {
        step(
            id,
            label,
            Prescription::Constant {
                end: EndCondition::TimeMs(seconds * 1000),
                target: Target::Open,
            },
        )
    };
    workout(
        (WorkoutType::Test, false),
        TWENTY_MINUTE_TEST_ID,
        "20-minute test",
        "Use resistance or slope and change gears to pace yourself. Warm up easily, then build your effort three times. Record power continuously during the 20-minute effort.",
        open("warm-up", "Warm up easily", 840),
        vec![
            repeat(
                "builds",
                3,
                vec![
                    NodeDraft::Step(open("build", "Build effort progressively", 60)),
                    NodeDraft::Step(open("recover", "Spin easily", 60)),
                ],
            ),
            NodeDraft::Step(open("all-out", "Ride all out for five minutes", 300)),
            NodeDraft::Step(open("easy", "Recover at an easy pace", 600)),
            NodeDraft::Step(open("test-block", "Hold your highest even power", 1200)),
        ],
        open("cool-down", "Cool down easily", TEST_COOLDOWN_SECONDS),
    )
}

fn endurance(id: &str, name: &str, steady_seconds: u64) -> Result<Entry, ValidationError> {
    workout(
        (WorkoutType::Endurance, true),
        &format!("{BUILT_IN_WORKOUT_PREFIX}{id}"),
        name,
        "Ride at a steady endurance pace after the warm-up.",
        ramp("warm-up", "Warm-up", 300, 50, 65),
        vec![steady("endurance", "Endurance", steady_seconds, 65, 70)],
        ramp("cool-down", "Cool-down", 300, 60, 45),
    )
}

fn workout(
    (workout_type, supports_heart_rate): (WorkoutType, bool),
    id: &str,
    name: &str,
    notes: &str,
    mut warm_up: Step,
    intervals: Vec<NodeDraft>,
    cool_down: Step,
) -> Result<Entry, ValidationError> {
    warm_up.notes = notes.into();
    Workout::validate(WorkoutDraft {
        header: Header {
            version: DOCUMENT_VERSION,
            id: id.into(),
            name: name.into(),
            sport: Sport::Cycling,
        },
        nodes: [NodeDraft::Step(warm_up)]
            .into_iter()
            .chain(intervals)
            .chain([NodeDraft::Step(cool_down)])
            .collect(),
    })
    .map(|document| Entry {
        workout_type,
        supports_heart_rate,
        document,
    })
}

fn sets(
    count: u32,
    recovery_seconds: u64,
    recovery_ftp: u32,
    effort: impl Fn(u32) -> Vec<NodeDraft>,
) -> Vec<NodeDraft> {
    let mut nodes = effort(1);
    for set in 2..=count {
        nodes.push(steady(
            format!("recovery-{set}"),
            "Recovery",
            recovery_seconds,
            recovery_ftp,
            recovery_ftp,
        ));
        nodes.extend(effort(set));
    }
    nodes
}

fn repeat(id: impl Into<String>, count: u32, children: Vec<NodeDraft>) -> NodeDraft {
    NodeDraft::Repeat {
        id: id.into(),
        count,
        children,
    }
}

fn steady_step(id: impl Into<String>, label: &str, seconds: u64, target: PowerTarget) -> Step {
    step(
        id,
        label,
        Prescription::Constant {
            end: EndCondition::TimeMs(seconds * 1000),
            target: Target::Power(target),
        },
    )
}

fn steady(id: impl Into<String>, label: &str, seconds: u64, lower: u32, upper: u32) -> NodeDraft {
    NodeDraft::Step(steady_step(
        id,
        label,
        seconds,
        PowerTarget::FtpBasisPoints(Band {
            lower: lower * 100,
            upper: upper * 100,
        }),
    ))
}

fn ramp(id: &str, label: &str, seconds: u64, from: u32, to: u32) -> Step {
    step(
        id,
        label,
        Prescription::TimedPowerRamp {
            duration_ms: seconds * 1000,
            endpoints: PowerEndpoints::FtpBasisPoints {
                from: from * 100,
                to: to * 100,
            },
        },
    )
}

fn step(id: impl Into<String>, label: &str, prescription: Prescription) -> Step {
    Step {
        id: id.into(),
        label: label.into(),
        prescription,
        notes: String::new(),
        cadence_rpm: None,
        cues: vec![],
    }
}
