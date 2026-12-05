use super::control_history::{ControlProcedure, NativeWrite, ProcedureOrigin, ProcedureResult};
use super::{ActivityStore, Database, StoreError, unsigned, workout_contexts};
use crate::{trainer_command::TrainerCommand, workout_context::PreparedContext};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const CONTROL_EVENT_PAGE_SIZE: u32 = 50;

#[derive(Debug, Clone, Copy, Default, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlHistoryOffsets {
    pub events: u32,
    pub procedures: u32,
    pub workouts: u32,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalBaseline {
    pub device_id: String,
    pub generation: String,
    pub state: String,
    pub ready: bool,
    pub requested: Option<String>,
    pub acknowledged: Option<String>,
    pub pending: Option<String>,
    pub queued: Option<String>,
    pub stop_required: bool,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum HistoricalEventDetail {
    Request {
        device_id: String,
        generation: String,
        command: String,
    },
    Workout {
        execution_id: String,
        description: String,
    },
    Binding {
        execution_id: String,
        device_id: String,
        generation: String,
    },
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalEvent {
    pub sequence: String,
    pub elapsed_ms: String,
    pub detail: HistoricalEventDetail,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalReceipt {
    pub kind: String,
    pub received_utc_ms: String,
    pub observed_utc_ms: String,
    pub byte_length: String,
    pub prefix_hex: String,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalProcedure {
    pub device_id: String,
    pub generation: String,
    pub operation: String,
    pub command: String,
    pub origin: ProcedureOrigin,
    pub issued_utc_ms: String,
    pub before_recording: bool,
    pub activity_elapsed_ms: String,
    pub native_write: String,
    pub transport_observed_utc_ms: Option<String>,
    pub conclusion: String,
    pub concluded_utc_ms: Option<String>,
    pub receipt_tracking: bool,
    pub receipts: Vec<HistoricalReceipt>,
    pub omitted_receipts_at_least: Option<u32>,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalWorkoutRef {
    pub execution_id: String,
    pub name: String,
    pub prepared_utc_ms: String,
}
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ControlHistoryPage {
    pub baseline: Option<HistoricalBaseline>,
    pub events: Vec<HistoricalEvent>,
    pub procedures: Vec<HistoricalProcedure>,
    pub workouts: Vec<HistoricalWorkoutRef>,
}

fn utc(procedure: &ControlProcedure, at_ms: u64) -> Result<String, StoreError> {
    i64::try_from(
        i128::from(procedure.issued_utc_ms) + i128::from(at_ms)
            - i128::from(procedure.issued_at_ms),
    )
    .map(|n| n.to_string())
    .map_err(|_| StoreError::InvalidData)
}
fn procedure(value: ControlProcedure, start: i64) -> Result<HistoricalProcedure, StoreError> {
    let (native_write, transport) = match value.native_write {
        None => ("No transport result recorded", None),
        Some(NativeWrite::Unknown) => ("Native result unknown", None),
        Some(NativeWrite::NotSubmitted { observed_ms }) => ("Not submitted", observed_ms),
        Some(NativeWrite::Written { observed_ms, .. }) => {
            ("Bluetooth write completed", Some(observed_ms))
        }
        Some(NativeWrite::AttRejected { observed_ms, .. }) => {
            ("Bluetooth write rejected", Some(observed_ms))
        }
        Some(NativeWrite::Ambiguous { observed_ms, .. }) => {
            ("Bluetooth write uncertain", Some(observed_ms))
        }
    };
    let conclusion = match value.conclusion.map(|c| c.result) {
        None => "No recorded conclusion".into(),
        Some(ProcedureResult::Acknowledged) => "Trainer acknowledged".into(),
        Some(ProcedureResult::Rejected { code }) => {
            format!("Trainer rejected (FTMS result {code})")
        }
        Some(ProcedureResult::NotSubmitted) => "Not submitted".into(),
        Some(ProcedureResult::AttRejected) => "Bluetooth write rejected".into(),
        Some(ProcedureResult::Invalidated { reason }) => format!("Unconfirmed ({reason:?})"),
    };
    let receipts = value
        .receipts
        .iter()
        .map(|receipt| {
            Ok(HistoricalReceipt {
                kind: match receipt.kind {
                    super::control_history::ReceiptKind::Indication => "FTMS indication",
                    super::control_history::ReceiptKind::Status => "Machine status",
                }
                .into(),
                received_utc_ms: utc(&value, receipt.received_ms)?,
                observed_utc_ms: utc(&value, receipt.observed_ms)?,
                byte_length: receipt.byte_length.to_string(),
                prefix_hex: receipt
                    .bytes_prefix
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    Ok(HistoricalProcedure {
        command: value.command.description(),
        native_write: native_write.into(),
        transport_observed_utc_ms: transport.map(|t| utc(&value, t)).transpose()?,
        concluded_utc_ms: value
            .conclusion
            .map(|c| utc(&value, c.observed_ms))
            .transpose()?,
        conclusion,
        before_recording: value.issued_utc_ms < start,
        issued_utc_ms: value.issued_utc_ms.to_string(),
        activity_elapsed_ms: value.activity_elapsed_ms.to_string(),
        device_id: value.device_id,
        generation: value.generation,
        operation: value.operation,
        origin: value.origin,
        receipt_tracking: value.version >= 2,
        receipts,
        omitted_receipts_at_least: value.omitted_receipts_at_least,
    })
}
fn fact(fact: training_core::workout::ExecutionFact) -> Result<String, StoreError> {
    let index = |ordinal: usize| ordinal.checked_add(1).ok_or(StoreError::InvalidData);
    use training_core::workout::ExecutionFact::*;
    Ok(match fact {
        RampEnded {
            at_ms,
            ordinal,
            automatic,
        } => format!(
            "Ramp ended in interval {} at {at_ms} ms ({})",
            index(ordinal)?,
            if automatic { "detected" } else { "rider" }
        ),
        Started { at_ms } => format!("Workout started at {at_ms} ms"),
        Advanced {
            first_ordinal,
            last_ordinal,
            reason,
            active_start_ms,
            at_ms,
            observed_at_ms,
            missed_cues,
            covered_mm,
            calculated,
        } => format!(
            "Completed intervals {}–{} ({reason:?}); active start {active_start_ms} ms, boundary {at_ms} ms, observed {observed_at_ms} ms; covered {covered_mm} mm{}; {missed_cues} missed cues",
            index(first_ordinal)?,
            index(last_ordinal)?,
            if calculated {
                " (includes distance calculated from speed)"
            } else {
                ""
            }
        ),
        CueDue { ordinal, cue_index } => {
            format!(
                "Cue {} due in interval {}",
                index(cue_index)?,
                index(ordinal)?
            )
        }
        Paused { reason, at_ms } => format!("Workout paused ({reason:?}) at {at_ms} ms"),
        Resumed { at_ms } => format!("Workout resumed at {at_ms} ms"),
        OverrideStarted {
            ordinal,
            milliwatts,
        } => format!(
            "Manual override {} W in interval {}; expires at the next interval",
            f64::from(milliwatts) / 1000.0,
            index(ordinal)?
        ),
        OverrideEnded { ordinal } => {
            format!("Manual override ended in interval {}", index(ordinal)?)
        }
        Completed {
            at_ms,
            observed_at_ms,
        } => format!("Workout completed at {at_ms} ms; observed {observed_at_ms} ms"),
        Stopped { at_ms } => format!("Workout stopped at {at_ms} ms"),
    })
}

impl ActivityStore {
    pub async fn control_history(
        &self,
        activity_id: String,
        offsets: ControlHistoryOffsets,
    ) -> Result<ControlHistoryPage, StoreError> {
        self.run(move |db| db.control_history(&activity_id, offsets))
            .await
    }
    pub async fn saved_workout_plan(
        &self,
        activity_id: String,
        execution_id: String,
    ) -> Result<(PreparedContext, bool), StoreError> {
        self.run(move |db| db.saved_workout_plan(&activity_id, &execution_id))
            .await
    }
}
impl Database {
    pub(super) fn saved_workout_plan(
        &self,
        activity_id: &str,
        execution_id: &str,
    ) -> Result<(PreparedContext, bool), StoreError> {
        let context = workout_contexts::read_context(&self.connection, execution_id)?
            .ok_or(StoreError::InvalidData)?;
        if context.activity_id() != activity_id {
            return Err(StoreError::InvalidData);
        }
        let started = workout_contexts::started(&self.connection, activity_id, execution_id, None)?;
        Ok((context, started))
    }
    pub(super) fn control_history(
        &self,
        id: &str,
        offsets: ControlHistoryOffsets,
    ) -> Result<ControlHistoryPage, StoreError> {
        let start:i64=self.connection.query_row("SELECT start_utc_ms FROM activities WHERE id=?1 AND state IN ('completed','interrupted')",[id],|r|r.get(0)).optional()?.ok_or(StoreError::InvalidData)?;
        let baseline:Option<(u64,String)>=self.connection.query_row("SELECT elapsed_ms,payload FROM activity_events WHERE activity_id=?1 AND sequence=2 AND json_extract(payload,'$.kind')='trainer_baseline'",[id],|r|Ok((unsigned(r,0)?,r.get(1)?))).optional()?;
        let baseline = baseline
            .map(|(elapsed, json)| {
                if elapsed != 0 {
                    return Err(StoreError::InvalidData);
                }
                let value = serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
                let doc = crate::storage::events::trainer_baseline_events::decode(&value)
                    .ok_or(StoreError::InvalidData)?;
                let state = match doc.state {
                    training_core::ftms::procedure::State::Disconnected => "Disconnected".into(),
                    training_core::ftms::procedure::State::Unowned => "Unowned".into(),
                    training_core::ftms::procedure::State::Owned => "Owned".into(),
                    training_core::ftms::procedure::State::Uncertain(reason) => {
                        format!("Uncertain ({reason:?})")
                    }
                };
                Ok(HistoricalBaseline {
                    device_id: doc.device_id,
                    generation: doc.generation,
                    state,
                    ready: doc.ready,
                    requested: doc.requested.map(TrainerCommand::description),
                    acknowledged: doc.acknowledged.map(TrainerCommand::description),
                    pending: doc.pending.map(|p| {
                        format!("{} · operation {}", p.command.description(), p.operation)
                    }),
                    queued: doc.queued.map(TrainerCommand::description),
                    stop_required: doc.stop_required,
                })
            })
            .transpose()?;
        let mut query=self.connection.prepare("SELECT sequence,elapsed_ms,payload FROM activity_events WHERE activity_id=?1 AND json_extract(payload,'$.kind') IN ('trainer_request','workout','workout_binding') ORDER BY sequence LIMIT ?3 OFFSET ?2")?;
        let mut rows = query.query(params![id, offsets.events, CONTROL_EVENT_PAGE_SIZE])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let sequence = unsigned(row, 0)?;
            let elapsed = unsigned(row, 1)?;
            let json: String = row.get(2)?;
            if json.len() > 4096 {
                return Err(StoreError::InvalidData);
            }
            let value: serde_json::Value =
                serde_json::from_str(&json).map_err(|_| StoreError::InvalidData)?;
            let detail = match value["kind"].as_str() {
                Some("trainer_request") => {
                    let d = crate::storage::events::trainer_request_events::decode(&value)
                        .ok_or(StoreError::InvalidData)?;
                    HistoricalEventDetail::Request {
                        device_id: d.device_id,
                        generation: d.generation,
                        command: d.command.description(),
                    }
                }
                Some("workout") => {
                    let (execution_id, value) =
                        crate::storage::events::workout_events::decode(&value)
                            .ok_or(StoreError::InvalidData)?;
                    HistoricalEventDetail::Workout {
                        execution_id,
                        description: fact(value)?,
                    }
                }
                Some("workout_binding") => {
                    let b = crate::storage::events::workout_binding_events::decode(&value)
                        .ok_or(StoreError::InvalidData)?;
                    HistoricalEventDetail::Binding {
                        execution_id: b.execution_id().into(),
                        device_id: b.device_id().into(),
                        generation: b.generation().to_string(),
                    }
                }
                _ => return Err(StoreError::InvalidData),
            };
            events.push(HistoricalEvent {
                sequence: sequence.to_string(),
                elapsed_ms: elapsed.to_string(),
                detail,
            });
        }
        let procedures = self
            .control_procedures(id, offsets.procedures)?
            .into_iter()
            .map(|value| procedure(value, start))
            .collect::<Result<Vec<_>, _>>()?;
        let mut query = self.connection.prepare(
            "SELECT execution_id,workout_id,prepared_utc_ms,document FROM workout_contexts WHERE activity_id=?1 ORDER BY sequence LIMIT ?3 OFFSET ?2",
        )?;
        let mut rows = query.query(params![
            id,
            offsets.workouts,
            workout_contexts::WORKOUT_CONTEXT_PAGE_SIZE
        ])?;
        let mut workouts = Vec::new();
        while let Some(row) = rows.next()? {
            let context = workout_contexts::decode(
                row.get(0)?,
                id.to_owned(),
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
            )?;
            workouts.push(HistoricalWorkoutRef {
                execution_id: context.execution_id().into(),
                name: context.plan().workout().header().name.clone(),
                prepared_utc_ms: context.plan().prepared_at_utc_ms().to_string(),
            });
        }
        Ok(ControlHistoryPage {
            baseline,
            events,
            procedures,
            workouts,
        })
    }
}
#[cfg(test)]
mod tests;
