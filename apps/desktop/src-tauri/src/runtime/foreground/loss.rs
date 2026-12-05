use super::*;

// Keep retry timing on the native continuous clock, including time spent waiting for Bluetooth.
const WINDOW_MS: u64 = 30_000;

pub(super) struct LostLink {
    first_generation: u64,
    pub(super) generation: u64,
    clock: ElapsedClock,
    until_ms: u64,
    awake_epoch: u64,
    name: String,
}

impl LostLink {
    pub(super) fn expired(&self) -> bool {
        self.clock.elapsed_ms() >= self.until_ms
    }

    pub(super) fn notice(&self) -> String {
        if self.expired() {
            format!(
                "Couldn’t reconnect to {}. Wake the device and connect it in Equipment.",
                self.name
            )
        } else {
            format!("{} · Reconnecting…", self.name)
        }
    }
}

impl SessionState {
    fn equipment_epoch(&self) -> Option<u64> {
        self.recording
            .as_ref()
            .map_or(Some(0), |service| service.equipment_epoch())
    }

    pub(in crate::runtime) fn retry_after_loss(
        &mut self,
        event: &TransportEvent,
        clock: ElapsedClock,
    ) -> Option<(String, u64)> {
        let TransportEvent::Disconnected {
            device_id,
            generation,
            ..
        } = event
        else {
            return None;
        };
        if self.foreground.backgrounded
            || self.foreground.devices.contains_key(device_id)
            || !self.accepts_events(device_id, *generation)
        {
            return None;
        }
        let name = self
            .sensors
            .connected_device(device_id, *generation)?
            .name
            .clone();
        let awake_epoch = self.equipment_epoch()?;
        self.foreground.losses.insert(
            device_id.clone(),
            LostLink {
                first_generation: *generation,
                generation: *generation,
                clock,
                until_ms: clock.elapsed_ms() + WINDOW_MS,
                awake_epoch,
                name,
            },
        );
        Some((device_id.clone(), *generation))
    }

    pub(in crate::runtime) fn retain_awake_retries(&mut self) {
        let epoch = self.equipment_epoch();
        self.foreground
            .losses
            .retain(|_, loss| Some(loss.awake_epoch) == epoch);
    }

    pub(super) fn loss_is_current(&self, id: &str, first_generation: u64, generation: u64) -> bool {
        self.foreground.losses.get(id).is_some_and(|loss| {
            loss.first_generation == first_generation
                && loss.generation == generation
                && !loss.expired()
                && self.equipment_epoch() == Some(loss.awake_epoch)
        })
    }
}

impl SessionRuntime {
    pub(in crate::runtime) async fn retry_lost_link(&self, id: String, first_generation: u64) {
        let mut delay_ms = 1_000;
        loop {
            let (link, trainer, delay) = {
                let Ok(state) = self.lock() else { return };
                let Some(loss) = state.foreground.losses.get(&id) else {
                    return;
                };
                if !state.loss_is_current(&id, first_generation, loss.generation) {
                    return;
                }
                let remaining = loss.until_ms.saturating_sub(loss.clock.elapsed_ms());
                (
                    RecoveryLink {
                        revision: state.foreground.revision,
                        generation: loss.generation,
                        loss: Some(first_generation),
                    },
                    state.primary_device.as_ref() == Some(&id),
                    delay_ms.min(remaining),
                )
            };
            tokio::time::sleep(Duration::from_millis(delay)).await;
            // Each connect rechecks the fence after acquiring the transport and after native setup.
            if self.reconnect_device(&id, link, trainer).await.is_ok() {
                if let Ok(mut state) = self.lock()
                    && state
                        .foreground
                        .losses
                        .get(&id)
                        .is_some_and(|loss| loss.first_generation == first_generation)
                {
                    state.foreground.losses.remove(&id);
                    state.publish();
                }
                return;
            }
            delay_ms = (delay_ms * 2).min(8_000);
        }
    }
}
