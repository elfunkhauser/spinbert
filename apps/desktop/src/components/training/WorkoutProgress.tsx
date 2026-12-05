import { useEffect, useState } from "react";
import { trainingClient } from "../../bindings";
import { Square } from "lucide-react";
import { WorkoutIntervalDetails } from "./WorkoutInterval";
import { formatDuration, formatMetricWithUnit, formatWorkoutDistance, formatTime } from "../../lib/presentation";
import type { RecordingStatus, SavedWorkoutPlan, WorkoutCommand, WorkoutStatus } from "../../generated/bindings";
import { Card, ConfirmDialog, InfoTip } from "../base/ui";

type WorkoutActionProps = {
  ready: boolean; busy: boolean; act: (command: WorkoutCommand) => Promise<unknown>;
};

export function canAdvanceWorkout(workout: WorkoutStatus | null, ready: boolean, busy: boolean) {
  const kind = workout?.state.kind;
  return ready && (kind === "running" || kind === "paused") &&
    (workout?.canFinishRamp || (kind === "running" && !busy));
}

export function useNextInterval(workout: WorkoutStatus | null) {
  const [plan, setPlan] = useState<SavedWorkoutPlan | null>(null);
  const activityId = workout?.activityId;
  const executionId = workout?.executionId;
  useEffect(() => {
    if (!executionId || !activityId) return;
    let current = true;
    void trainingClient.savedWorkoutPlan(activityId, executionId).then(value => {
      if (current) setPlan(value);
    }).catch(() => { if (current) setPlan(null); });
    return () => { current = false; };
  }, [executionId, activityId]);
  const ordinal = workout?.ordinal;
  const step = ordinal != null && plan && plan.executionId === executionId ? plan.sequence[ordinal + 1] : undefined;
  return step === undefined ? null : plan?.intervals[step - 1]?.name ?? null;
}

export function intervalProgress(workout: WorkoutStatus) {
  const ending = workout.interval?.ending;
  const total = ending?.kind === "time" ? Number(ending.milliseconds) : ending?.kind === "distance" ? Number(ending.millimetres) : null;
  const elapsed = ending?.kind === "distance" ? Number(workout.distanceMm) : Number(workout.stepElapsedMs);
  const remaining = total === null ? null : Math.max(0, total - elapsed);
  return { remainingMs: ending?.kind === "time" ? remaining : null, remainingMm: ending?.kind === "distance" ? remaining : null,
    progress: total === null ? null : Math.min(100, elapsed / total * 100) };
}

export function WorkoutProgress({ workout, ready, busy, act, next, nextInterval, recordingState }: WorkoutActionProps & {
  workout: WorkoutStatus | null; next: () => void; nextInterval?: string | null; recordingState?: RecordingStatus["state"];
}) {
  const [confirmStop, setConfirmStop] = useState(false);
  if (!workout) return null;
  const { kind } = workout.state;
  if (kind === "completed" || kind === "stopped") return <Card id="workout-progress-title" title={workout.name}>
    <p role="status" className="text-sm text-muted">Workout {kind}. Use the recording controls to finish and save your ride.</p>
  </Card>;
  // A workout paused on its own (e.g. after a trainer stop) while the ride records has no ride-level resume.
  const resumeWorkout = recordingState === "recording" && workout.state.kind === "paused" && workout.state.requiresResume;
  const ending = workout.interval?.ending;
  const { progress, remainingMs, remainingMm } = intervalProgress(workout);
  const target = workout.interval?.target;
  const powerTarget = target?.kind === "power" || target?.kind === "ramp" ? target : null;
  return <div className="phone-workout" data-power-target={powerTarget ? true : undefined}>
    <section className="workout-summary" aria-labelledby="workout-progress-title">
      <div className="flex items-center justify-between gap-2">
        <h2 id="workout-progress-title" className="card-title">{workout.name}{workout.ordinal !== null && ` · ${workout.ordinal + 1}/${workout.totalIntervals}`}</h2>
        <InfoTip label="Workout details">
          {workout.ordinal !== null && <span className="block">Workout time {formatTime(workout.activeMs)}</span>}
          <span className="block">{workout.mode === "erg" ? "ERG" : "Guidance"} · Workout targets are separate from measured power and confirmed trainer settings. HR and cadence are guidance.</span>
          {workout.interval && <WorkoutIntervalDetails interval={workout.interval} />}
          {ending?.kind === "distance" && <span className="block">Interval distance · {formatWorkoutDistance(workout.distanceMm)} km{workout.calculatedDistance ? " · includes distance calculated from speed and active time" : ""}</span>}
          {workout.overrideWatts !== null && <span className="block text-warn">Manual power override · {formatMetricWithUnit("power", workout.overrideWatts, "W")} until the next interval.{kind === "running" && " Workout time continues."}</span>}
        </InfoTip>
      </div>
      {workout.interval && <strong>{workout.interval.name}{powerTarget && ` · ${formatMetricWithUnit("power", powerTarget.setpoint_watts, "W")}`}</strong>}
      {workout.testBlockAverageWatts != null && <span>Block average · {workout.testBlockAverageWatts} W</span>}
      {target?.kind === "heart_rate" && <span>{target.lower_bpm}–{target.upper_bpm} bpm</span>}
      {ending?.kind === "time" && <span className="interval-remaining"><b className="numeric">{formatDuration(remainingMs ?? 0)}</b> left</span>}
      {ending?.kind === "distance" && <span className="interval-remaining"><b className="numeric">{formatWorkoutDistance(String(remainingMm ?? 0))}</b> km left</span>}
      {ending?.kind === "manual" && <span>Advance manually</span>}
      {nextInterval && <span>Next · {nextInterval}</span>}
      {workout.state.kind === "paused" && <span role="status" className="text-warn">{workout.state.reason}</span>}
      {progress !== null && <progress value={progress} max={100} aria-label="Interval progress" />}
    </section>
    <div className="mt-2 flex gap-2">
      {resumeWorkout ? <button type="button" className="min-h-11 flex-1" disabled={!ready || busy}
        onClick={() => void act({ kind: "resume", execution_id: workout.executionId, revision: workout.revision })}>Resume workout</button>
        : <button className="min-h-11 flex-1" onClick={next} disabled={!canAdvanceWorkout(workout, ready, busy)}>
          {workout.canFinishRamp ? "Finish ramp and cool down" : "Next interval"}
        </button>}
      <ConfirmDialog open={confirmStop} onOpenChange={setConfirmStop}
        trigger={<button type="button" className="size-11 min-h-11 shrink-0 p-0" aria-label="Stop workout" title="Stop workout"
          disabled={!ready}><Square className="size-4" aria-hidden="true" /></button>}
        title="Stop workout?"
        description="The workout ends. Your ride keeps recording until you finish and save it."
        action={<button type="button" className="danger" onClick={() => void act({ kind: "stop" })}>Stop workout</button>} />
    </div>
  </div>;
}
