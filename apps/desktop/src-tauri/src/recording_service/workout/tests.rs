use super::super::control::dispatch_tests::Rig;
use super::*;
use crate::test_support::{service, watts_step};
use crate::workout_context::{ContextMode, TrainerBinding};
use training_core::ftms::targets::Target as ControlTarget;

fn prepared(activity: &str, execution: &str, mode: ContextMode) -> PreparedContext {
    let nodes = ["first", "second"]
        .into_iter()
        .map(|id| NodeDraft::Step(watts_step(id, 150)))
        .collect();
    prepared_nodes(activity, execution, mode, nodes)
}

fn prepared_nodes(
    activity: &str,
    execution: &str,
    mode: ContextMode,
    nodes: Vec<NodeDraft>,
) -> PreparedContext {
    let plan = Workout::validate(WorkoutDraft {
        header: Header {
            version: 1,
            id: "original-owner-r1".into(),
            name: "Original owner sample".into(),
            sport: Sport::Cycling,
        },
        nodes,
    })
    .unwrap()
    .resolve(
        AthleteSettings::validate(crate::test_support::athlete(None)).unwrap(),
        0,
        vec![],
    )
    .unwrap();
    PreparedContext::new(activity.into(), execution.into(), plan, mode).unwrap()
}

async fn wait(
    service: &RecordingService,
    predicate: impl Fn(&RecordingStatus) -> bool,
) -> RecordingStatus {
    crate::test_support::eventually(|| {
        let status = service.status();
        predicate(&status).then_some(status)
    })
    .await
}

fn erg(rig: &Rig) -> PreparedContext {
    prepared(
        "ride",
        "execution",
        ContextMode::Erg {
            trainer: TrainerBinding {
                device_id: "synthetic-trainer".into(),
                generation: 1,
                capabilities: rig
                    .service
                    .control_snapshot()
                    .unwrap()
                    .capabilities
                    .unwrap(),
            },
            accepted_preview: None,
        },
    )
}

mod execution;
mod faults;
mod preparation;
mod reconnect;
