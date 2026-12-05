//! Bounded owner-local evidence. Only the existing ActivityStore writes SQLite.
use super::*;
use crate::storage::{
    ActivityStore, StoreError,
    control_history::{
        ControlProcedure, ControlReceipt, MAX_RECEIPT_BYTES, MAX_RECEIPTS, NativeWrite,
        ProcedureConclusion, ProcedureOrigin, ProcedureResult, ReceiptKind,
    },
};
use std::{collections::VecDeque, sync::Arc};
use training_core::ftms::control::ProcedureResult as FtmsResult;
use training_core::{capture::Capture, recording::RecordingState};

const LIMIT: usize = 64;
#[derive(Clone)]
struct Association {
    id: String,
    start_ms: u64,
    start_utc_ms: i64,
}
struct Observation {
    association: Option<(Association, u64)>,
    effect: Effect,
    device_id: String,
    origin: ProcedureOrigin,
    issued_at_ms: u64,
    native_write: Option<NativeWrite>,
    conclusion: Option<ProcedureConclusion>,
    receipts: Vec<ControlReceipt>,
    omitted_receipts_at_least: Option<u32>,
}
impl Observation {
    fn document(&self) -> Result<Option<ControlProcedure>, StoreError> {
        let Some((association, activity_elapsed_ms)) = &self.association else {
            return Ok(None);
        };
        let issued_utc_ms = i64::try_from(
            i128::from(association.start_utc_ms) + i128::from(self.issued_at_ms)
                - i128::from(association.start_ms),
        )
        .map_err(|_| StoreError::InvalidData)?;
        Ok(Some(ControlProcedure {
            version: 2,
            activity_id: association.id.clone(),
            device_id: self.device_id.clone(),
            generation: self.effect.generation.to_string(),
            operation: self.effect.operation.to_string(),
            command: self.effect.command.into(),
            origin: self.origin.clone(),
            issued_at_ms: self.issued_at_ms,
            issued_utc_ms,
            activity_elapsed_ms: *activity_elapsed_ms,
            native_write: self.native_write,
            conclusion: self.conclusion,
            receipts: self.receipts.clone(),
            omitted_receipts_at_least: self.omitted_receipts_at_least,
        }))
    }
}
struct Pending {
    document: ControlProcedure,
    since_ms: u64,
}
struct Saving {
    document: ControlProcedure,
    task: tokio::task::JoinHandle<Result<(), StoreError>>,
}
#[derive(Default)]
pub(in crate::recording_service) struct History {
    association: Option<Association>,
    staged: Option<(Association, u64)>,
    fault: bool,
    current: Option<Observation>,
    queued: VecDeque<Pending>,
    saving: Option<Saving>,
    failure: Option<StoreError>,
    last_attempt_ms: Option<u64>,
}
impl History {
    pub(in crate::recording_service) fn associate(
        &mut self,
        capture: &Capture,
        start_utc_ms: Option<i64>,
    ) {
        let snapshot = capture.recording().snapshot();
        let Some(id) = snapshot.activity_id.filter(|_| {
            matches!(
                snapshot.state,
                RecordingState::Recording | RecordingState::Paused | RecordingState::Finishing
            )
        }) else {
            self.association = None;
            return;
        };
        if self.association.as_ref().is_some_and(|a| a.id == id) {
            return;
        }
        self.association = start_utc_ms.map(|utc| Association {
            id,
            start_ms: capture.start_ms(),
            start_utc_ms: utc,
        });
        if let Some(record) = self
            .current
            .as_mut()
            .filter(|record| record.association.is_none() && record.conclusion.is_none())
        {
            record.association = self.association.clone().map(|association| (association, 0));
            self.retain(capture.start_ms());
        }
    }
    pub(in crate::recording_service) fn stage(&mut self, now_ms: u64) {
        self.staged = self.association.clone().map(|a| {
            let elapsed = now_ms.saturating_sub(a.start_ms);
            (a, elapsed)
        });
    }
    pub(in crate::recording_service) fn issued(
        &mut self,
        effect: Effect,
        device: &str,
        origin: ProcedureOrigin,
        now_ms: u64,
    ) -> bool {
        let association = self.staged.take().or_else(|| {
            self.association.clone().map(|association| {
                let elapsed = now_ms.saturating_sub(association.start_ms);
                (association, elapsed)
            })
        });
        self.current = Some(Observation {
            association,
            effect,
            device_id: device.into(),
            origin,
            issued_at_ms: now_ms,
            native_write: None,
            conclusion: None,
            receipts: vec![],
            omitted_receipts_at_least: None,
        });
        self.retain(now_ms);
        !self.fault
    }
    pub(in crate::recording_service) fn receipt(
        &mut self,
        effect: Option<Effect>,
        kind: ReceiptKind,
        received_ms: u64,
        observed_ms: u64,
        bytes: &[u8],
    ) {
        let (Some(effect), Some(record)) = (effect, &mut self.current) else {
            return;
        };
        if record.effect.generation != effect.generation
            || record.effect.operation != effect.operation
            || record.conclusion.is_some()
        {
            return;
        }
        if record.receipts.len() < MAX_RECEIPTS {
            record.receipts.push(ControlReceipt {
                kind,
                received_ms,
                observed_ms,
                byte_length: bytes.len() as u64,
                bytes_prefix: bytes.iter().take(MAX_RECEIPT_BYTES).copied().collect(),
            });
        } else {
            record.omitted_receipts_at_least = Some(
                record
                    .omitted_receipts_at_least
                    .unwrap_or(0)
                    .saturating_add(1),
            );
        }
        self.retain(observed_ms);
    }
    pub(in crate::recording_service) fn write(
        &mut self,
        effect: Effect,
        observation: WriteObservation,
    ) {
        let Some(record) = &mut self.current else {
            return;
        };
        if record.effect.generation != effect.generation
            || record.effect.operation != effect.operation
        {
            return;
        }
        let observed_ms = match observation {
            WriteObservation::Observed { observed_ms, .. } => observed_ms,
            _ => record.issued_at_ms,
        };
        match NativeWrite::try_from(observation) {
            Ok(value) => record.native_write = Some(value),
            Err(_) => self.fault = true,
        }
        self.retain(observed_ms);
    }
    pub(in crate::recording_service) fn conclude(&mut self, outcome: Outcome, now_ms: u64) {
        let Some(record) = &mut self.current else {
            return;
        };
        if record.conclusion.is_some() {
            return;
        }
        let result = match outcome {
            Outcome::Ignored | Outcome::Pending => return,
            Outcome::Acknowledged(command) if command == record.effect.command => {
                ProcedureResult::Acknowledged
            }
            Outcome::Rejected { command, result } if command == record.effect.command => {
                ProcedureResult::Rejected {
                    code: match result {
                        FtmsResult::UnsupportedOpcode => 2,
                        FtmsResult::InvalidParameter => 3,
                        FtmsResult::Failed => 4,
                        FtmsResult::ControlNotPermitted => 5,
                        FtmsResult::Success => {
                            self.fault = true;
                            return;
                        }
                    },
                }
            }
            Outcome::NotSubmitted(command) if command == record.effect.command => {
                ProcedureResult::NotSubmitted
            }
            Outcome::AttRejected(command) if command == record.effect.command => {
                ProcedureResult::AttRejected
            }
            Outcome::Invalidated(reason) => ProcedureResult::Invalidated { reason },
            _ => {
                self.fault = true;
                return;
            }
        };
        record.conclusion = Some(ProcedureConclusion {
            observed_ms: now_ms,
            result,
        });
        self.retain(now_ms);
    }
    fn retain(&mut self, now_ms: u64) {
        let record = match self.current.as_ref().map(Observation::document) {
            Some(Ok(Some(record))) => record,
            Some(Err(_)) => {
                self.fault = true;
                return;
            }
            _ => return,
        };
        if let Some(previous) = self.queued.back_mut().filter(|r| {
            r.document.activity_id == record.activity_id
                && r.document.generation == record.generation
                && r.document.operation == record.operation
        }) {
            previous.document = record;
        } else if self.queued.len() <= LIMIT {
            self.queued.push_back(Pending {
                document: record,
                since_ms: now_ms,
            });
        } else {
            self.fault = true;
        }
    }
    pub(in crate::recording_service) fn blocked(&self, now_ms: u64) -> bool {
        self.fault
            || self.failure.is_some()
            || self.queued.len() >= LIMIT
            || self.queued.front().is_some_and(|pending| {
                now_ms.saturating_sub(pending.since_ms)
                    >= training_core::ftms::procedure::PROCEDURE_TIMEOUT_MS
            })
    }
    pub(in crate::recording_service) fn idle(&self) -> bool {
        !self.fault && self.queued.is_empty() && self.saving.is_none()
    }
    pub(in crate::recording_service) fn concerns(&self, id: &str) -> bool {
        self.current.as_ref().is_some_and(|r| {
            r.association
                .as_ref()
                .is_some_and(|(association, _)| association.id == id)
                && r.conclusion.is_none()
        }) || self.queued.iter().any(|r| r.document.activity_id == id)
            || self
                .saving
                .as_ref()
                .is_some_and(|s| s.document.activity_id == id)
    }
    pub(in crate::recording_service) fn discard_activity(&mut self, id: &str) {
        self.association.take_if(|association| association.id == id);
        self.staged.take_if(|(association, _)| association.id == id);
        if let Some(current) = &mut self.current {
            current
                .association
                .take_if(|(association, _)| association.id == id);
        }
        if let Some(saving) = self
            .saving
            .take_if(|saving| saving.document.activity_id == id)
        {
            saving.task.abort();
        }
        if self
            .queued
            .front()
            .is_some_and(|pending| pending.document.activity_id == id)
        {
            self.failure = None;
            self.last_attempt_ms = None;
        }
        self.queued
            .retain(|pending| pending.document.activity_id != id);
    }
    pub(in crate::recording_service) fn flush(
        &mut self,
        store: Option<&Arc<ActivityStore>>,
        now_ms: u64,
    ) {
        if self.saving.as_ref().is_some_and(|f| f.task.is_finished()) {
            let completed = self.saving.take().unwrap();
            match completed
                .task
                .now_or_never()
                .and_then(Result::ok)
                .unwrap_or(Err(StoreError::Closed))
            {
                Ok(()) => {
                    if self
                        .queued
                        .front()
                        .is_some_and(|pending| pending.document == completed.document)
                    {
                        self.queued.pop_front();
                    }
                    self.failure = None;
                }
                Err(error) => self.failure = Some(error),
            }
        }
        if self.saving.is_some()
            || self.queued.is_empty()
            || (self.failure.is_some()
                && self
                    .last_attempt_ms
                    .is_some_and(|at| now_ms.saturating_sub(at) < 1000))
        {
            return;
        }
        let Some(store) = store.cloned() else {
            self.failure = Some(StoreError::Closed);
            return;
        };
        let document = self.queued.front().unwrap().document.clone();
        let pending = document.clone();
        self.last_attempt_ms = Some(now_ms);
        self.saving = Some(Saving {
            document,
            task: tokio::spawn(async move { store.save_control_procedure(pending).await }),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn later_procedures_do_not_renew_the_ten_second_unsaved_history_budget() {
        let mut capture = Capture::default();
        capture.start("ride".into(), 0).unwrap();
        let mut history = History::default();
        history.associate(&capture, Some(1_000));
        history.stage(0);
        let first = Effect {
            generation: 1,
            operation: 1,
            command: Command::Power(183),
        };
        assert!(history.issued(first, "trainer", ProcedureOrigin::Manual, 0));
        history.write(
            first,
            WriteObservation::Observed {
                result: training_core::ftms::procedure::WriteResult::Written,
                first_poll_ms: Some(0),
                observed_ms: 1,
            },
        );
        history.conclude(Outcome::Acknowledged(Command::Power(183)), 2);
        history.stage(9_000);
        assert!(history.issued(
            Effect {
                operation: 2,
                ..first
            },
            "trainer",
            ProcedureOrigin::Manual,
            9_000
        ));
        assert!(!history.blocked(9_999));
        assert!(history.blocked(10_000));
    }
}
