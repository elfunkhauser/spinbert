use super::*;

impl Actor {
    pub(super) fn reload_wheel_settings(&mut self, now: u64, clear_existing: bool) {
        let sources: Vec<_> = self
            .capture
            .sources()
            .wheel_settings()
            .map(|(id, _, _)| id.clone())
            .collect();
        for source in sources {
            if clear_existing && self.capture.set_circumference(&source, None, now).is_err() {
                self.error = Some((
                    ErrorKind::Internal,
                    "Reconnect the wheel sensor to load its restored configuration.".into(),
                ));
            }
            let generation = self
                .capture
                .sources()
                .generation(&source)
                .expect("connected wheel source");
            let read = WheelRead::load(
                self.store
                    .as_ref()
                    .expect("wheel settings require an open store")
                    .clone(),
                &source,
                generation,
                now,
            );
            self.wheel_reads.insert(source, read);
        }
    }

    pub(super) async fn complete_task<T>(
        &mut self,
        task: &mut tokio::task::JoinHandle<Result<T, StoreError>>,
        now: &mut u64,
    ) -> (
        Result<T, StoreError>,
        Result<(), training_core::capture::CaptureError>,
    ) {
        let result = task.await.unwrap_or(Err(StoreError::Closed));
        (result, self.observe_wake(now))
    }

    pub(super) async fn poll_flights(&mut self, mut now: u64, replacing: bool) -> u64 {
        if let Some(restore) = self.restoring.take() {
            let progress = {
                let mut control = self.input.control.lock().ok();
                if control.is_none() {
                    self.input.fence.revoke();
                }
                restore.poll(
                    control.as_deref_mut(),
                    &self.input.fence,
                    now,
                    self.input.exiting.load(Ordering::SeqCst),
                    |at| self.wake.accepts(at),
                )
            };
            match progress {
                restore::Progress::Pending(restore) => self.restoring = Some(restore),
                restore::Progress::Finished(restore) => {
                    let result = restore.result;
                    let _ = self.observe_wake(&mut now);
                    let restored = result.is_ok();
                    if restored {
                        self.workout = workout::Owner::default();
                        self.capture.reset_recording();
                        if !self.wake.sleeping() {
                            let _ = self.capture.advance(now);
                        }
                        self.recovered = restore.recovered;
                        self.error = None;
                        self.blocked = false;
                        self.last_commit = now;
                        self.finish_utc = None;
                        self.start_utc_patch = None;
                    }
                    self.reload_wheel_settings(now, restored);
                    let snapshot = self.projected();
                    publish_status(&self.status, snapshot);
                    let _ = restore.reply.send(result);
                }
            }
        }
        if let Some(mut write) = self.source_write.take_if(|w| w.task.is_finished()) {
            let (result, _) = self.complete_task(&mut write.task, &mut now).await;
            let result = result
                .map_err(|_| "Source choice could not be saved.".to_string())
                .and_then(|()| {
                    apply_sources(&mut self.capture, write.sources, now)
                        .map_err(|_| "Saved source choice could not be applied.".to_string())
                });
            let snapshot = self.projected();
            publish_status(&self.status, snapshot.clone());
            let _ = write.reply.send(result.map(|()| snapshot));
        }
        if let Some(mut write) = self.wheel_write.take_if(|write| write.task.is_finished()) {
            let (result, observed) = self.complete_task(&mut write.task, &mut now).await;
            let result = match result {
                Err(_) => Err(
                    "Wheel setting could not be saved. The previous setting remains active."
                        .to_string(),
                ),
                Ok(()) => {
                    abort_wheel_reads(&mut self.wheel_reads, &write.device_id, None);
                    if !self.wake.accepts(write.requested_at_ms) {
                        Err("Wheel setting was saved. Reconnect the sensor after waking to apply it.".into())
                    } else {
                        let sources: Vec<_> = self
                            .capture
                            .sources()
                            .wheel_settings()
                            .filter(|(id, _, _)| id.device_id == write.device_id)
                            .map(|(id, _, _)| id.clone())
                            .collect();
                        let boundary = now.max(self.capture.now_ms());
                        observed.and_then(|()| self.capture.advance(boundary))
                            .and_then(|()| {
                                for source in sources {
                                    self.capture.set_circumference(&source, write.value, boundary)?;
                                }
                                Ok(())
                            }).map_err(|_| "Wheel setting was saved, but the recording could not apply the boundary. Finish saving and reconnect the sensor.".into())
                    }
                }
            };
            let snapshot = self.projected();
            publish_status(&self.status, snapshot.clone());
            let _ = write.reply.send(result.map(|_| snapshot));
        }
        let loaded: Vec<_> = self
            .wheel_reads
            .iter()
            .filter(|(source, read)| {
                read.task.is_finished()
                    && !self
                        .wheel_write
                        .as_ref()
                        .is_some_and(|write| write.device_id == source.device_id)
            })
            .map(|(source, _)| source.clone())
            .collect();
        for source in loaded {
            let mut read = self.wheel_reads.remove(&source).unwrap();
            let (result, observed) = self.complete_task(&mut read.task, &mut now).await;
            if !self.wake.accepts(read.connected_at_ms)
                || self.capture.sources().generation(&source) != Some(read.generation)
                || !self
                    .capture
                    .sources()
                    .wheel_settings()
                    .any(|(id, _, _)| id == &source)
            {
                continue;
            }
            match result {
                Ok(value) => {
                    let boundary = now.max(self.capture.now_ms());
                    let applied = observed
                        .and_then(|()| self.capture.advance(boundary))
                        .and_then(|()| self.capture.set_circumference(&source, value, boundary));
                    if applied.is_err() {
                        let _ = self.capture.interrupt(now);
                        self.error = Some((ErrorKind::Internal, "Wheel configuration loaded, but its recording boundary could not be applied. Finish saving and reconnect the sensor.".into()));
                    }
                }
                Err(_) => {
                    self.error = Some((ErrorKind::Storage, "Wheel configuration could not be loaded; derived speed/distance are disabled. Reconnect after fixing storage.".into()));
                }
            }
        }
        if let Some(mut pending) = self.deleting.take_if(|pending| pending.task.is_finished()) {
            let (result, _) = self.complete_task(&mut pending.task, &mut now).await;
            if pending.discarding && result.is_ok() {
                self.update_workout_for_recording(now, training_core::workout::WorkoutIntent::Stop);
                if let Some(flight) = self.flight.take() {
                    flight.task.abort();
                    let _ = flight.task.await;
                }
                if let Ok(mut control) = self.input.control.lock() {
                    control.history.discard_activity(&pending.activity_id);
                }
                self.capture.reset_recording();
                self.wake.clear_pause();
                self.start_utc_patch = None;
                self.blocked = false;
                self.error = None;
                self.workout.publish(&self.input, RecordingState::Idle);
            }
            let snapshot = self.projected();
            if pending.discarding && result.is_ok() {
                publish_status(&self.status, snapshot.clone());
            }
            let _ = pending.reply.send(result.map(|_| snapshot).map_err(|_| {
                if pending.discarding {
                    "The ride could not be discarded. Your recording was retained."
                } else {
                    "The activity could not be deleted. Only saved rides can be deleted; retry when storage is available."
                }.into()
            }));
        }
        if let Some(mut start) = self.starting.take_if(|start| start.task.is_finished()) {
            let (result, _) = self.complete_task(&mut start.task, &mut now).await;
            let cancelled = start.cancellation_reason(&self.wake);
            let created = matches!(result, Ok(StartPreparation::Created));
            let kind = if result.is_err() {
                ErrorKind::Storage
            } else {
                ErrorKind::Internal
            };
            let result = match result {
                Err(cause) if self.store.as_ref().is_none() => Err(match cause {
                    StoreError::Busy => "Ride didn’t start. Close any other open copy of Spinbert, then try Start ride again.",
                    StoreError::Full => "Ride didn’t start. Free some disk space, then try Start ride again.",
                    StoreError::UnsupportedVersion(_) => "Ride didn’t start. Update Spinbert to open this ride library.",
                    _ => "Ride didn’t start. Check that your ride library is writable, then try Start ride again.",
                }.into()),
                Err(cause) => Err(format!("Recording storage failed: {cause:?}.")),
                Ok(StartPreparation::Opened(store, initial)) => {
                    self.body_weight_kg = initial.body_weight_kg;
                    apply_sources(&mut self.capture, initial.sources, now).expect("idle capture and validated sources");
                    assert!(self.store.opened.set(store).is_ok(), "only the recording actor opens storage");
                    self.recovered = initial.recovered;
                    self.reload_wheel_settings(now, false);
                    if matches!(self.error, Some((ErrorKind::Storage, _))) {
                        self.error = None;
                    }
                    if let Some(reason) = cancelled {
                        Err(reason.to_string())
                    } else {
                        start.task = self.store.prepare_start(&start.activity_id, start.start_utc_ms);
                        self.starting = Some(start);
                        return now;
                    }
                }
                Ok(StartPreparation::Created) => {
                    self.start_utc_patch = i64::try_from(now.saturating_sub(start.requested_at_ms))
                        .ok()
                        .and_then(|delay| start.start_utc_ms.checked_add(delay));
                    self.capture
                        .start(start.activity_id, now)
                        .expect("validated new activity and monotonic actor clock");
                    self.workout = workout::Owner::default();
                    self.workout
                        .publish(&self.input, self.capture.recording().state());
                    self.blocked = false;
                    self.last_commit = now;
                    self.finish_utc = None;
                    if let Some(reason) = cancelled.or_else(|| {
                        self.start_utc_patch
                            .is_none()
                            .then_some("Recording start timestamp is invalid.")
                    }) {
                        let _ = self.capture.interrupt(now);
                        Err(reason.to_string())
                    } else {
                        self.wake.clear_pause();
                        let retained =
                            self.input
                                .control
                                .lock()
                                .map_err(|_| ())
                                .and_then(|mut control| {
                                    control.observe(now, |at| self.wake.accepts(at) && !replacing);
                                    control.capture_baseline(&mut self.capture).map_err(|_| ())
                                });
                        if retained.is_err() {
                            let _ = self.capture.interrupt(now);
                            Err("Trainer state at recording start could not be retained.".into())
                        } else {
                            Ok(())
                        }
                    }
                }
            };
            self.error = result.as_ref().err().map(|message| (kind, message.clone()));
            let snapshot = self.projected();
            publish_status(&self.status, snapshot.clone());
            if start.reply.send(result.map(|_| snapshot.clone())).is_err()
                && created
                && self.capture.recording().state() == RecordingState::Recording
            {
                // The caller can disappear after the cancellation check but before reply delivery.
                let _ = self.capture.interrupt(now);
                self.error = Some((
                    ErrorKind::Internal,
                    "Recording start caller disconnected before acknowledgement.".into(),
                ));
            }
            if !created {
                for reply in self.finish_replies.drain(..) {
                    let _ = reply.send(Ok(snapshot.clone()));
                }
            }
        }
        now
    }
}
