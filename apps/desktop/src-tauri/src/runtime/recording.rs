use super::*;

impl SessionRuntime {
    pub(super) async fn recording_action(
        &self,
        action: Action,
    ) -> Result<RecordingStatus, AppError> {
        self.recording_action_for_ride(action, None).await
    }
    pub(crate) async fn recording_action_for_ride(
        &self,
        action: Action,
        seen_ride: Option<String>,
    ) -> Result<RecordingStatus, AppError> {
        let service = self
            .service()?
            .ok_or_else(|| AppError::new(ErrorCode::Storage, "Recording storage is not ready."))?;
        let result = service
            .action_for_ride(action, seen_ride)
            .await
            .map_err(|message| AppError::new(ErrorCode::Storage, message));
        let mut state = self.lock()?;
        state.recording_error = result.as_ref().err().cloned();
        state.publish();
        result
    }
    pub async fn finish_recording(&self) -> Result<RecordingStatus, AppError> {
        let active_id = self
            .service()?
            .map(|service| service.status())
            .filter(|status| matches!(status.state.as_str(), "recording" | "paused" | "finishing"))
            .and_then(|status| status.activity_id);
        let saved = self
            .recording_action(Action::Finish {
                end_utc_ms: utc_ms()?,
            })
            .await?;
        if let Some(strava) = self.strava.get()
            && active_id.is_some()
            && active_id == saved.activity_id
        {
            strava.enqueue(&saved);
        }
        Ok(saved)
    }
}

#[tauri::command]
pub async fn start_recording(
    activity_id: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    #[cfg(mobile)]
    let _admission = runtime.admit_local_ride().await?;
    runtime
        .recording_action(Action::Start {
            activity_id,
            start_utc_ms: utc_ms()?,
        })
        .await
}
#[tauri::command]
pub async fn pause_recording(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    runtime.recording_action(Action::Pause).await
}
#[tauri::command]
pub async fn resume_recording(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    runtime.recording_action(Action::Resume).await
}
#[tauri::command]
pub async fn finish_recording(
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    runtime.finish_recording().await
}

#[tauri::command]
pub async fn discard_recording(
    activity_id: String,
    runtime: tauri::State<'_, Arc<SessionRuntime>>,
) -> Result<RecordingStatus, AppError> {
    runtime
        .recording_action(Action::Discard { activity_id })
        .await
}

#[cfg(test)]
mod tests;
