use super::*;

/// A host-prepared control connection. This is evidence, never permission to actuate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkoutDeviceBinding {
    execution_id: String,
    device_id: String,
    generation: u64,
}
impl WorkoutDeviceBinding {
    pub fn new(
        execution_id: String,
        device_id: String,
        generation: u64,
    ) -> Result<Self, CaptureError> {
        crate::workout::check_id(&execution_id).map_err(|_| CaptureError::Lifecycle)?;
        crate::workout::check_id(&device_id).map_err(|_| CaptureError::Source)?;
        if generation == 0 {
            return Err(CaptureError::Source);
        }
        Ok(Self {
            execution_id,
            device_id,
            generation,
        })
    }
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
    pub fn device_id(&self) -> &str {
        &self.device_id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
}
impl Capture {
    /// Queue a prepared connection in the same acknowledged stream as all other events.
    pub fn prepare_workout_binding(
        &mut self,
        binding: WorkoutDeviceBinding,
    ) -> Result<u64, CaptureError> {
        if self.recording.state() != RecordingState::Recording {
            return Err(CaptureError::Lifecycle);
        }
        self.event(CaptureEvent::WorkoutBinding {
            at_ms: self.last_ms,
            binding,
        })?;
        Ok(self.event_sequence)
    }
    pub fn persisted_event_sequence(&self) -> u64 {
        self.persisted_event
    }
}
