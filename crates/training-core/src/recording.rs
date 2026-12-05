//! Recording lifecycle, independent of device connection and storage I/O.
//! The host supplies continuous elapsed time and unique activity IDs.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordingState {
    #[default]
    Idle,
    Recording,
    Paused,
    Finishing,
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingError {
    InvalidTransition,
    InvalidActivityId,
    ClockWentBackwards,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingEventKind {
    Started,
    Paused,
    Resumed,
    Gap,
    FinishRequested,
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordingSnapshot {
    pub activity_id: Option<String>,
    pub state: RecordingState,
    pub elapsed_ms: u64,
    pub active_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingEvent {
    pub kind: RecordingEventKind,
    pub snapshot: RecordingSnapshot,
}

#[derive(Debug, Clone, Default)]
pub struct Recording {
    snapshot: RecordingSnapshot,
    now_ms: u64,
}

impl Recording {
    pub fn snapshot(&self) -> RecordingSnapshot {
        self.snapshot.clone()
    }
    pub fn state(&self) -> RecordingState {
        self.snapshot.state
    }

    pub(crate) fn capturing(&self) -> bool {
        matches!(
            self.snapshot.state,
            RecordingState::Recording | RecordingState::Paused
        )
    }

    /// Check a proposed start before the host reserves storage for it.
    pub fn validate_start(&self, activity_id: &str, now_ms: u64) -> Result<(), RecordingError> {
        if !matches!(
            self.snapshot.state,
            RecordingState::Idle | RecordingState::Completed | RecordingState::Interrupted
        ) {
            return Err(RecordingError::InvalidTransition);
        }
        if activity_id.trim().is_empty()
            || self.snapshot.activity_id.as_deref() == Some(activity_id)
        {
            return Err(RecordingError::InvalidActivityId);
        }
        if now_ms < self.now_ms {
            return Err(RecordingError::ClockWentBackwards);
        }
        Ok(())
    }

    pub fn start(
        &mut self,
        activity_id: String,
        now_ms: u64,
    ) -> Result<RecordingEvent, RecordingError> {
        self.validate_start(&activity_id, now_ms)?;
        self.now_ms = now_ms;
        self.snapshot = RecordingSnapshot {
            activity_id: Some(activity_id),
            state: RecordingState::Recording,
            elapsed_ms: 0,
            active_ms: 0,
        };
        Ok(self.event(RecordingEventKind::Started))
    }

    pub fn tick(&mut self, now_ms: u64) -> Result<(), RecordingError> {
        let delta = now_ms
            .checked_sub(self.now_ms)
            .ok_or(RecordingError::ClockWentBackwards)?;
        if self.capturing() {
            self.snapshot.elapsed_ms += delta;
            if self.snapshot.state == RecordingState::Recording {
                self.snapshot.active_ms += delta;
            }
        }
        self.now_ms = now_ms;
        Ok(())
    }

    pub fn pause(&mut self, now_ms: u64) -> Result<RecordingEvent, RecordingError> {
        if self.snapshot.state != RecordingState::Recording {
            return Err(RecordingError::InvalidTransition);
        }
        self.tick(now_ms)?;
        self.snapshot.state = RecordingState::Paused;
        Ok(self.event(RecordingEventKind::Paused))
    }

    pub fn resume(&mut self, now_ms: u64) -> Result<RecordingEvent, RecordingError> {
        if self.snapshot.state != RecordingState::Paused {
            return Err(RecordingError::InvalidTransition);
        }
        self.tick(now_ms)?;
        self.snapshot.state = RecordingState::Recording;
        Ok(self.event(RecordingEventKind::Resumed))
    }

    /// Device/clock discontinuities do not implicitly pause recording.
    pub fn gap(&mut self, now_ms: u64) -> Result<RecordingEvent, RecordingError> {
        if !self.capturing() {
            return Err(RecordingError::InvalidTransition);
        }
        self.tick(now_ms)?;
        Ok(self.event(RecordingEventKind::Gap))
    }

    /// Repeated finish intent is harmless. The host drains and commits before acknowledgment.
    pub fn finish(&mut self, now_ms: u64) -> Result<Option<RecordingEvent>, RecordingError> {
        if matches!(
            self.snapshot.state,
            RecordingState::Finishing | RecordingState::Completed
        ) {
            return Ok(None);
        }
        if !self.capturing() {
            return Err(RecordingError::InvalidTransition);
        }
        self.tick(now_ms)?;
        self.snapshot.state = RecordingState::Finishing;
        Ok(Some(self.event(RecordingEventKind::FinishRequested)))
    }

    /// A failed write simply leaves Finishing retryable. Old activity acknowledgments are ignored.
    pub fn committed(&mut self, activity_id: &str) -> Option<RecordingEvent> {
        if self.snapshot.state != RecordingState::Finishing
            || self.snapshot.activity_id.as_deref() != Some(activity_id)
        {
            return None;
        }
        self.snapshot.state = RecordingState::Completed;
        Some(self.event(RecordingEventKind::Completed))
    }

    pub fn interrupt(&mut self, now_ms: u64) -> Result<RecordingEvent, RecordingError> {
        if !matches!(
            self.snapshot.state,
            RecordingState::Recording | RecordingState::Paused | RecordingState::Finishing
        ) {
            return Err(RecordingError::InvalidTransition);
        }
        self.tick(now_ms)?;
        self.snapshot.state = RecordingState::Interrupted;
        Ok(self.event(RecordingEventKind::Interrupted))
    }

    fn event(&self, kind: RecordingEventKind) -> RecordingEvent {
        RecordingEvent {
            kind,
            snapshot: self.snapshot(),
        }
    }
}
