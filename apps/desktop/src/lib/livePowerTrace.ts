import type { SnapshotDto } from "../generated/bindings";
import { confirmedErgWatts, liveTimeWindow } from "./presentation";

export const liveBucketMs = 1000;
export type PowerBucket = { atMs: number; pausedMs: number; value: number | null };
export type LivePowerTrace = {
  activityId: string;
  buckets: PowerBucket[];
  window: ReturnType<typeof liveTimeWindow>;
  target: number | null;
};

export function liveTargetWatts(snapshot: SnapshotDto | null) {
  const workout = snapshot?.workout;
  const control = snapshot?.trainerControl;
  // After a workout ends, the trainer's confirmation is the current target.
  if (workout && (workout.state.kind === "running" || workout.state.kind === "paused")) {
    if (workout.overrideWatts != null) return workout.overrideWatts;
    const target = workout.interval?.target;
    if (target?.kind === "power" || target?.kind === "ramp") return target.setpoint_watts;
  }
  return control?.owned ? confirmedErgWatts(control.acknowledged) : null;
}

export function advanceLivePowerTrace(previous: LivePowerTrace | null, snapshot: SnapshotDto): LivePowerTrace | null {
  const { recording, workout } = snapshot;
  if (!recording?.activityId || recording.state === "idle") return null;
  const trace = previous?.activityId === recording.activityId ? previous : null;
  if (recording.state !== "recording") return trace;

  const activeMs = Number(recording.activeMs);
  const atMs = Math.floor(activeMs / liveBucketMs) * liveBucketMs;
  const planned = workout?.activityId === recording.activityId && workout.plannedDurationMs && workout.state.kind !== "stopped"
    ? { startMs: Number(workout.recordingStartActiveMs), durationMs: Number(workout.plannedDurationMs) }
    : null;
  const window = liveTimeWindow(activeMs, planned);
  const target = liveTargetWatts(snapshot);
  let buckets = trace?.buckets ?? [];
  if (atMs > (buckets.at(-1)?.atMs ?? -1)) {
    // A stopped workout returns to the trailing free-ride window.
    const keepFrom = Math.min(window.startMs, liveTimeWindow(activeMs, null).startMs);
    const value = recording.metrics.find(metric => metric.metric === "power")?.value ?? null;
    buckets = [...buckets.filter(bucket => bucket.atMs >= keepFrom), {
      atMs, value, pausedMs: Number(recording.elapsedMs) - activeMs,
    }];
  }
  return { activityId: recording.activityId, buckets, window, target };
}
