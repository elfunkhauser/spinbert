import { useCallback, useEffect, useRef, useState } from "react";
import { advanceLivePowerTrace, type LivePowerTrace } from "../lib/livePowerTrace";
import { usePowerDisplay } from "./usePowerDisplay";
import { useSpeedDisplay } from "./useSpeedDisplay";
import { trainingClient } from "../bindings";
import { isRememberableId } from "../lib/deviceIdentity";
import { startingPowerWatts } from "../lib/trainerPreferences";
import type { PhoneResult, WorkoutCommand, TrainerIntent, DeviceSummary, MetricSource, SensorRole, SnapshotDto } from "../generated/bindings";

const equipmentKey = "remembered-equipment";
const reconnectingEquipment = "Reconnecting equipment";
type Equipment = { trainer: string; sensors: string[] };
type EquipmentOperation = "Scanning" | "Connecting" | "Disconnecting";
export type EquipmentRequest = { kind: EquipmentOperation } | { kind: "error"; message: string };

export function readEquipment(): Equipment {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(equipmentKey) ?? "null");
    if (value && typeof value === "object" && "trainer" in value && "sensors" in value
      && typeof value.trainer === "string" && Array.isArray(value.sensors)) {
      return { trainer: isRememberableId(value.trainer) ? value.trainer : "", sensors: value.sensors.filter(isRememberableId) };
    }
  } catch {
    // A missing or invalid preference must not block manual pairing.
  }
  return { trainer: "", sensors: [] };
}

export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error && typeof error.message === "string") return error.message;
  if (typeof error === "string") return error;
  return "The desktop connection failed. Retry the action or restart the app.";
}

// UI drafts and command/subscription lifetimes only; session rules belong to Rust.
const isTrainer = (device: DeviceSummary) => device.advertisedProtocols.includes("ftms");
const isSensor = (device: DeviceSummary) => !isTrainer(device) && device.advertisedProtocols.length > 0;

function connectTrainer(id: string) {
  return trainingClient.connect(id, startingPowerWatts());
}

export function createSessionRunner(setBusy: (value: string | null) => void, setError: (value: string | null) => void) {
  let running = 0;
  return async function run(name: string, action: () => Promise<unknown>, reportError = setError): Promise<PhoneResult> {
    if (running++ === 0) { setBusy(name); reportError(null); }
    try { await action(); return { kind: "ok" }; }
    catch (error) {
      const reason = errorMessage(error);
      reportError(reason);
      return { kind: "refused", reason };
    }
    finally { if (--running === 0) setBusy(null); }
  };
}

// All trainer target edits share one revision, including callbacks already queued by the browser.
export function createTrainerTargetEdits() {
  let revision = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function cancel() {
    ++revision;
    clearTimeout(timer);
  }
  return { cancel, send(action: () => void, typed = false) {
    cancel();
    const edit = revision;
    const dispatch = () => { if (edit === revision) action(); };
    if (typed) timer = setTimeout(dispatch, 1000);
    else dispatch();
  } };
}

export function createStartupReconnect(reconnect: (equipment: Equipment) => Promise<unknown>) {
  let checked = false;
  return (ready: boolean, snapshot: SnapshotDto | null) => {
    if (checked || !ready || !snapshot) return;
    checked = true;
    if (snapshot.connection !== "disconnected" || snapshot.sensors.some(sensor => sensor.connected || sensor.connecting || sensor.reconnectNotice)) return;
    const equipment = readEquipment();
    if (equipment.trainer || equipment.sensors.length) return reconnect(equipment);
  };
}

export function useTrainingSession() {
  const [snapshot, setSnapshot] = useState<SnapshotDto | null>(null);
  const powerDisplay = usePowerDisplay(snapshot?.recording);
  const speedDisplay = useSpeedDisplay(snapshot?.recording);
  const [powerTrace, setPowerTrace] = useState<LivePowerTrace | null>(null);
  const [edits] = useState(createTrainerTargetEdits);
  const [cleanupRevision, setCleanupRevision] = useState<string | null>(null);
  const cleanupFence = useRef<string | null>(null);
  function beginCleanup() {
    edits.cancel();
    const revision = latest.current?.snapshot.trainerControl?.editRevision ?? null;
    cleanupFence.current = revision;
    setCleanupRevision(revision);
  }
  const [devices, setDevices] = useState<DeviceSummary[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [equipmentRequests, setEquipmentRequests] = useState<ReadonlyMap<string | null, EquipmentRequest>>(() => new Map());
  const requests = useRef(equipmentRequests);
  const [ready, setReady] = useState(false);
  const [run] = useState(() => createSessionRunner(setBusy, setError));
  const [reconnectOnStartup] = useState(() => createStartupReconnect(reconnect));
  const latest = useRef<{ snapshot: SnapshotDto; report?: () => void } | null>(null);

  // Keep starts busy through both the command reply and the matching activity snapshot.
  const [startingActivity, setStartingActivity] = useState<true | string | null>(null);
  const startActivity = useCallback(async <T extends { activityId: string | null }>(request: Promise<T>) => {
    setStartingActivity(true);
    try {
      const activity = await request;
      setStartingActivity(latest.current?.snapshot.recording?.activityId === activity.activityId ? null : activity.activityId);
      return activity;
    } catch (error) { setStartingActivity(null); throw error; }
  }, []);
  const startWorkout = useCallback((executionId: string, accepted: boolean) =>
    startActivity(trainingClient.startWorkout(executionId, accepted)), [startActivity]);

  useEffect(() => {
    const pending = latest.current;
    if (!snapshot || pending?.snapshot !== snapshot || !pending.report) return;
    let second = 0;
    // Give the browser a frame to paint before reporting the snapshot as presented.
    const first = requestAnimationFrame(() => { second = requestAnimationFrame(() => pending.report?.()); });
    return () => { cancelAnimationFrame(first); cancelAnimationFrame(second); };
  }, [snapshot]);

  useEffect(() => {
    let active = true;
    let deliveryFailed = false;
    let dispose: (() => Promise<void>) | undefined;
    const failed = (error: unknown) => {
      edits.cancel();
      deliveryFailed = true;
      if (active) { setError(errorMessage(error)); setSnapshot(null); setPowerTrace(null); setReady(false); }
    };
    void trainingClient.watch(
      (value, report) => {
        if (!active || deliveryFailed) return;
        if (value.recording?.activityId) setStartingActivity(id => id === value.recording?.activityId ? null : id);
        const previous = latest.current?.snapshot;
        const current = value.trainerControl;
        if (cleanupFence.current !== null && (!current?.owned || (current.editRevision != null && current.editRevision !== cleanupFence.current))) {
          cleanupFence.current = null;
          setCleanupRevision(null);
        }
        if (!current?.owned || current.editRevision !== previous?.trainerControl?.editRevision ||
          current.generation !== previous?.trainerControl?.generation ||
          value.workout?.state.kind !== previous?.workout?.state.kind ||
          current.pending?.kind === "stop" || current.queued?.kind === "stop") edits.cancel();
        latest.current = { snapshot: value, report };
        setPowerTrace(trace => advanceLivePowerTrace(trace, value));
        setSnapshot(value);
      }, failed,
    ).then((cleanup) => {
      if (active) { dispose = cleanup; setReady(!deliveryFailed); }
      else void cleanup().catch(failed);
    }).catch(failed);
    return () => { edits.cancel(); active = false; void dispose?.().catch(failed); };
  }, []);

  useEffect(() => {
    void reconnectOnStartup(ready, snapshot);
  }, [ready, snapshot, reconnectOnStartup]);

  const foregroundRecovery = snapshot?.foregroundRecovery;
  useEffect(() => {
    if (!foregroundRecovery) return;
    void trainingClient.recoverEquipment(foregroundRecovery).catch(error => setError(errorMessage(error)));
  }, [foregroundRecovery]);

  function remember(update: (equipment: Equipment) => Equipment) {
    try { localStorage.setItem(equipmentKey, JSON.stringify(update(readEquipment()))); }
    catch { setError("Spinbert couldn't save your equipment for next time."); }
  }

  function runEquipment(id: string | null, name: EquipmentOperation, action: () => Promise<unknown>, reportError?: typeof setError) {
    const previous = requests.current.get(id);
    if (previous && previous.kind !== "error") return Promise.resolve();
    const update = (request?: EquipmentRequest) => {
      const next = new Map(requests.current);
      if (request) next.set(id, request);
      else next.delete(id);
      requests.current = next;
      setEquipmentRequests(next);
    };
    update({ kind: name });
    let failure: string | null = null;
    return run(name, action, reportError ?? (message => { failure = message; })).then(() => {
      update(failure === null ? undefined : { kind: "error", message: failure });
    });
  }

  function disconnectSensor(id: string) {
    return runEquipment(id, "Disconnecting", async () => {
      if (id === snapshot?.device?.id) beginCleanup();
      else edits.cancel();
      const warning = await trainingClient.disconnectSensor(id);
      if (warning) setError(warning);
      remember(({ trainer, sensors }) => ({
        trainer: trainer === id ? "" : trainer,
        sensors: sensors.filter(sensor => sensor !== id),
      }));
    }, setError);
  }

  async function scan() {
    const found = await trainingClient.scan();
    const connected = latest.current?.snapshot.sensors.flatMap(sensor =>
      sensor.connected && sensor.device ? [sensor.device] : []
    ) ?? [];
    const queued = devices.filter(device => requests.current.get(device.id)?.kind === "Connecting");
    const choices = [...new Map([...queued, ...found, ...connected].map(device => [device.id, device])).values()];
    setDevices(choices);
    const trainers = choices.filter(isTrainer);
    setSelectedId(id => trainers.some(device => device.id === id) ? id : trainers[0]?.id ?? "");
    return choices;
  }

  function withControl(command: (generation: string, revision: string | null) => Promise<unknown>) {
    return run("Updating trainer", async () => {
      const control = snapshot?.trainerControl;
      if (!control) throw new Error("Trainer control is not ready.");
      await command(control.generation, control.editRevision);
    });
  }

  function reconnect({ trainer: trainerId, sensors }: Equipment) {
    return run(reconnectingEquipment, async () => {
      let choices: DeviceSummary[] = [];
      await runEquipment(null, "Scanning", async () => { choices = await scan(); }, setError);
      const failed: string[] = [];
      for (const id of [trainerId, ...sensors].filter(Boolean)) {
        const trainer = id === trainerId;
        const device = choices.find(choice => choice.id === id);
        if (!device || latest.current?.snapshot.sensors.some(sensor => sensor.deviceId === id && (sensor.connected || sensor.connecting))) continue;
        await runEquipment(id, "Connecting", async () => {
          try {
            if (trainer) {
              setSelectedId(id);
              await connectTrainer(id);
            } else {
              await trainingClient.connectSensor(id);
            }
          } catch (error) {
            if (typeof error === "object" && error !== null && "code" in error) {
              const { code } = error;
              if (typeof code === "object" && code !== null && "type" in code && code.type === "bluetooth" && "reason" in code
                && (code.reason === "device_not_found" || code.reason === "timeout" || code.reason === "transport")) return;
            }
            failed.push(`${device.name}: ${errorMessage(error)}`);
          }
        });
      }
      if (failed.length) throw new Error(failed.join(" "));
    });
  }

  return {
    cancelEdit: edits.cancel, cleanupRequested: cleanupRevision !== null,
    nudge: (delta: -10 | -5 | 5 | 10, phoneId?: string) => { edits.cancel(); return withControl((generation, revision) => {
      if (!revision || cleanupFence.current !== null) throw new Error("Wait for trainer Stop confirmation.");
      return phoneId ? trainingClient.applyPhoneCommand(phoneId, generation, revision) : trainingClient.nudgePower(generation, delta, revision);
    }); },
    workoutAction: (command: WorkoutCommand, phoneId?: string) => {
      edits.cancel();
      return run("Updating workout", () => phoneId ? trainingClient.applyPhoneCommand(phoneId) : trainingClient.workoutAction(command));
    },
    control: (command: TrainerIntent, typed = false) => edits.send(() => {
      if (command.kind === "stop") beginCleanup();
      else if (cleanupFence.current !== null) return;
      void withControl((generation, revision) => trainingClient.controlTrainer(generation, command, revision));
    }, typed),
    snapshot, powerTrace, powerDisplay, speedDisplay, devices, selectedId, setSelectedId,
    busy: foregroundRecovery ? reconnectingEquipment : busy ?? (startingActivity ? "Starting activity" : null),
    ready, startWorkout,
    trainers: devices.filter(isTrainer),
    additionalSensors: devices.filter(isSensor),
    error: error ?? snapshot?.error?.message ?? null,
    equipmentRequests,
    scan: () => runEquipment(null, "Scanning", async () => {
      if (!(await scan()).length) throw new Error("No Bluetooth devices found. Pedal to wake the trainer or activate the sensor, then scan again.");
    }),
    connect: () => runEquipment(selectedId, "Connecting", async () => {
      await connectTrainer(selectedId);
      remember(equipment => ({ ...equipment, trainer: selectedId }));
    }),
    disconnect: () => disconnectSensor(snapshot?.device?.id ?? selectedId),
    connectSensor: (sensorId: string) => runEquipment(sensorId, "Connecting", async () => {
      await trainingClient.connectSensor(sensorId);
      remember(equipment => ({ ...equipment, sensors: [...new Set([...equipment.sensors, sensorId])] }));
    }),
    disconnectSensor,
    setCircumference: (deviceId: string, millimeters: number | null) => run("Saving wheel circumference", () => trainingClient.setWheelCircumference(deviceId, millimeters)),
    prefer: (metric: SensorRole, source: MetricSource | null) => run("Changing source", () => trainingClient.setMetricSource(metric, source?.deviceId ?? null, source?.protocol ?? null)),
    start: () => run("Starting recording", () => startActivity(trainingClient.startRecording(crypto.randomUUID()))),
    pause: (phoneId?: string) => run("Pausing", () => phoneId ? trainingClient.applyPhoneCommand(phoneId) : trainingClient.pauseRecording()),
    resume: (phoneId?: string) => run("Resuming", () => phoneId ? trainingClient.applyPhoneCommand(phoneId) : trainingClient.resumeRecording()),
    finish: () => run("Saving", () => trainingClient.finishRecording()),
    discard: (activityId: string) => run("Discarding ride", () => trainingClient.discardRecording(activityId)),
  };
}
