//! Desktop-owned persistence; training logic remains in training-core.
#[cfg(test)]
pub(crate) mod test_support;

pub mod storage;

pub mod control_dispatch;
pub mod control_io;
pub mod recording_service;

pub mod activity_export;
mod csv_export;
pub mod fit_export;
mod tcx_export;

mod lifecycle;

pub mod file_export;

pub use lifecycle::ElapsedClock;

pub mod workout_document;

pub mod workout_preflight;

pub mod workout_context;

pub mod trainer_command;

pub mod workout_status;

pub mod workout_conversion;
pub mod workout_fit;
pub mod workout_zwo;

extern crate self as training_desktop;

#[cfg(target_os = "android")]
mod android;
mod ble;
mod compatibility;
mod dto;
mod inspection;
mod latency;
mod phone_remote;
mod runtime;
mod sensors;
mod simulator;

use std::sync::atomic::{AtomicU8, Ordering};
use tauri::Manager;

const UPDATING: u8 = 3;

async fn prepare_shutdown<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    restarting: bool,
) -> Result<bool, &'static str> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

    let installing = cfg!(windows) && restarting;
    let closing = app.state::<AtomicU8>();
    closing
        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
        .map_err(|_| "Shutdown is already in progress.")?;
    #[cfg(desktop)]
    if let Some(host) = app.try_state::<phone_remote::host::Host>()
        && let Some(Ok(server)) = host.get()
    {
        server.closing().await;
    }
    let runtime = app.state::<std::sync::Arc<runtime::SessionRuntime>>();
    let clean = loop {
        let warning = match runtime.finish_for_exit().await {
            Err(error) => error,
            Ok(()) => match runtime.disconnect_after_reset().await {
                Ok(()) => break true,
                Err(error) => {
                    eprintln!(
                        "Device disconnection failed during shutdown: {}",
                        error.message
                    );
                    runtime::ExitError::Disconnect
                }
            },
        };
        let (title, message, quit_label) = warning.warning();
        if installing {
            runtime.cancel_exit();
            closing.store(0, Ordering::SeqCst);
            return Err(title);
        }
        let (send, result) = tokio::sync::oneshot::channel();
        let buttons = if warning == runtime::ExitError::Reset {
            MessageDialogButtons::YesNoCancelCustom(
                "Retry reset".into(),
                quit_label.into(),
                "Stay".into(),
            )
        } else {
            MessageDialogButtons::OkCancelCustom(quit_label.into(), "Stay".into())
        };
        app.dialog()
            .message(message)
            .title(title)
            .buttons(buttons)
            .show_with_result(move |choice| {
                let _ = send.send(choice);
            });
        match result.await {
            Ok(MessageDialogResult::Custom(label)) if label == "Retry reset" => continue,
            Ok(MessageDialogResult::Custom(label)) if label == quit_label => {
                let result = if warning == runtime::ExitError::Reset {
                    runtime.disconnect_after_reset().await
                } else {
                    runtime.disconnect().await
                };
                if let Err(error) = result {
                    eprintln!(
                        "Device disconnection failed during forced shutdown: {}",
                        error.message
                    );
                }
                break false;
            }
            _ => {
                runtime.cancel_exit();
                closing.store(0, Ordering::SeqCst);
                return Err("Shutdown cancelled.");
            }
        }
    };
    closing.store(if installing { UPDATING } else { 2 }, Ordering::SeqCst);
    Ok(clean)
}

#[cfg(target_os = "macos")]
#[tauri::command]
async fn restart_after_update(app: tauri::AppHandle) -> Result<(), &'static str> {
    if prepare_shutdown(&app, true).await? {
        app.request_restart();
    } else {
        app.exit(0);
    }
    Ok(())
}

#[cfg(windows)]
#[tauri::command]
async fn set_update_installing(
    app: tauri::AppHandle,
    installing: bool,
) -> Result<(), &'static str> {
    if installing {
        prepare_shutdown(&app, true).await?;
    } else {
        // Tauri only returns to the app if it fails to launch the installer.
        let closing = app.state::<AtomicU8>();
        closing
            .compare_exchange(UPDATING, 1, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "No update installation is in progress.")?;
        app.state::<std::sync::Arc<runtime::SessionRuntime>>()
            .cancel_exit();
        closing.store(0, Ordering::SeqCst);
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(mobile)]
    let simulate = option_env!("SPINBERT_SIMULATE") == Some("1")
        || option_env!("TAURI_SPINBERT_SIMULATE") == Some("1");
    #[cfg(desktop)]
    let simulate = args.iter().any(|arg| arg == "--simulate");
    let simulated = cfg!(debug_assertions) && simulate;
    #[cfg(desktop)]
    if let [_, flag, value] = args.as_slice()
        && flag == "--open-strava-sign-in"
    {
        let opened = runtime::strava::authorization_url(value)
            .is_ok_and(|url| tauri_plugin_opener::open_url(url.as_str(), None::<&str>).is_ok());
        std::process::exit(if opened { 0 } else { 1 });
    }
    let runtime = runtime::SessionRuntime::new(simulated);
    if cfg!(debug_assertions)
        && let Some(pair) = args.windows(2).find(|pair| pair[0] == "--measure-latency")
    {
        runtime
            .measure_latency(pair[1].clone().into())
            .expect("latency report must be writable");
    }
    let inspection = if cfg!(debug_assertions) {
        args.windows(2)
            .find(|pair| matches!(pair[0].as_str(), "--inspect-ftms" | "--inspect-input"))
            .map(|pair| (pair[0].clone(), pair[1].clone()))
    } else {
        None
    };
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .manage(runtime)
        .manage(AtomicU8::new(0));
    #[cfg(desktop)]
    let builder = builder.manage(phone_remote::host::Host::new());
    #[cfg(mobile)]
    let builder = builder
        .append_invoke_initialization_script(";window.spinbertMobile = true;")
        .manage(phone_remote::mobile::Host::default())
        .plugin(tauri_plugin_barcode_scanner::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_fs::init());
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    #[cfg(target_os = "macos")]
    let builder = builder.on_menu_event(|app, event| {
        if event.id().as_ref() == "quit_training" {
            app.exit(0);
        }
    });
    builder
        .invoke_handler(tauri::generate_handler![
            #[cfg(all(debug_assertions, desktop))]
            runtime::simulate_trainer_loss,
            #[cfg(target_os = "macos")]
            restart_after_update,
            #[cfg(windows)]
            set_update_installing,
            runtime::workout_execution::prepare_workout,
            runtime::workout_execution::start_workout,
            runtime::workout_execution::workout_action,
            runtime::workout_files::preview_workout_import,
            runtime::workout_files::preview_workout_export,
            runtime::workout_files::apply_workout_file,
            runtime::workouts::preview_workout,
            runtime::workouts::built_in_workouts,
            runtime::workouts::saved_workouts,
            runtime::workouts::saved_workout,
            runtime::workouts::delete_workout,
            runtime::workouts::save_workout,
            runtime::set_metric_source,
            runtime::athlete_settings::athlete_settings,
            runtime::athlete_settings::save_athlete_settings,
            runtime::athlete_settings::set_virtual_speed,
            runtime::dashboard_sections::hidden_dashboard_sections,
            runtime::dashboard_sections::save_hidden_dashboard_sections,
            runtime::dashboard_sections::workout_placement,
            runtime::dashboard_sections::save_workout_placement,
            runtime::dashboard_sections::dashboard_tiles,
            runtime::dashboard_sections::save_dashboard_tiles,
            runtime::manual_control::control_trainer,
            runtime::manual_control::nudge_power,
            runtime::wheel_settings::set_wheel_circumference,
            runtime::recording::start_recording,
            runtime::recording::pause_recording,
            runtime::recording::resume_recording,
            runtime::recording::finish_recording,
            runtime::recording::discard_recording,
            runtime::strava::strava_status,
            runtime::strava::connect_strava,
            runtime::strava::set_strava_automatic,
            runtime::strava::disconnect_strava,
            runtime::history::saved_rides,
            runtime::history::saved_activity,
            runtime::history::ramp_result,
            runtime::history::saved_activity_series,
            runtime::history::saved_comparison,
            runtime::history::weekly_totals,
            runtime::control_history::saved_control_history,
            runtime::control_history::saved_workout_plan,
            runtime::history::delete_activity,
            runtime::diagnostics::device_report,
            runtime::diagnostics::preview_diagnostics,
            runtime::diagnostics::export_diagnostics,
            runtime::storage_transfer::backup_activities,
            runtime::storage_transfer::restore_activities,
            runtime::history::export_activity,
            runtime::scan_devices,
            runtime::remote::connect_remote,
            runtime::remote::disconnect_remote,
            runtime::connect_sensor,
            runtime::foreground::recover_equipment,
            runtime::disconnect_sensor,
            runtime::connect_device,
            #[cfg(desktop)]
            phone_remote::host::phone_settings,
            #[cfg(desktop)]
            phone_remote::host::configure_phone,
            #[cfg(desktop)]
            phone_remote::host::publish_phone_status,
            #[cfg(desktop)]
            phone_remote::host::apply_phone_command,
            #[cfg(desktop)]
            phone_remote::host::phone_result,
            #[cfg(mobile)]
            phone_remote::mobile::laptop_state,
            #[cfg(mobile)]
            phone_remote::mobile::laptop_mode,
            #[cfg(mobile)]
            phone_remote::mobile::pair_laptop,
            #[cfg(mobile)]
            phone_remote::mobile::laptop_command,
            runtime::watch_session,
            runtime::unwatch_session,
            runtime::acknowledge_snapshot,
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            {
                use tauri::menu::{Menu, MenuItem, MenuItemKind};
                let menu = Menu::default(app.handle())?;
                // The macOS predefined Quit calls NSApp.terminate directly, bypassing the save gate.
                if let Some(MenuItemKind::Submenu(application)) = menu.items()?.first() {
                    if let Some(quit) = application.items()?.last() {
                        application.remove(quit)?;
                    }
                    application.append(&MenuItem::with_id(
                        app,
                        "quit_training",
                        format!(
                            "Quit {}",
                            app.config()
                                .product_name
                                .as_deref()
                                .unwrap_or("Training desktop")
                        ),
                        true,
                        Some("CmdOrCtrl+Q"),
                    )?)?;
                }
                app.set_menu(menu)?;
            }

            let record_runtime = app
                .state::<std::sync::Arc<runtime::SessionRuntime>>()
                .inner()
                .clone();
            #[cfg(target_os = "ios")]
            {
                use objc2_foundation::NSNotificationCenter;
                use objc2_ui_kit::{
                    UIApplication, UIApplicationDidBecomeActiveNotification,
                    UIApplicationWillResignActiveNotification,
                };
                let main =
                    objc2::MainThreadMarker::new().ok_or("UIKit setup requires the main thread")?;
                UIApplication::sharedApplication(main).setIdleTimerDisabled(true);
                let center = NSNotificationCenter::defaultCenter();
                // The process-wide center retains these observers for the app lifetime.
                for (name, backgrounded) in unsafe {
                    [
                        (UIApplicationWillResignActiveNotification, true),
                        (UIApplicationDidBecomeActiveNotification, false),
                    ]
                } {
                    let runtime = record_runtime.clone();
                    let handle = app.handle().clone();
                    let callback = block2::RcBlock::new(move |_| {
                        phone_remote::mobile::foreground(&handle, !backgrounded);
                        runtime.set_backgrounded(backgrounded);
                    });
                    // The block captures only thread-safe Rust state.
                    unsafe {
                        center.addObserverForName_object_queue_usingBlock(
                            Some(name),
                            None,
                            None,
                            &callback,
                        );
                    }
                }
            }
            let app_data_dir = app.path().app_data_dir()?;
            record_runtime
                .app_data_dir
                .set(app_data_dir.clone())
                .expect("App data directory already initialized");
            // Isolate packaged simulator acceptance from the owner's activity database.
            let path = if simulated {
                args.windows(2)
                    .find(|pair| pair[0] == "--recording-directory")
                    .map(|pair| std::path::PathBuf::from(&pair[1]))
                    .unwrap_or_else(|| app_data_dir.clone())
            } else {
                app_data_dir.clone()
            };
            let strava = runtime::strava::StravaSync::start(
                path.clone(),
                record_runtime.clone(),
                simulated || inspection.is_some(),
            );
            record_runtime
                .strava
                .set(strava.clone())
                .ok()
                .expect("Strava already initialized");
            #[cfg(mobile)]
            strava.listen_for_confirmation(app.handle());
            app.manage(strava);
            if !inspection
                .as_ref()
                .is_some_and(|(kind, _)| kind == "--inspect-input")
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    record_runtime.initialize_recording(path.clone()).await;
                    #[cfg(desktop)]
                    phone_remote::host::start(handle, &record_runtime, path).await;
                    #[cfg(mobile)]
                    phone_remote::mobile::start(handle, &record_runtime, path).await;
                });
            }
            if let Some((kind, path)) = inspection {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let result = if kind == "--inspect-input" {
                        #[cfg(debug_assertions)]
                        {
                            ble::input_inspection::run(std::path::Path::new(&path)).await
                        }
                        #[cfg(not(debug_assertions))]
                        {
                            Err(ble::BleError::Unsupported)
                        }
                    } else {
                        inspection::run(&app_data_dir).await
                    };
                    let success = result
                        .as_ref()
                        .is_ok_and(|value| value.get("error").is_none());
                    let value = match result {
                        Ok(value) => value,
                        Err(error) => {
                            serde_json::json!({"error": error, "message": error.to_string()})
                        }
                    };
                    let written = serde_json::to_vec_pretty(&value)
                        .ok()
                        .is_some_and(|bytes| std::fs::write(path, bytes).is_ok());
                    handle.exit(if success && written { 0 } else { 1 });
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("desktop runtime failed")
        .run(|app, event| {
            #[cfg(desktop)]
            if matches!(event, tauri::RunEvent::Exit)
                && let Some(Ok(server)) = app.state::<phone_remote::host::Host>().get()
            {
                tauri::async_runtime::block_on(server.exit());
            }
            #[cfg(target_os = "android")]
            if let tauri::RunEvent::WindowEvent { event, .. } = &event {
                let backgrounded = match event {
                    tauri::WindowEvent::Suspended => Some(true),
                    tauri::WindowEvent::Resumed => Some(false),
                    _ => None,
                };
                if let Some(backgrounded) = backgrounded {
                    phone_remote::mobile::foreground(app, !backgrounded);
                    app.state::<std::sync::Arc<runtime::SessionRuntime>>()
                        .set_backgrounded(backgrounded);
                }
            }
            if let tauri::RunEvent::WindowEvent {
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } = &event
            {
                api.prevent_close();
                app.exit(0);
                return;
            }
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event
                && app.state::<AtomicU8>().load(Ordering::SeqCst) != 2
            {
                api.prevent_exit();
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if prepare_shutdown(&app, false).await.is_ok() {
                        app.exit(code.unwrap_or(0));
                    }
                });
            }
        });
}
