fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "simulate_trainer_loss",
        "restart_after_update",
        "set_update_installing",
        "prepare_workout",
        "start_workout",
        "workout_action",
        "preview_workout_import",
        "preview_workout_export",
        "apply_workout_file",
        "preview_workout",
        "built_in_workouts",
        "saved_workouts",
        "saved_workout",
        "delete_workout",
        "save_workout",
        "set_metric_source",
        "athlete_settings",
        "save_athlete_settings",
        "hidden_dashboard_sections",
        "save_hidden_dashboard_sections",
        "workout_placement",
        "save_workout_placement",
        "dashboard_tiles",
        "save_dashboard_tiles",
        "control_trainer",
        "nudge_power",
        "laptop_state",
        "laptop_mode",
        "pair_laptop",
        "laptop_command",
        "phone_settings",
        "configure_phone",
        "publish_phone_status",
        "apply_phone_command",
        "phone_result",
        "connect_remote",
        "disconnect_remote",
        "set_wheel_circumference",
        "set_virtual_speed",
        "start_recording",
        "pause_recording",
        "resume_recording",
        "finish_recording",
        "discard_recording",
        "strava_status",
        "connect_strava",
        "set_strava_automatic",
        "disconnect_strava",
        "saved_rides",
        "saved_activity",
        "ramp_result",
        "saved_activity_series",
        "saved_comparison",
        "weekly_totals",
        "saved_control_history",
        "saved_workout_plan",
        "delete_activity",
        "device_report",
        "preview_diagnostics",
        "export_diagnostics",
        "backup_activities",
        "restore_activities",
        "export_activity",
        "scan_devices",
        "connect_sensor",
        "recover_equipment",
        "disconnect_sensor",
        "connect_device",
        "watch_session",
        "unwatch_session",
        "acknowledge_snapshot",
    ]);
    let attributes = tauri_build::Attributes::new().app_manifest(manifest);
    let attributes = if std::env::var("TARGET")
        .is_ok_and(|target| target.ends_with("-windows-msvc"))
    {
        // Tauri's resource compiler only gives the app binary the Common Controls v6 manifest.
        // Use the linker for the manifest so the library's unit test executable gets it too.
        let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={manifest}");
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{manifest}");
        attributes.windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest())
    } else {
        attributes
    };
    tauri_build::try_build(attributes).expect("desktop manifest generation failed");
}
