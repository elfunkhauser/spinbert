use super::*;

impl Actor {
    pub(super) fn storage_busy(&self) -> bool {
        self.starting.is_some()
            || self.deleting.is_some()
            || self.wheel_write.is_some()
            || self.source_write.is_some()
    }

    pub(super) fn discard_pending(&self) -> bool {
        self.deleting
            .as_ref()
            .is_some_and(|pending| pending.discarding)
    }

    pub(super) fn update_workout_for_recording(
        &mut self,
        now: u64,
        intent: training_core::workout::WorkoutIntent<'_>,
    ) {
        self.workout.cancel_preparation();
        let _ = self.capture.advance(now);
        if let Err(reason) = self
            .workout
            .update(&mut self.capture, &self.input, now, intent)
        {
            self.error = Some((ErrorKind::TrainerControl, reason));
        }
    }

    pub(super) fn handle_command(
        &mut self,
        command: Command,
        mut now: u64,
        replacing: bool,
    ) -> u64 {
        match command {
            Command::Workout(request) => self.handle_workout_request(request, now),
            Command::ControlRequest(request) => {
                self.handle_control_request(request, now, replacing)
            }
            Command::ExitStop(intent) => {
                if let Ok(mut control) = self.input.control.lock() {
                    control.observe(now, |at| self.wake.accepts(at) && !replacing);
                    let _ = control.lifecycle_stop(&intent, &self.input.fence, now);
                }
            }
            Command::Control(event, connect) => {
                self.handle_control_event(event, connect, now, replacing)
            }
            Command::Restore(request) => self.handle_restore(request, now),
            Command::Nudge(_) => unreachable!("nudge is resolved before command handling"),
            Command::Source(source_event) => {
                let at = match &source_event {
                    SourceInput::Connected { at_ms, .. }
                    | SourceInput::Data { at_ms, .. }
                    | SourceInput::Disconnected { at_ms, .. } => *at_ms,
                };
                let effective = at.max(self.capture.now_ms());
                let result = if !self.wake.accepts(at) {
                    Ok(())
                } else if at > now || self.capture.advance(effective).is_err() {
                    Err(())
                } else {
                    match source_event {
                        SourceInput::Connected {
                            source,
                            generation,
                            at_ms: _,
                        } => {
                            if self
                                .capture
                                .sources()
                                .generation(&source)
                                .is_some_and(|g| generation <= g)
                            {
                                Ok(())
                            } else {
                                let wheel_source =
                                    matches!(source.channel, Channel::Csc | Channel::CyclingPower);
                                self.capture
                                    .connect_source(source.clone(), generation, effective)
                                    .map_err(|_| ())
                                    .and_then(|()| {
                                        if wheel_source {
                                            self.capture
                                                .set_circumference(&source, None, effective)
                                                .map_err(|_| ())?;
                                            if self.restoring.is_none()
                                                && let Some(activity_store) = self.store.as_ref()
                                            {
                                                let read = WheelRead::load(
                                                    activity_store.clone(),
                                                    &source,
                                                    generation,
                                                    at,
                                                );
                                                if let Some(old) =
                                                    self.wheel_reads.insert(source, read)
                                                {
                                                    old.task.abort();
                                                }
                                            }
                                        }
                                        Ok(())
                                    })
                            }
                        }
                        SourceInput::Data {
                            source,
                            generation,
                            at_ms,
                            measurement,
                        } => self
                            .capture
                            .receive_at(&source, generation, at_ms, effective, &measurement)
                            .map_err(|_| ()),
                        SourceInput::Disconnected {
                            device_id,
                            generation,
                            at_ms: _,
                        } => {
                            abort_wheel_reads(&mut self.wheel_reads, &device_id, Some(generation));
                            let mut result = Ok(());
                            for channel in [
                                Channel::Ftms,
                                Channel::HeartRate,
                                Channel::CyclingPower,
                                Channel::Csc,
                            ] {
                                if let Err(error) = self.capture.disconnect_source(
                                    &SourceId {
                                        device_id: device_id.clone(),
                                        channel,
                                    },
                                    generation,
                                    effective,
                                ) && error != training_core::capture::CaptureError::Source
                                {
                                    result = Err(());
                                }
                            }
                            result
                        }
                    }
                };
                if result.is_err()
                    && matches!(
                        self.capture.recording().state(),
                        RecordingState::Recording | RecordingState::Paused
                    )
                {
                    let _ = self.capture.interrupt(now);
                    self.error = Some((
                        ErrorKind::Internal,
                        "Recording interrupted: input time or buffer discontinuity.".into(),
                    ));
                }
            }
            Command::Action(action, requested_at_ms, resume_revision, seen_ride, reply) => {
                if reply.is_closed() && matches!(action, Action::Pause | Action::Resume) {
                    return now;
                }
                if let Some(seen_ride) = seen_ride {
                    let ride = self.capture.recording().snapshot();
                    if ride.activity_id.as_deref() != Some(seen_ride.as_str())
                        || !matches!(
                            ride.state,
                            RecordingState::Recording | RecordingState::Paused
                        )
                    {
                        let _ = reply.send(Err(
                            "The ride changed. Check the current ride and retry.".into(),
                        ));
                        return now;
                    }
                }
                if matches!(
                    (&action, self.capture.recording().state()),
                    (Action::Pause, RecordingState::Paused)
                        | (Action::Resume, RecordingState::Recording)
                ) && !self.discard_pending()
                {
                    let _ = reply.send(Ok(self.projected()));
                    return now;
                }
                let changing_ride_during_discard = self.discard_pending()
                    && matches!(
                        action,
                        Action::Start { .. }
                            | Action::Pause
                            | Action::Resume
                            | Action::Finish { .. }
                    );
                let discarding = matches!(action, Action::Discard { .. });
                let updates_workout_status =
                    discarding || matches!(action, Action::Pause | Action::Resume);
                let reply_closed = reply.is_closed();
                let mut reply = Some(reply);
                let mut finish = false;
                let result = if changing_ride_during_discard {
                    Err("A ride discard is still pending.".into())
                } else if self.input.exiting.load(Ordering::SeqCst)
                    && !matches!(&action, Action::Pause | Action::Finish { .. })
                {
                    Err("The app is closing. Cancel closing before changing training.".into())
                } else if self.restoring.is_some()
                    && matches!(
                        &action,
                        Action::Start { .. }
                            | Action::Delete { .. }
                            | Action::Discard { .. }
                            | Action::Circumference { .. }
                    )
                {
                    Err("A backup restore is still pending. Retry after it completes.".into())
                } else if matches!(
                    &action,
                    Action::Circumference { .. } | Action::Delete { .. }
                ) && (self.starting.is_some() || self.workout.preparing())
                {
                    Err("Recording start is still preparing. Retry after it completes.".into())
                } else {
                    match action {
                    Action::SpeedPreference(enabled) => {
                        self.virtual_speed = enabled;
                        self.update_speed(now).map_err(|_| "Could not update speed preference.".into())
                    }
                    Action::BodyWeight(weight) => {
                        self.body_weight_kg = weight;
                        self.update_speed(now).map_err(|_| "Could not update virtual speed weight.".into())
                    }
                    Action::Circumference { device_id, value } => {
                        if self.wheel_write.is_some() {
                            Err("A wheel setting is still being saved. Retry after it completes.".into())
                        } else if reply_closed {
                            Err("Wheel setting request is no longer active.".into())
                        } else if !self.capture.sources().wheel_settings().any(|(id, _, observed)| id.device_id == device_id && observed) {
                            Err("Connect a sensor and wait for an observed wheel measurement before configuring its circumference.".into())
                        } else if let Some(activity_store) = self.store.as_ref() {
                            let writer = activity_store.clone();
                            let id = device_id.clone();
                            self.wheel_write = Some(WheelWrite {
                                task: tokio::spawn(async move { writer.set_circumference(id, value).await }),
                                device_id, value, requested_at_ms,
                                reply: reply.take().unwrap(),
                            });
                            Ok(())
                        } else {
                            Err("Local storage is unavailable; wheel settings cannot be saved.".into())
                        }
                    }
                    Action::Delete { activity_id } | Action::Discard { activity_id } => {
                        let snapshot = self.capture.recording().snapshot();
                        if discarding && (snapshot.activity_id.as_deref() != Some(activity_id.as_str())
                            || !matches!(snapshot.state, RecordingState::Recording | RecordingState::Paused))
                        {
                            Err("Only the current active ride can be discarded.".into())
                        } else if !discarding && self.input.control.lock().is_ok_and(|control| control.history.concerns(&activity_id)) {
                            Err("Trainer command history for this ride is still pending. Retry after it is saved.".into())
                        } else if self.deleting.is_some() {
                            Err("An activity deletion is still pending. Retry after it completes.".into())
                        } else if reply_closed {
                            Err("Activity deletion request is no longer active.".into())
                        } else if !discarding && snapshot.activity_id.as_deref() == Some(activity_id.as_str())
                            && (matches!(
                                snapshot.state,
                                RecordingState::Recording
                                    | RecordingState::Paused
                                    | RecordingState::Finishing
                            ) || self.has_unsaved())
                        {
                            Err("This recording is still active or unsaved. Finish saving before deleting it.".into())
                        } else if discarding && snapshot.state == RecordingState::Recording
                            && self.capture.pause(now).is_err()
                        {
                            Err("The ride could not be paused for discard.".into())
                        } else if let Some(activity_store) = self.store.as_ref() {
                            let writer = activity_store.clone();
                            let id = activity_id.clone();
                            if discarding {
                                self.update_workout_for_recording(now, training_core::workout::WorkoutIntent::Pause(
                                    training_core::workout::PauseReason::Recording,
                                ));
                            }
                            self.deleting = Some(DeleteFlight {
                                task: tokio::spawn(async move {
                                    if discarding { writer.discard_recording(id).await }
                                    else { writer.delete_activity(id).await }
                                }),
                                activity_id,
                                discarding,
                                reply: reply.take().unwrap(),
                            });
                            Ok(())
                        } else {
                            Err("Local storage is unavailable. Your saved data has not been changed.".into())
                        }
                    }

                    Action::Preference { .. } | Action::ForgetSourceDevice(_) => {
                        let forgetting = matches!(action, Action::ForgetSourceDevice(_));
                        let current = METRICS.map(|m| self.capture.sources().preferences(m).first().cloned());
                        let mut sources = current.clone();
                        match action {
                            Action::Preference { metric, source } => sources[metric as usize] = source,
                            Action::ForgetSourceDevice(id) => {
                                for choice in &mut sources {
                                    choice.take_if(|s| s.device_id == id);
                                }
                            }
                            _ => unreachable!(),
                        }
                        if self.source_write.is_some() {
                            Err("A source choice is being saved. Retry after it completes.".into())
                        } else if current == sources && (!forgetting || self.store.as_ref().is_some()) {
                            self.capture.advance(now).map_err(|_| "Source selection could not advance.".to_string())
                        } else if self.restoring.is_some() {
                            Err("Wait for the backup restore before changing sources.".into())
                        } else if let Some(writer) = self.store.as_ref().cloned() {
                            let saved = sources.clone();
                            self.source_write = Some(SourceWrite {
                                task: tokio::spawn(async move { writer.save_metric_sources(saved).await }),
                                sources,
                                reply: reply.take().unwrap(),
                            });
                            Ok(())
                        } else {
                            Err("Local storage is unavailable. The source choice could not be saved.".into())
                        }
                    }
                    Action::Start {
                        activity_id,
                        start_utc_ms,
                    } => {
                        if reply_closed {
                            Err("Recording start request is no longer active.".into())
                        } else if !self.wake.accepts(requested_at_ms) {
                            Err("Start was requested before system sleep. Start the ride again when ready.".into())
                        } else if self.deleting.as_ref().is_some_and(|pending| pending.activity_id == activity_id) {
                            Err("This activity is still being deleted. Retry after deletion completes.".into())
                        } else if self.starting.is_some() || self.workout.busy() {
                            Err("Recording or workout start is already active.".into())
                        } else if self.has_unsaved()
                        {
                            Err("Previous recording is still unsaved.".into())
                        } else if self.capture.recording().validate_start(&activity_id, now).is_err() {
                            Err("Recording cannot start with this activity ID or in its current state.".into())
                        } else {
                            self.starting = Some(StartFlight {
                                task: self.store.prepare_start(&activity_id, start_utc_ms),
                                activity_id, start_utc_ms, requested_at_ms,
                                reply: reply.take().unwrap(), cancelled: false,
                            });
                            Ok(())
                        }
                    }
                    Action::Pause => {
                        if let Some(start) = &mut self.starting {
                            start.cancelled = true;
                            Ok(())
                        } else if self.workout.preparing() {
                            self.workout.cancel_preparation();
                            Ok(())
                        } else {
                            self.capture
                                .pause(now)
                                .map(|()| {
                                    self.update_workout_for_recording(
                                        now,
                                        training_core::workout::WorkoutIntent::Pause(
                                            training_core::workout::PauseReason::Recording,
                                        ),
                                    );
                                })
                                .map_err(|_| "Recording cannot pause.".into())
                        }
                    }
                    Action::Resume if reply_closed => Err("Ride Resume request is no longer active.".into()),
                    Action::Resume if !self.wake.may_resume(requested_at_ms, now, &self.capture) =>
                        Err("Reconnect your sensors using Disconnect then Connect, wait for fresh measurements, then resume.".into()),
                    Action::Resume => self.capture.resume(now)
                        .map_err(|_| "Recording cannot resume.".to_string())
                        .map(|()| {
                            self.wake.clear_pause();
                            if !self.blocked
                                && let Err(reason) = self.workout.resume_with_ride(
                                    resume_revision, requested_at_ms, &mut self.capture, &self.input, &self.wake, now,
                                )
                            {
                                self.error = Some((ErrorKind::TrainerControl, reason));
                            }
                        }),
                    Action::Finish { end_utc_ms } => {
                        if let Some(start) = &mut self.starting {
                            start.cancelled = true;
                            finish = true;
                            Ok(())
                        } else if self.workout.preparing() && matches!(self.capture.recording().state(),RecordingState::Idle|RecordingState::Completed) { self.workout.cancel_preparation(); finish=true; Ok(())
                        } else if matches!(self.capture.recording().state(), RecordingState::Idle | RecordingState::Completed) {
                            Ok(())
                        } else if self.capture.recording().state()
                            == RecordingState::Interrupted
                        {
                            if !self.capture.samples().is_empty() || !self.capture.events().is_empty() {
                                finish = true;
                                self.blocked = false;
                            }
                            Ok(())
                        } else {
                            let result = self.capture.finish_with(now, |capture| {
                                self.workout.cancel_preparation();
                                if let Err(reason) = self.workout.update(
                                    capture, &self.input, capture.now_ms(), training_core::workout::WorkoutIntent::Stop,
                                ) {
                                    self.error = Some((ErrorKind::TrainerControl, reason));
                                }
                            });
                            match result {
                                Ok(()) => {
                                    finish = true;
                                    self.blocked = false;
                                    self.finish_utc.get_or_insert(end_utc_ms);
                                    Ok(())
                                }
                                Err(_) => Err("Recording cannot finish; saved position remains unchanged.".into()),
                            }
                        }
                    }
                }
                };
                let _ = self.observe_wake(&mut now);
                if updates_workout_status {
                    self.workout
                        .publish(&self.input, self.capture.recording().state());
                }
                if let Some(reply) = reply {
                    if finish && result.is_ok() {
                        if self.finish_replies.len() < 16 {
                            self.finish_replies.push(reply);
                        } else {
                            let _ = reply.send(Err("Finish request queue full.".into()));
                        }
                    } else {
                        let snapshot = self.projected();
                        publish_status(&self.status, snapshot.clone());
                        let _ = reply.send(result.map(|_| snapshot));
                    }
                }
            }
        }
        now
    }
}
