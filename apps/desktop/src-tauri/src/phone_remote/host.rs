//! Main-window IPC. Only the native server can redeem an authenticated, outstanding command.
use super::{
    server::{Change, Server},
    *,
};
use crate::{
    dto::{AppError, ErrorCode},
    runtime::{self, SessionRuntime},
};
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};
use tauri::{Emitter, Manager, State};

pub(crate) type Host = OnceLock<Result<Arc<Server>, &'static str>>;

pub(crate) async fn start(app: tauri::AppHandle, runtime: &SessionRuntime, directory: PathBuf) {
    let server = if let Ok(Some(service)) = runtime.service()
        && let Some(store) = service.store.as_ref()
    {
        let fence = service.control_fence();
        let notify = app.clone();
        let dispatch = app.clone();
        let check = app.clone();
        Server::new(
            store.clone(),
            directory,
            move || {
                let _ = notify.emit_to("main", "phone-settings", ());
            },
            move |request| dispatch.emit_to("main", "phone-command", &request).is_ok(),
            move || check.state::<AtomicU8>().load(Ordering::SeqCst) != 0,
            move || fence.awake_epoch(),
        )
        .await
    } else {
        Err("Restart Spinbert after local training storage is available.")
    };
    if let Ok(server) = &server {
        tauri::async_runtime::spawn(server.clone().monitor());
    }
    let _ = app.state::<Host>().set(server);
    let _ = app.emit_to("main", "phone-settings", ());
}
fn server(host: &Host) -> Result<&Arc<Server>, &'static str> {
    host.get()
        .ok_or("Starting local training storage.")?
        .as_ref()
        .map_err(|e| *e)
}
#[tauri::command]
pub(crate) async fn phone_settings(host: State<'_, Host>) -> Result<PhoneSettings, &'static str> {
    Ok(server(&host)?.settings().await)
}
#[tauri::command]
pub(crate) async fn configure_phone(
    host: State<'_, Host>,
    change: Change,
) -> Result<(), &'static str> {
    server(&host)?.configure(change).await
}
#[tauri::command]
pub(crate) fn publish_phone_status(
    host: State<'_, Host>,
    status: PhoneStatus,
) -> Result<(), &'static str> {
    server(&host)?.status(status);
    Ok(())
}
#[tauri::command]
pub(crate) async fn phone_result(
    host: State<'_, Host>,
    id: String,
    result: PhoneResult,
) -> Result<(), &'static str> {
    server(&host)?.result(&id, result).await;
    Ok(())
}
#[tauri::command]
pub(crate) async fn apply_phone_command(
    host: State<'_, Host>,
    runtime: State<'_, Arc<SessionRuntime>>,
    id: String,
    generation: Option<String>,
    edit_revision: Option<String>,
) -> Result<(), AppError> {
    let error = |message| AppError::new(ErrorCode::Cancelled, message);
    let (command, revoked) = server(&host)
        .map_err(error)?
        .claim(&id)
        .await
        .map_err(error)?;
    let execute = async {
        match command {
            PhoneCommand::Pause { seen_ride } => runtime
                .recording_action_for_ride(crate::recording_service::Action::Pause, Some(seen_ride))
                .await
                .map(drop),
            PhoneCommand::Resume { seen_ride } => runtime
                .recording_action_for_ride(
                    crate::recording_service::Action::Resume,
                    Some(seen_ride),
                )
                .await
                .map(drop),
            PhoneCommand::Power { delta, seen_target } => runtime::manual_control::nudge_power(
                runtime,
                generation.ok_or_else(|| error("Trainer control is not ready."))?,
                delta,
                Some(seen_target),
                edit_revision.ok_or_else(|| error("Wait for trainer Stop confirmation."))?,
            )
            .await
            .map(drop),
            PhoneCommand::NextInterval { seen_interval } => {
                runtime::workout_execution::workout_action(
                    runtime,
                    runtime::workout_execution::WorkoutCommand::Next {
                        execution_id: seen_interval.execution_id,
                        revision: seen_interval.revision,
                        seen_interval: Some(seen_interval.ordinal),
                    },
                )
                .await
                .map(drop)
            }
        }
    };
    tokio::select! {
        biased;
        _ = revoked => Err(error("Phone command expired.")),
        result = execute => result,
    }
}
