//! Connection-bound FTMS writes. Ownership and procedure acknowledgements stay in core.
use crate::control_dispatch::{DispatchError, DispatchFence, Permit};
use btleplug::{
    api::{CharPropFlags, Characteristic, Peripheral as _, WriteType, bleuuid::uuid_from_u16},
    platform::Peripheral,
};
use futures::FutureExt;
use std::{future::Future, pin::pin, sync::Arc, task::Poll, time::Duration};
use tokio::sync::{mpsc, oneshot};
use training_core::ftms::procedure::{Effect, PROCEDURE_TIMEOUT_MS, WriteResult};

#[derive(Debug, Clone)]
pub enum ControlEvent {
    Ready {
        device_id: String,
        generation: u64,
        requested_at_ms: u64,
        capabilities: training_core::ftms::procedure::Capabilities,
        writer: ControlWriter,
    },
    Indication {
        generation: u64,
        received_at_ms: u64,
        bytes: Vec<u8>,
    },
    Status {
        generation: u64,
        received_at_ms: u64,
        bytes: Vec<u8>,
    },
    Disconnected {
        generation: u64,
    },
}

impl ControlEvent {
    pub fn generation(&self) -> u64 {
        match self {
            Self::Ready { generation, .. }
            | Self::Indication { generation, .. }
            | Self::Status { generation, .. }
            | Self::Disconnected { generation } => *generation,
        }
    }
}

/// Native observations, not proof of FTMS acceptance or measured athlete power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteObservation {
    /// Rejected before the connection worker accepted the request.
    NotSubmitted,
    /// The worker observed an outcome. First poll is an attempt, not a transmit timestamp.
    Observed {
        result: WriteResult,
        first_poll_ms: Option<u64>,
        observed_ms: u64,
    },
    /// The worker/caller disappeared; submission and completion cannot be reconstructed.
    Unknown,
}
impl WriteObservation {
    pub fn result(self) -> WriteResult {
        match self {
            Self::NotSubmitted => WriteResult::NotSubmitted,
            Self::Observed { result, .. } => result,
            Self::Unknown => WriteResult::Ambiguous,
        }
    }
}

struct Request {
    effect: Effect,
    issued_at_ms: u64,
    permit: Permit,
    reply: oneshot::Sender<WriteObservation>,
}
struct Connection {
    /// Rejects effects issued for any other native trainer connection.
    generation: u64,
    requests: mpsc::Sender<Request>,
    alive: Arc<DispatchFence>,
    revision: crate::control_dispatch::Revision,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.alive.revoke();
        self.task.abort();
    }
}
#[derive(Clone)]
pub struct ControlWriter(Arc<Connection>);

impl std::fmt::Debug for ControlWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlWriter")
            .field("generation", &self.0.generation)
            .finish_non_exhaustive()
    }
}

impl ControlWriter {
    /// The host must first subscribe successfully to this connection's Control Point
    /// indications and Machine Status notifications. Readable features are not enough.
    pub fn from_subscribed(
        peripheral: Peripheral,
        control_point: Characteristic,
        status: &Characteristic,
        generation: u64,
        fence: Arc<DispatchFence>,
        origin: crate::ElapsedClock,
    ) -> Option<Self> {
        if generation == 0
            || control_point.service_uuid != uuid_from_u16(0x1826)
            || control_point.uuid != uuid_from_u16(0x2ad9)
            || !control_point
                .properties
                .contains(CharPropFlags::WRITE | CharPropFlags::INDICATE)
            || status.service_uuid != uuid_from_u16(0x1826)
            || status.uuid != uuid_from_u16(0x2ada)
            || !status.properties.contains(CharPropFlags::NOTIFY)
        {
            return None;
        }
        Some(Self::spawn(
            generation,
            fence,
            move || origin.elapsed_ms(),
            move |bytes| {
                let peripheral = peripheral.clone();
                let control_point = control_point.clone();
                async move {
                    peripheral
                        .write(&control_point, &bytes, WriteType::WithResponse)
                        .await
                }
            },
        ))
    }

    pub fn generation(&self) -> u64 {
        self.0.generation
    }

    /// Readiness hint only; write admission still checks both fences on every poll.
    pub fn is_live(&self) -> bool {
        !self.0.requests.is_closed() && self.0.alive.revision() == Some(self.0.revision)
    }

    /// Retire this actual connection, without revoking a newer connection's owner permit.
    pub fn retire(&self) {
        self.0.alive.revoke();
    }

    /// Only the ordered owner supplies an effect and the original dispatch permit.
    /// Queue wait consumes the same ten-second budget as the core's procedure.
    #[cfg(test)]
    pub async fn write(&self, effect: Effect, issued_at_ms: u64, permit: Permit) -> WriteResult {
        self.write_observed(effect, issued_at_ms, permit)
            .await
            .result()
    }

    pub async fn write_observed(
        &self,
        effect: Effect,
        issued_at_ms: u64,
        permit: Permit,
    ) -> WriteObservation {
        if effect.generation != self.0.generation {
            return WriteObservation::NotSubmitted;
        }
        let (reply, result) = oneshot::channel();
        if self
            .0
            .requests
            .try_send(Request {
                effect,
                issued_at_ms,
                permit,
                reply,
            })
            .is_err()
        {
            return WriteObservation::NotSubmitted;
        }
        result.await.unwrap_or(WriteObservation::Unknown)
    }

    pub(crate) fn spawn<C, W, F>(
        generation: u64,
        fence: Arc<DispatchFence>,
        now: C,
        mut write: W,
    ) -> Self
    where
        C: Fn() -> u64 + Send + Sync + 'static,
        W: FnMut(Vec<u8>) -> F + Send + 'static,
        F: Future<Output = btleplug::Result<()>> + Send,
    {
        let (requests, mut incoming) = mpsc::channel::<Request>(1);
        let alive = Arc::new(DispatchFence::default());
        // This private permit only marks the connection alive. It cannot replace
        // the owner's independent, revocable intent permit required for each write.
        let revision = alive.revision().unwrap();
        let connected = alive.arm(revision).unwrap();
        let connection = alive.clone();
        let task = tokio::spawn(async move {
            let mut last_operation = 0;
            while let Some(request) = incoming.recv().await {
                if request.effect.operation <= last_operation {
                    let _ = request.reply.send(WriteObservation::Observed {
                        result: WriteResult::NotSubmitted,
                        first_poll_ms: None,
                        observed_ms: now(),
                    });
                    continue;
                }
                last_operation = request.effect.operation;
                let current = now();
                let mut first_poll_ms = None;
                let deadline = request.issued_at_ms.checked_add(PROCEDURE_TIMEOUT_MS);
                let result = match deadline {
                    Some(deadline) if request.issued_at_ms <= current && current < deadline => {
                        let command = request.effect.command;
                        let mut future = pin!(
                            std::panic::AssertUnwindSafe(write(command.bytes())).catch_unwind()
                        );
                        let bounded = futures::future::poll_fn(|cx| {
                            let polled_at_ms = now();
                            if polled_at_ms >= deadline {
                                return Poll::Ready(if first_poll_ms.is_some() {
                                    WriteResult::Ambiguous
                                } else {
                                    WriteResult::NotSubmitted
                                });
                            }
                            first_poll_ms.get_or_insert(polled_at_ms);
                            future.as_mut().poll(cx).map(|result| match result {
                                Ok(Ok(())) => WriteResult::Written,
                                _ => WriteResult::Ambiguous,
                            })
                        });
                        let dispatch = guarded(
                            &fence,
                            request.permit,
                            command,
                            guarded(&connection, connected, command, bounded),
                        );
                        match tokio::time::timeout(
                            Duration::from_millis(deadline - current),
                            std::panic::AssertUnwindSafe(dispatch).catch_unwind(),
                        )
                        .await
                        {
                            Ok(Ok(result)) => result,
                            Err(_) if first_poll_ms.is_none() => WriteResult::NotSubmitted,
                            _ => WriteResult::Ambiguous,
                        }
                    }
                    _ => WriteResult::NotSubmitted,
                };
                if result == WriteResult::Ambiguous {
                    connection.revoke();
                }
                let _ = request.reply.send(WriteObservation::Observed {
                    result,
                    first_poll_ms,
                    observed_ms: now(),
                });
            }
        });
        Self(Arc::new(Connection {
            generation,
            requests,
            alive,
            revision,
            task,
        }))
    }
}

async fn guarded(
    fence: &DispatchFence,
    permit: Permit,
    command: training_core::ftms::procedure::Command,
    future: impl Future<Output = WriteResult>,
) -> WriteResult {
    fence
        .submit(permit, command, future)
        .await
        .unwrap_or_else(|error| match error {
            DispatchError::NotSubmitted => WriteResult::NotSubmitted,
            DispatchError::Ambiguous => WriteResult::Ambiguous,
        })
}

#[cfg(test)]
mod tests;

/// Synthetic trainer responses for development and failure testing.
pub mod simulator;

#[cfg(test)]
mod observation_tests;
