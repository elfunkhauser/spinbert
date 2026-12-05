//! Native dispatch revocation. The recording owner grants permits; callbacks only revoke.
use std::{future::Future, pin::pin, sync::Mutex, task::Poll};
use training_core::ftms::procedure::Command;

/// Invalidates queued intents and write permits after dispatch is revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revision(pub u64);

#[derive(Debug, Clone, Copy)]
pub struct Permit {
    revision: Revision,
    kind: PermitKind,
}

#[derive(Debug, Clone, Copy)]
enum PermitKind {
    Control,
    Stop,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchError {
    NotSubmitted,
    /// The future was already polled. It may have irreversibly queued a backend write.
    Ambiguous,
}

struct Gate {
    revision: Option<u64>,
    armed: bool,
    sleeping: bool,
    sleep_epoch: u64,
    cleanup: bool,
}
impl Gate {
    fn revoke(&mut self) -> Option<Revision> {
        self.armed = false;
        self.cleanup = false;
        self.revision = self.revision.and_then(|revision| revision.checked_add(1));
        self.revision.map(Revision)
    }

    fn current(&self, revision: Revision) -> bool {
        !self.sleeping && self.revision == Some(revision.0)
    }
}

pub struct DispatchFence {
    gate: Mutex<Gate>,
    changed: tokio::sync::watch::Sender<()>,
}
impl Default for DispatchFence {
    fn default() -> Self {
        Self {
            gate: Mutex::new(Gate {
                revision: Some(0),
                armed: false,
                sleeping: false,
                sleep_epoch: 0,
                cleanup: false,
            }),
            changed: tokio::sync::watch::channel(()).0,
        }
    }
}

impl DispatchFence {
    /// Stamp the accepted intent before any asynchronous preparation or queue wait.
    pub fn revision(&self) -> Option<Revision> {
        let gate = self.gate.lock().ok()?;
        gate.revision.filter(|_| !gate.sleeping).map(Revision)
    }

    /// Published to editors only while the current interval accepts new targets.
    pub fn edit_revision(&self) -> Option<Revision> {
        let gate = self.gate.lock().ok()?;
        gate.revision
            .filter(|_| !gate.sleeping && !gate.cleanup)
            .map(Revision)
    }

    /// Only the ordered recording/control owner may grant a target permit, after
    /// validating the original intent and current control readiness. Never refresh
    /// a stale preparation token with revision() to make it pass this check.
    pub fn arm(&self, revision: Revision) -> Option<Permit> {
        let mut gate = self.gate.lock().ok()?;
        if !gate.current(revision) || gate.cleanup {
            return None;
        }
        gate.armed = true;
        Some(Permit {
            revision,
            kind: PermitKind::Control,
        })
    }

    /// A cleanup Stop/Pause does not re-enable targets or bypass native sleep.
    pub fn stop_permit(&self, revision: Revision) -> Option<Permit> {
        let gate = self.gate.lock().ok()?;
        gate.current(revision).then_some(Permit {
            revision,
            kind: PermitKind::Stop,
        })
    }

    pub(crate) fn release_permit(&self, revision: Revision) -> Option<Permit> {
        let gate = self.gate.lock().ok()?;
        (gate.current(revision) && gate.cleanup).then_some(Permit {
            revision,
            kind: PermitKind::Release,
        })
    }

    /// Close target admission once. Repeated cleanup requests share this revision
    /// so they cannot revoke a Stop/Pause already submitted under that revision.
    pub fn begin_cleanup(&self) -> Option<Revision> {
        let revision = {
            let mut gate = self.gate.lock().ok()?;
            if gate.sleeping {
                return None;
            }
            if !gate.cleanup {
                gate.revoke();
                gate.cleanup = true;
            }
            gate.revision.map(Revision)
        };
        self.changed.send_modify(|_| {});
        revision
    }

    pub fn cleanup_pending(&self) -> bool {
        self.gate.lock().map_or(true, |gate| gate.cleanup)
    }

    /// Only the owner clears a matching, acknowledged cleanup. This never arms targets.
    pub fn finish_cleanup(&self, revision: Revision) {
        if let Ok(mut gate) = self.gate.lock()
            && gate.current(revision)
        {
            gate.cleanup = false;
        }
    }

    pub fn revoke(&self) -> Option<Revision> {
        let revision = self.gate.lock().ok().and_then(|mut gate| gate.revoke());
        self.changed.send_modify(|_| {});
        revision
    }

    pub(crate) fn awake_epoch(&self) -> Option<u64> {
        let gate = self.gate.lock().ok()?;
        (!gate.sleeping).then_some(gate.sleep_epoch)
    }

    /// Called directly at the native sleep/wake callback, before sleep acknowledgement.
    /// Neither transition arms dispatch. Wake also invalidates intents from sleep.
    #[cfg(any(target_os = "macos", windows, test))]
    pub(crate) fn system_sleep(&self, sleeping: bool) {
        if let Ok(mut gate) = self.gate.lock() {
            gate.sleeping = sleeping;
            gate.sleep_epoch += 1;
            gate.revoke();
        }
        self.changed.send_modify(|_| {});
    }

    /// The future must be lazy, as btleplug's write future is. Every poll is checked
    /// under the same lock as revoke, with no lock held across an async suspension.
    /// A backend-accepted write is already in flight, even before its OS response.
    pub async fn submit<F: Future>(
        &self,
        permit: Permit,
        command: Command,
        future: F,
    ) -> Result<F::Output, DispatchError> {
        let mut changes = self.changed.subscribe();
        let mut future = pin!(future);
        let mut polled = false;
        loop {
            let guarded = futures::future::poll_fn(|cx| {
                let allowed = self.gate.lock().ok().filter(|gate| {
                    gate.current(permit.revision)
                        && match permit.kind {
                            PermitKind::Control => gate.armed,
                            PermitKind::Stop => command.stops(),
                            PermitKind::Release => {
                                matches!(command, Command::Acquire | Command::Reset)
                            }
                        }
                });
                let Some(gate) = allowed else {
                    return Poll::Ready(Err(if polled {
                        DispatchError::Ambiguous
                    } else {
                        DispatchError::NotSubmitted
                    }));
                };
                polled = true;
                let result = future.as_mut().poll(cx);
                drop(gate);
                result.map(Ok)
            });
            tokio::select! {
                result = guarded => return result,
                _ = changes.changed() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
