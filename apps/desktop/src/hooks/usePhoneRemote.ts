import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { trainingClient } from "../bindings";
import { intervalProgress } from "../components/training/WorkoutProgress";
import { livePowerWatts } from "../lib/presentation";
import { liveTargetWatts } from "../lib/livePowerTrace";
import { errorMessage } from "./useTrainingSession";
import type { PhoneRemoteChange, PhoneRequest, PhoneResult, PhoneSettings, PhoneStatus, SnapshotDto } from "../generated/bindings";

export function phoneStatus(snapshot: SnapshotDto, displayWatts: number | null, nextInterval: string | null, error: string | null, canAdvance: boolean): PhoneStatus {
  const { recording, workout } = snapshot;
  const active = workout?.state.kind === "running" || workout?.state.kind === "paused";
  const metrics = recording?.metrics;
  return {
    ageMs: 0, rideId: recording?.activityId ?? null, rideState: recording?.state ?? "idle", activeMs: recording?.activeMs ?? "0",
    watts: livePowerWatts(displayWatts),
    heartRate: metrics?.find(metric => metric.metric === "heart_rate")?.value ?? null,
    prescribedWatts: liveTargetWatts(snapshot), trainerWatts: snapshot.trainerControl?.nudgeBaseWatts ?? null,
    workout: active && workout.interval && workout.ordinal !== null ? {
      name: workout.name, interval: workout.interval.name,
      seenInterval: { executionId: workout.executionId, revision: workout.revision, ordinal: workout.ordinal },
      totalIntervals: workout.totalIntervals, nextInterval, ...intervalProgress(workout), finishRamp: workout.canFinishRamp, canAdvance,
    } : null,
    error,
  };
}

export function usePhoneRemote(snapshot: SnapshotDto | null, displayWatts: number | null, nextInterval: string | null, sessionError: string | null, canAdvance: boolean,
  dispatch: (request: PhoneRequest) => Promise<PhoneResult>) {
  const desktop = snapshot !== null && !window.spinbertMobile;
  const [settings, setSettings] = useState<PhoneSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const handler = useRef(dispatch);
  useLayoutEffect(() => { handler.current = dispatch; });
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let revision = 0;
    const refresh = async () => {
      const current = ++revision;
      try {
        const value = await trainingClient.phoneSettings();
        if (active && current === revision) { setSettings(value); setError(null); }
      } catch (cause) { if (active && current === revision) setError(errorMessage(cause)); }
    };
    const subscriptions = [
      listen("phone-settings", () => void refresh(), { target: "main" }),
      listen<PhoneRequest>("phone-command", async ({ payload }) => {
        if (!active) return;
        try { await trainingClient.phoneResult(payload.id, await handler.current(payload)); }
        catch (cause) { if (active) setError(errorMessage(cause)); }
      }, { target: "main" }),
    ];
    void Promise.all(subscriptions).then(() => { if (active) return refresh(); }).catch(cause => { if (active) setError(errorMessage(cause)); });
    return () => { active = false; subscriptions.forEach(subscription => void subscription.then(remove => remove()).catch(() => {})); };
  }, [desktop]);

  const enabled = !!settings?.enabled;
  useEffect(() => {
    if (!enabled || !snapshot) return;
    void trainingClient.publishPhoneStatus(phoneStatus(snapshot, displayWatts, nextInterval, sessionError, canAdvance))
      .catch(cause => setError(errorMessage(cause)));
  }, [enabled, snapshot, displayWatts, nextInterval, sessionError, canAdvance]);

  async function configure(change: PhoneRemoteChange) {
    setBusy(true);
    try { await trainingClient.configurePhone(change); }
    catch (cause) { setError(errorMessage(cause)); }
    finally { setBusy(false); }
  }
  return { desktop, settings, error, busy, configure };
}
