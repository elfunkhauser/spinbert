import { Channel, invoke } from "@tauri-apps/api/core";
import type { LaptopState, LaptopMode, PhoneCommand, PhoneSettings, PhoneStatus, PhoneResult, PhoneRemoteChange, BuiltInWorkout, FtpTestResult, DashboardMetric, DashboardSection, WorkoutPlacement } from "./generated/bindings";
import type { StravaStatus, WeekTotal, InputEvent, ControlHistoryOffsets, ControlHistoryPage, SavedWorkoutPlan, WorkoutFileFormat, WorkoutFileExport, WorkoutFilePreview, WorkoutFileResult, PrepareWorkout, WorkoutPreparation, WorkoutCommand, WorkoutStatus, WorkoutDocument, WorkoutPreview, WorkoutListing, SettingsDocument, TrainerIntent, TrainerControl, ActivityExportFormat, ActivityExportResult, StorageTransferResult, SavedRide, SavedActivity, RideSeries, SavedComparison, MeasurementProtocol, SensorRole, RecordingStatus, ConnectionInfo, DeviceSummary, SnapshotDto } from "./generated/bindings";

let registrations = Promise.resolve();

declare global {
  interface Window {
    spinbertLocalNetwork?: {
      postMessage(message: string): void;
      onmessage: ((event: MessageEvent<string>) => void) | null;
    };
  }
}

let localNetworkRequest: Promise<void> | null = null;

export async function requestLocalNetworkAccess() {
  const bridge = window.spinbertLocalNetwork;
  if (!bridge) return;
  localNetworkRequest ??= new Promise<void>((resolve, reject) => {
    bridge.onmessage = ({ data }) => {
      if (data === "granted") resolve();
      else reject(new Error("Allow local network access in Settings to use the laptop remote."));
    };
    bridge.postMessage("request");
  }).finally(() => {
    bridge.onmessage = null;
    localNetworkRequest = null;
  });
  await localNetworkRequest;
}

// One desktop-specific boundary; types are generated, training rules stay in Rust.
export const trainingClient = {
  setVirtualSpeed: (enabled: boolean) => invoke<RecordingStatus>("set_virtual_speed", { enabled }),
  restartAfterUpdate: () => invoke<void>("restart_after_update"),
  setUpdateInstalling: (installing: boolean) => invoke<void>("set_update_installing", { installing }),
  stravaStatus: () => invoke<StravaStatus>("strava_status"),
  connectStrava: () => invoke<void>("connect_strava"),
  setStravaAutomatic: (enabled: boolean) => invoke<void>("set_strava_automatic", { enabled }),
  disconnectStrava: () => invoke<void>("disconnect_strava"),
  laptopState: () => invoke<LaptopState>("laptop_state"),
  async laptopMode(mode: LaptopMode) {
    if (mode === "enter") await requestLocalNetworkAccess();
    await invoke<void>("laptop_mode", { mode });
  },
  pairLaptop: (code: string) => invoke<void>("pair_laptop", { code }),
  laptopCommand: (command: PhoneCommand) => invoke<PhoneResult>("laptop_command", { command }),
  phoneSettings: () => invoke<PhoneSettings>("phone_settings"),
  configurePhone: (change: PhoneRemoteChange) => invoke<void>("configure_phone", { change }),
  publishPhoneStatus: (status: PhoneStatus) => invoke<void>("publish_phone_status", { status }),
  applyPhoneCommand: (id: string, generation?: string, editRevision?: string) => invoke<void>("apply_phone_command", { id, generation, editRevision }),
  phoneResult: (id: string, result: PhoneResult) => invoke<void>("phone_result", { id, result }),
  async connectRemote(onInput: (event: InputEvent) => void, deviceIds?: Extract<InputEvent, { kind: "ready" }>["deviceIds"]): Promise<() => Promise<void>> {
    const id = crypto.randomUUID();
    const dispose = () => invoke<void>("disconnect_remote", { id });
    try { await invoke<void>("connect_remote", { id, onInput: new Channel<InputEvent>(onInput), deviceIds }); }
    catch (cause) { await dispose().catch(() => {}); throw cause; }
    return dispose;
  },
  nudgePower: (generation: string, delta: -10 | -5 | 5 | 10, editRevision: string) => invoke<TrainerControl>("nudge_power", { generation, delta, editRevision }),
  savedControlHistory: (activityId: string, offsets: ControlHistoryOffsets) => invoke<ControlHistoryPage>("saved_control_history", { activityId, offsets }),
  savedWorkoutPlan: (activityId: string, executionId: string) => invoke<SavedWorkoutPlan>("saved_workout_plan", { activityId, executionId }),
  previewWorkoutImport: (id: string, revision: string, format: WorkoutFileFormat) => invoke<WorkoutFilePreview | null>("preview_workout_import", { id, revision, format }),
  previewWorkoutExport: (id: string, workoutId: string, options: WorkoutFileExport) => invoke<WorkoutFilePreview>("preview_workout_export", { id, workoutId, options }),
  applyWorkoutFile: (id: string, acceptChanges: boolean) => invoke<WorkoutFileResult>("apply_workout_file", { id, acceptChanges }),
  prepareWorkout: (request: PrepareWorkout) => invoke<WorkoutPreparation>("prepare_workout", { document: JSON.stringify(request) }),
  startWorkout: (executionId: string, acceptApproximation: boolean) => invoke<WorkoutStatus>("start_workout", { executionId, acceptApproximation }),
  workoutAction: (command: WorkoutCommand) => invoke<WorkoutStatus>("workout_action", { command }),
  builtInWorkouts: () => invoke<BuiltInWorkout<WorkoutDocument>[]>("built_in_workouts"),
  savedWorkouts: (offset: number) => invoke<WorkoutListing[]>("saved_workouts", { offset }),
  savedWorkout: (id: string) => invoke<WorkoutDocument | null>("saved_workout", { id }),
  deleteWorkout: (id: string) => invoke<void>("delete_workout", { id }),
  previewWorkout: (document: WorkoutDocument) => invoke<WorkoutPreview>("preview_workout", { document: JSON.stringify(document) }),
  saveWorkout: (document: WorkoutDocument, replaces: string | null = null) => invoke<WorkoutDocument>("save_workout", { document: JSON.stringify(document), replaces }),
  athleteSettings: () => invoke<SettingsDocument | null>("athlete_settings"),
  saveAthleteSettings: (document: SettingsDocument) => invoke<SettingsDocument>("save_athlete_settings", { document: JSON.stringify(document) }),
  hiddenDashboardSections: () => invoke<DashboardSection[]>("hidden_dashboard_sections"),
  saveHiddenDashboardSections: (sections: DashboardSection[]) => invoke<void>("save_hidden_dashboard_sections", { sections }),
  workoutPlacement: () => invoke<WorkoutPlacement>("workout_placement"),
  saveWorkoutPlacement: (placement: WorkoutPlacement) => invoke<void>("save_workout_placement", { placement }),
  dashboardTiles: () => invoke<DashboardMetric[]>("dashboard_tiles"),
  saveDashboardTiles: (tiles: DashboardMetric[]) => invoke<void>("save_dashboard_tiles", { tiles }),
  controlTrainer: (generation: string, command: TrainerIntent, editRevision: string | null) => invoke<TrainerControl>("control_trainer", { generation, command, editRevision }),
  setWheelCircumference: (deviceId: string, millimeters: number | null) => invoke<RecordingStatus>("set_wheel_circumference", { deviceId, millimeters }),
  deviceReport: () => invoke<string>("device_report"),
  previewDiagnostics: () => invoke<string>("preview_diagnostics"),
  exportDiagnostics: (preview: string) => invoke<string | null>("export_diagnostics", { preview }),
  backupActivities: () => invoke<StorageTransferResult>("backup_activities"),
  restoreActivities: () => invoke<StorageTransferResult>("restore_activities"),
  exportActivity: (activityId: string, format: ActivityExportFormat) => invoke<ActivityExportResult>("export_activity", { activityId, format }),
  savedRides: (offset: number) => invoke<SavedRide[]>("saved_rides", { offset }),
  deleteActivity: (activityId: string) => invoke<void>("delete_activity", { activityId }),
  rampResult: (activityId: string, executionId: string) => invoke<FtpTestResult | null>("ramp_result", { activityId, executionId }),
  savedActivity: (activityId: string) => invoke<SavedActivity>("saved_activity", { activityId }),
  savedActivitySeries: (activityId: string, bucketMs?: string) => invoke<RideSeries>("saved_activity_series", { activityId, bucketMs }),
  savedComparison: (activityId: string, otherActivityId: string) => invoke<SavedComparison>("saved_comparison", { activityId, otherActivityId }),
  weeklyTotals: (weekStartsUtcMs: string[]) => invoke<WeekTotal[]>("weekly_totals", { weekStartsUtcMs }),
  setMetricSource: (metric: SensorRole, deviceId: string | null, protocol: MeasurementProtocol | null) => invoke<RecordingStatus>("set_metric_source", { metric, deviceId, protocol }),
  startRecording: (activityId: string) => invoke<RecordingStatus>("start_recording", { activityId }),
  pauseRecording: () => invoke<RecordingStatus>("pause_recording"),
  resumeRecording: () => invoke<RecordingStatus>("resume_recording"),
  finishRecording: () => invoke<RecordingStatus>("finish_recording"),
  discardRecording: (activityId: string) => invoke<RecordingStatus>("discard_recording", { activityId }),
  scan: () => invoke<DeviceSummary[]>("scan_devices"),
  connect: (deviceId: string, startingPowerWatts: number | null) => invoke<ConnectionInfo>("connect_device", { deviceId, startingPowerWatts }),
  connectSensor: (deviceId: string) => invoke<ConnectionInfo>("connect_sensor", { deviceId }),
  recoverEquipment: (revision: string) => invoke<void>("recover_equipment", { revision }),
  disconnectSensor: (deviceId: string) => invoke<string | null>("disconnect_sensor", { deviceId }),
  async watch(onSnapshot: (snapshot: SnapshotDto, presented?: () => void) => void, onError: (error: unknown) => void) {
    const subscriptionId = crypto.randomUUID();
    const channel = new Channel<SnapshotDto>();
    let disposed = false;
    channel.onmessage = (snapshot) => {
      if (disposed) return;
      try {
        const presented = snapshot.latencyProbe ? () => {
          if (!disposed) void invoke("acknowledge_snapshot", { subscriptionId, sequence: snapshot.sequence, presented: true }).catch(onError);
        } : undefined;
        onSnapshot(snapshot, presented);
      } finally {
        // One outstanding native snapshot: ack presentation delivery, not sensor ingest.
        void invoke("acknowledge_snapshot", { subscriptionId, sequence: snapshot.sequence }).catch(onError);
      }
    };
    // StrictMode/remount requests must install in order even if IPC responses race.
    const installation = registrations.then(() => invoke<void>("watch_session", { subscriptionId, onSnapshot: channel }));
    registrations = installation.catch(() => {}); // Allow a later attempt; caller still receives the error.
    await installation;
    return async () => {
      disposed = true;
      await invoke("unwatch_session", { subscriptionId });
    };
  },
};
