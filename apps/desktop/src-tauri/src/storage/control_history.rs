use super::{
    ActivityStore, Database, StoreError, check_table_bounds, events::parse_counter, validate_rows,
    workout_contexts,
};
use crate::{control_io::WriteObservation, trainer_command::TrainerCommand};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use training_core::ftms::procedure::{Fault, WriteResult};
use training_core::workout::check_id;

pub const CONTROL_PROCEDURE_PAGE_SIZE: u32 = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcedureOrigin {
    Manual,
    Workout {
        execution_id: String,
        ordinal: Option<u32>,
    },
    Cleanup {
        execution_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeWrite {
    NotSubmitted {
        observed_ms: Option<u64>,
    },
    Written {
        first_poll_ms: u64,
        observed_ms: u64,
    },
    AttRejected {
        first_poll_ms: u64,
        observed_ms: u64,
    },
    Ambiguous {
        first_poll_ms: Option<u64>,
        observed_ms: u64,
    },
    Unknown,
}
impl TryFrom<WriteObservation> for NativeWrite {
    type Error = StoreError;
    fn try_from(value: WriteObservation) -> Result<Self, Self::Error> {
        Ok(match value {
            WriteObservation::NotSubmitted => Self::NotSubmitted { observed_ms: None },
            WriteObservation::Unknown => Self::Unknown,
            WriteObservation::Observed {
                result,
                first_poll_ms,
                observed_ms,
            } => match result {
                WriteResult::NotSubmitted if first_poll_ms.is_none() => Self::NotSubmitted {
                    observed_ms: Some(observed_ms),
                },
                WriteResult::Written => Self::Written {
                    first_poll_ms: first_poll_ms.ok_or(StoreError::InvalidData)?,
                    observed_ms,
                },
                WriteResult::AttRejected => Self::AttRejected {
                    first_poll_ms: first_poll_ms.ok_or(StoreError::InvalidData)?,
                    observed_ms,
                },
                WriteResult::Ambiguous => Self::Ambiguous {
                    first_poll_ms,
                    observed_ms,
                },
                _ => return Err(StoreError::InvalidData),
            },
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Fault", rename_all = "snake_case")]
pub(crate) enum FaultDocument {
    Timeout,
    AmbiguousWrite,
    InvalidResponse,
    ControlLost,
    Interrupted,
    ClockInvalid,
    CounterExhausted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcedureResult {
    Acknowledged,
    Rejected {
        code: u8,
    },
    NotSubmitted,
    AttRejected,
    Invalidated {
        #[serde(with = "FaultDocument")]
        reason: Fault,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcedureConclusion {
    pub observed_ms: u64,
    pub result: ProcedureResult,
}
pub const MAX_RECEIPTS: usize = 8;
pub const MAX_RECEIPT_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptKind {
    Indication,
    Status,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlReceipt {
    pub kind: ReceiptKind,
    pub received_ms: u64,
    pub observed_ms: u64,
    pub byte_length: u64,
    pub bytes_prefix: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlProcedure {
    pub version: u8,
    pub activity_id: String,
    pub device_id: String,
    /// Canonical decimal strings preserve complete native u64 identities.
    pub generation: String,
    pub operation: String,
    pub command: TrainerCommand,
    pub origin: ProcedureOrigin,
    pub issued_at_ms: u64,
    pub issued_utc_ms: i64,
    pub activity_elapsed_ms: u64,
    pub native_write: Option<NativeWrite>,
    pub conclusion: Option<ProcedureConclusion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<ControlReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_receipts_at_least: Option<u32>,
}
impl ControlProcedure {
    fn validate(&self) -> Result<(), StoreError> {
        if !matches!(self.version, 1 | 2)
            || (self.version == 1
                && (!self.receipts.is_empty() || self.omitted_receipts_at_least.is_some()))
            || self.receipts.len() > MAX_RECEIPTS
            || self
                .omitted_receipts_at_least
                .is_some_and(|count| count == 0 || self.receipts.len() != MAX_RECEIPTS)
            || check_id(&self.activity_id).is_err()
            || check_id(&self.device_id).is_err()
            || parse_counter(&self.generation).is_none()
            || parse_counter(&self.operation).is_none()
        {
            return Err(StoreError::InvalidData);
        }
        match &self.origin {
            ProcedureOrigin::Workout { execution_id, .. }
            | ProcedureOrigin::Cleanup {
                execution_id: Some(execution_id),
            } if check_id(execution_id).is_err() => return Err(StoreError::InvalidData),
            _ => {}
        }
        let (first, observed) = match self.native_write {
            Some(NativeWrite::NotSubmitted { observed_ms }) => (None, observed_ms),
            Some(
                NativeWrite::Written {
                    first_poll_ms,
                    observed_ms,
                }
                | NativeWrite::AttRejected {
                    first_poll_ms,
                    observed_ms,
                },
            ) => (Some(first_poll_ms), Some(observed_ms)),
            Some(NativeWrite::Ambiguous {
                first_poll_ms,
                observed_ms,
            }) => (first_poll_ms, Some(observed_ms)),
            Some(NativeWrite::Unknown) | None => (None, None),
        };
        if observed.is_some_and(|t| t < self.issued_at_ms)
            || first.is_some_and(|t| t < self.issued_at_ms || observed.is_none_or(|end| t > end))
        {
            return Err(StoreError::InvalidData);
        }
        if let Some(conclusion) = self.conclusion {
            let consistent = match (conclusion.result, self.native_write) {
                (ProcedureResult::Acknowledged, Some(NativeWrite::Written { .. }))
                | (ProcedureResult::NotSubmitted, Some(NativeWrite::NotSubmitted { .. }))
                | (ProcedureResult::AttRejected, Some(NativeWrite::AttRejected { .. }))
                | (ProcedureResult::Invalidated { .. }, _) => true,
                (ProcedureResult::Rejected { code }, Some(NativeWrite::Written { .. })) => {
                    (2..=5).contains(&code)
                }
                _ => false,
            };
            if conclusion.observed_ms < self.issued_at_ms || !consistent {
                return Err(StoreError::InvalidData);
            }
        }
        for receipt in &self.receipts {
            if receipt.received_ms > receipt.observed_ms
                || receipt.observed_ms < self.issued_at_ms
                || receipt.bytes_prefix.len() as u64
                    != receipt.byte_length.min(MAX_RECEIPT_BYTES as u64)
            {
                return Err(StoreError::InvalidData);
            }
        }
        if self
            .receipts
            .windows(2)
            .any(|pair| pair[0].observed_ms > pair[1].observed_ms)
        {
            return Err(StoreError::InvalidData);
        }
        Ok(())
    }
    fn decode(document: &str) -> Result<Self, StoreError> {
        if document.len() > 4096 {
            return Err(StoreError::InvalidData);
        }
        let value: Self = serde_json::from_str(document).map_err(|_| StoreError::InvalidData)?;
        value.validate()?;
        // Serde ignores extra fields on internally tagged unit variants.
        let original: serde_json::Value =
            serde_json::from_str(document).map_err(|_| StoreError::InvalidData)?;
        if serde_json::to_value(&value).map_err(|_| StoreError::InvalidData)? != original {
            return Err(StoreError::InvalidData);
        }
        Ok(value)
    }
}
impl ActivityStore {
    pub async fn save_control_procedure(
        &self,
        procedure: ControlProcedure,
    ) -> Result<(), StoreError> {
        self.run(move |db| db.save_control_procedure(procedure))
            .await
    }
}
fn row(row: &rusqlite::Row<'_>) -> Result<ControlProcedure, StoreError> {
    let value = ControlProcedure::decode(&row.get::<_, String>(3)?)?;
    if value.activity_id != row.get::<_, String>(0)?
        || value.generation != row.get::<_, String>(1)?
        || value.operation != row.get::<_, String>(2)?
    {
        return Err(StoreError::InvalidData);
    }
    Ok(value)
}
fn validate_origin(
    connection: &Connection,
    procedure: &ControlProcedure,
    contexts: &mut BTreeMap<String, (String, usize)>,
) -> Result<(), StoreError> {
    let (execution_id, ordinal) = match &procedure.origin {
        ProcedureOrigin::Workout {
            execution_id,
            ordinal,
        } => (execution_id, *ordinal),
        ProcedureOrigin::Cleanup {
            execution_id: Some(execution_id),
        } => (execution_id, None),
        _ => return Ok(()),
    };
    let (activity_id, occurrence_count) = match contexts.entry(execution_id.clone()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            let context = workout_contexts::read_context(connection, execution_id)?
                .ok_or(StoreError::InvalidData)?;
            entry.insert((
                context.activity_id().into(),
                context.plan().occurrences().len(),
            ))
        }
    };
    if *activity_id != procedure.activity_id
        || ordinal.is_some_and(|ordinal| ordinal as usize >= *occurrence_count)
    {
        return Err(StoreError::InvalidData);
    }
    Ok(())
}
impl Database {
    pub(super) fn save_control_procedure(
        &mut self,
        procedure: ControlProcedure,
    ) -> Result<(), StoreError> {
        procedure.validate()?;
        let document = serde_json::to_string(&procedure).map_err(|_| StoreError::InvalidData)?;
        if document.len() > 4096 {
            return Err(StoreError::InvalidData);
        }
        let tx = self.connection.transaction()?;
        let mut query = tx.prepare("SELECT activity_id,generation,operation,document FROM control_procedures WHERE activity_id=?1 AND generation=?2 AND operation=?3")?;
        let mut rows = query.query(params![
            procedure.activity_id,
            procedure.generation,
            procedure.operation
        ])?;
        if let Some(previous) = rows.next()? {
            let mut previous = row(previous)?;
            if previous.native_write.is_some() && previous.native_write != procedure.native_write
                || previous.conclusion.is_some() && previous.conclusion != procedure.conclusion
                || !procedure.receipts.starts_with(&previous.receipts)
                || procedure.omitted_receipts_at_least.unwrap_or(0)
                    < previous.omitted_receipts_at_least.unwrap_or(0)
            {
                return Err(StoreError::InvalidData);
            }
            previous.native_write = procedure.native_write;
            previous.conclusion = procedure.conclusion;
            previous.receipts = procedure.receipts.clone();
            previous.omitted_receipts_at_least = procedure.omitted_receipts_at_least;
            if previous != procedure {
                return Err(StoreError::InvalidData);
            }
        }
        drop(rows);
        drop(query);
        validate_origin(&tx, &procedure, &mut BTreeMap::new())?;
        tx.execute("INSERT INTO control_procedures(activity_id,generation,operation,document) VALUES(?1,?2,?3,?4) ON CONFLICT(activity_id,generation,operation) DO UPDATE SET document=excluded.document",params![procedure.activity_id,procedure.generation,procedure.operation,document])?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn control_procedures(
        &self,
        activity_id: &str,
        offset: u32,
    ) -> Result<Vec<ControlProcedure>, StoreError> {
        let mut query = self.connection.prepare("SELECT activity_id,generation,operation,document FROM control_procedures WHERE activity_id=?1 ORDER BY sequence LIMIT ?3 OFFSET ?2")?;
        let mut rows = query.query(params![activity_id, offset, CONTROL_PROCEDURE_PAGE_SIZE])?;
        let mut result = Vec::new();
        while let Some(value) = rows.next()? {
            result.push(row(value)?);
        }
        Ok(result)
    }
    pub(super) fn validate_control_procedures(&self) -> Result<(), StoreError> {
        check_table_bounds(
            &self.connection,
            "control_procedures",
            "document",
            1_000_000,
            4096,
        )?;
        let mut contexts = BTreeMap::new();
        validate_rows(
            &self.connection,
            "SELECT activity_id,generation,operation,document FROM control_procedures ORDER BY sequence",
            |value| validate_origin(&self.connection, &row(value)?, &mut contexts),
        )
    }
}
#[cfg(test)]
mod tests;
