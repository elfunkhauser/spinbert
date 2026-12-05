use super::*;
use std::collections::BTreeMap;
mod loss;
use loss::LostLink;

#[derive(Clone, Copy)]
pub(super) struct RecoveryLink {
    revision: u64,
    generation: u64,
    loss: Option<u64>,
}

#[derive(Default)]
pub(super) struct ForegroundRecovery {
    revision: u64,
    backgrounded: bool,
    devices: BTreeMap<String, u64>,
    losses: BTreeMap<String, LostLink>,
    running: bool,
    connecting: Option<(String, RecoveryLink)>,
}

impl ForegroundRecovery {
    pub(super) fn cancel(&mut self, id: Option<&str>) {
        if let Some(id) = id {
            self.devices.remove(id);
            self.losses.remove(id);
        } else {
            self.devices.clear();
            self.losses.clear();
        }
    }

    fn is_current(&self, revision: u64) -> bool {
        !self.backgrounded && self.revision == revision
    }
}

impl SessionState {
    fn allows_recovery(&self, id: &str, link: RecoveryLink) -> bool {
        self.foreground.is_current(link.revision)
            && match link.loss {
                Some(original) => self.loss_is_current(id, original, link.generation),
                None => self.foreground.devices.get(id) == Some(&link.generation),
            }
    }

    pub(super) fn reconnect_notice(&self, id: &str) -> Option<String> {
        self.foreground.losses.get(id).map(LostLink::notice)
    }

    pub(super) fn accepts_events(&self, id: &str, generation: u64) -> bool {
        self.foreground
            .connecting
            .as_ref()
            .is_none_or(|(device, link)| {
                device != id || link.generation != generation || self.allows_recovery(id, *link)
            })
    }

    pub(super) fn check_recovery(
        &self,
        id: &str,
        recovery: Option<RecoveryLink>,
        check_freshness_at_ms: Option<u64>,
    ) -> Result<(), AppError> {
        if recovery.is_some_and(|link| {
            self.sensors.generation(id) != Some(link.generation)
                || !self.allows_recovery(id, link)
                || check_freshness_at_ms
                    .is_some_and(|now_ms| !self.sensors.is_lost(id, link.generation, now_ms))
        }) {
            return Err(AppError::new(
                ErrorCode::Cancelled,
                "Equipment recovery was cancelled.",
            ));
        }
        Ok(())
    }

    pub(super) fn begin_link(
        &mut self,
        id: &str,
        recovery: &mut Option<RecoveryLink>,
    ) -> Result<u64, AppError> {
        let generation = self.sensors.begin(id)?;
        if let Some(link) = recovery {
            link.generation = generation;
            if link.loss.is_some() {
                self.foreground
                    .losses
                    .get_mut(id)
                    .expect("checked retry")
                    .generation = generation;
            } else {
                self.foreground.devices.insert(id.to_owned(), generation);
            }
            self.foreground.connecting = Some((id.to_owned(), *link));
        } else {
            self.foreground.cancel(Some(id));
        }
        Ok(generation)
    }

    #[cfg(any(mobile, test))]
    pub(super) fn foreground_revision(&self) -> Option<u64> {
        (!self.foreground.backgrounded && !self.foreground.devices.is_empty())
            .then_some(self.foreground.revision)
    }

    fn retain_lost_equipment(&mut self, now_ms: u64) {
        let recovery = &mut self.foreground;
        recovery.devices.retain(|id, generation| {
            // A cancelled connection may still be waiting for transport cleanup.
            recovery.connecting.as_ref().is_some_and(|(device, link)| {
                id == device && *generation == link.generation && link.revision != recovery.revision
            }) || self.sensors.is_lost(id, *generation, now_ms)
        });
    }
}

impl SessionRuntime {
    #[cfg(any(mobile, test))]
    pub(crate) fn set_backgrounded(&self, backgrounded: bool) {
        let Ok(mut state) = self.lock() else {
            return;
        };
        if state.foreground.backgrounded == backgrounded {
            return;
        }
        state.foreground.backgrounded = backgrounded;
        if backgrounded {
            state.foreground.running = false;
            // Keep unfinished links too, in case the app backgrounds mid-connect.
            let connected = state.sensors.connected_generations();
            state.foreground.devices.extend(connected);
            for (id, loss) in std::mem::take(&mut state.foreground.losses) {
                if !loss.expired() {
                    state.foreground.devices.insert(id, loss.generation);
                }
            }
        } else {
            state.foreground.revision += 1;
            state.retain_lost_equipment(self.origin.elapsed_ms());
        }
        state.publish();
    }

    pub(super) async fn finish_recovery_link(
        &self,
        transport: &mut Transport,
        id: &str,
        link: RecoveryLink,
    ) -> Result<(), AppError> {
        let result = {
            let mut state = self.lock()?;
            let result = state.check_recovery(id, Some(link), None);
            state.foreground.connecting = None;
            if result.is_err() {
                state.ingest(TransportEvent::Disconnected {
                    device_id: id.into(),
                    generation: link.generation,
                    error: None,
                });
            }
            result
        };
        if result.is_err() {
            let _ = transport.disconnect_device(id).await;
        }
        result
    }

    async fn reconnect_device(
        &self,
        id: &str,
        link: RecoveryLink,
        trainer: bool,
    ) -> Result<ConnectionInfo, AppError> {
        if trainer {
            self.connect_trainer(id, None, Some(link)).await
        } else {
            self.connect_additional_sensor(id, Some(link)).await
        }
    }

    pub(super) async fn recover_equipment(&self, revision: u64) -> Result<(), AppError> {
        {
            let mut state = self.lock()?;
            if !state.foreground.is_current(revision) || state.foreground.running {
                return Ok(());
            }
            state.foreground.running = true;
        }

        loop {
            let (id, link, trainer) = {
                let mut state = self.lock()?;
                if !state.foreground.is_current(revision) {
                    return Ok(());
                }
                state.retain_lost_equipment(self.origin.elapsed_ms());
                let recovery = &state.foreground;
                let primary = state.primary_device.as_ref();
                let Some((id, &generation)) = primary
                    .and_then(|id| recovery.devices.get_key_value(id))
                    .or_else(|| recovery.devices.first_key_value())
                else {
                    return Ok(());
                };
                (
                    id.clone(),
                    RecoveryLink {
                        revision,
                        generation,
                        loss: None,
                    },
                    primary == Some(id),
                )
            };
            let _ = self.reconnect_device(&id, link, trainer).await;
            let mut state = self.lock()?;
            if state.foreground.is_current(revision) {
                state.foreground.devices.remove(&id);
            }
        }
    }
}

#[tauri::command]
pub async fn recover_equipment(
    revision: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<(), AppError> {
    let revision = revision.parse().map_err(|_| AppError::internal())?;
    runtime.recover_equipment(revision).await
}

#[cfg(test)]
mod tests;
