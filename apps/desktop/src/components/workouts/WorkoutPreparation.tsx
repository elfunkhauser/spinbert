import { useEffect, useId, useLayoutEffect, useRef } from "react";
import { Play } from "lucide-react";
import { InlineAthleteValue } from "../settings/AthleteSettings";
import type { useAthleteSettings } from "../../hooks/useAthleteSettings";
import { NumberField } from "./WorkoutFields";
import { WorkoutRounding } from "./WorkoutRounding";
import { WorkoutInterval } from "../training/WorkoutInterval";
import type { useWorkoutPreparation } from "../../hooks/useWorkoutPreparation";

type Props = {
  model: ReturnType<typeof useWorkoutPreparation>; athlete: ReturnType<typeof useAthleteSettings>; blocked: boolean;
  canPrepareErg: boolean; canStartErg: boolean;
};

export function WorkoutPreparationActions({ model, blocked, canStartErg }: Pick<Props, "model" | "blocked" | "canStartErg">) {
  const { state } = model;
  const starting = state.kind === "starting";
  const hintId = useId();
  const footer = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const bar = footer.current;
    const panel = bar?.closest<HTMLElement>('[role="tabpanel"]');
    if (!bar || !panel) return;
    const observer = new ResizeObserver(() => panel.style.setProperty("--prepare-height", `${bar.offsetHeight}px`));
    observer.observe(bar);
    return () => { observer.disconnect(); panel.style.removeProperty("--prepare-height"); };
  }, []);
  const reason = !("preparation" in state) ? null : starting ? "Starting workout…" : blocked ? "Wait until the session is ready"
    : state.preparation.approximationRequired && !state.accepted ? "Confirm trainer rounding to start"
    : state.draft.erg && !canStartErg ? "Take trainer control to start ERG" : null;
  return <div className="workout-prepare-actions grid gap-2" ref={footer}>
    {"preparation" in state && state.preparation.approximationRequired && <label className="check-field">
      <input type="checkbox" checked={state.accepted} disabled={starting || blocked} onChange={event => model.accept(event.currentTarget.checked)} />
      I accept the displayed trainer rounding, including any value outside the authored band.
    </label>}
    {reason && <p id={hintId} className="note text-sm">{reason}</p>}
    <div className="flex flex-wrap justify-end gap-2">
      <button className="ghost" disabled={starting} onClick={model.close}>Cancel preparation</button>
      {"preparation" in state && <button className="primary" disabled={!!reason} aria-describedby={reason ? hintId : undefined}
        onClick={() => void model.start()}><Play className="size-4 fill-current" />{starting ? "Starting workout…" : "Start workout"}</button>}
    </div>
  </div>;
}

export function WorkoutPreparationPanel({ model, athlete, blocked, canPrepareErg, canStartErg }: Props) {
  const { state, draft, reference } = model;

  const profile = "saved" in athlete.state ? athlete.state.saved : null;
  const zoneCount = draft?.heartRateZoneCount ?? null;
  const needsMaxHeartRate = zoneCount !== null && !profile?.maximumHeartRateBpm
    && !(profile?.heartRateZones[0]?.band.kind === "absolute" && profile.heartRateZones.length >= zoneCount);
  const needsFtp = draft?.requiresFtp && !profile?.ftpWatts;
  const needsSetting = draft?.heartRate ? needsMaxHeartRate : needsFtp;
  useEffect(() => {
    if (state.kind !== "editing" || state.message || needsSetting || blocked) return;
    const timer = setTimeout(() => void model.review(), 150);
    return () => clearTimeout(timer);
  }, [state, needsSetting, blocked, model.review]);
  if (!draft) return null;
  return <section className="grid gap-4" aria-label="Workout preparation">
    <fieldset className="grid gap-3" disabled={state.kind === "starting" || blocked}><legend className="sr-only">Workout settings</legend>
      {zoneCount !== null && <fieldset className="grid gap-2">
        <legend className="mb-2 text-sm font-semibold">Ride by</legend>
        <div className="ride-by">
          <label><input type="radio" name="ride-by" checked={!draft.heartRate}
            onChange={() => model.change({ ...draft, heartRate: false, erg: canPrepareErg })} />% FTP</label>
          <label><input type="radio" name="ride-by" checked={draft.heartRate} disabled={needsMaxHeartRate}
            aria-describedby={needsMaxHeartRate ? "needs-max-hr" : undefined}
            onChange={() => model.change({ ...draft, heartRate: true, erg: false, selections: [] })} />Heart-rate zone</label>
        </div>
        {needsMaxHeartRate && <>
          <p id="needs-max-hr" className="note">Needs your max heart rate</p>
          <InlineAthleteValue model={athlete} field="maximumHeartRate" />
        </>}
      </fieldset>}
      {!draft.heartRate && needsFtp && <>
        <p className="note">Needs your FTP</p>
        <InlineAthleteValue model={athlete} field="ftp" />
      </>}
      {draft.heartRate ? <p className="note">Heart-rate guidance without automatic trainer control.</p> : <label>Workout mode<select value={draft.erg ? "erg" : "guidance"} onChange={event => model.change({ ...draft, erg: event.currentTarget.value === "erg" })}>
        <option value="guidance">Guidance · no automatic trainer control</option><option value="erg">ERG · automatic power control</option>
      </select></label>}
      {draft.erg && reference?.erg?.steps.some(step => "point" in step) && <details>
        <summary>Adjust interval targets</summary>
        {reference.erg.steps.map(step => {
          if (!("point" in step)) return null;
          const point = step.point;
          const choice = draft.selections.find(selection => selection.stepId === point.stepId)?.choice ?? point.choice;
          const manual = choice !== "midpoint";
          const name = reference.intervals.find(interval => interval.stepId === point.stepId)?.name ?? "Power interval";
          return <div className="workout-fields" key={point.stepId}>
            <label>{name} · target selection<select value={manual ? "manual" : "midpoint"} onChange={event => model.select(point.stepId, event.currentTarget.value === "manual"
              ? { manual_milliwatts: point.power.requestedMilliwatts } : "midpoint")}>
              <option value="midpoint">Use band midpoint</option><option value="manual">Choose watts within the band</option>
            </select></label>
            {manual && <NumberField label={`${name} · selected watts`} minimum={point.resolvedBandMilliwatts.lower / 1000} maximum={point.resolvedBandMilliwatts.upper / 1000}
              step={0.001} value={choice.manual_milliwatts / 1000} change={value => model.select(point.stepId, { manual_milliwatts: Math.round(value * 1000) })} />}
          </div>;
        })}
      </details>}
    </fieldset>
    {state.kind === "preparing" && <p role="status" className="note">Checking targets…</p>}
    {state.kind === "editing" && state.message && <div>
      <p className="error" role="alert">{state.message}</p>
      <button disabled={blocked || needsSetting} onClick={() => void model.review()}>Retry target review</button>
    </div>}
    {"preparation" in state && <>
      <div className="flex flex-wrap gap-2"><span className="pill text-fg">{state.preparation.totalIntervals} intervals · {draft.heartRate ? "Heart-rate guidance" : state.preparation.mode === "erg" ? "Automatic ERG" : "Guidance"}</span></div>
      <details><summary>Reviewed targets</summary>
        <p className="text-sm">Frozen athlete values · FTP {state.preparation.settings.ftpWatts ?? "not set"} W · maximum HR {state.preparation.settings.maximumHeartRateBpm ?? "not set"} bpm</p>
        <p className="note">Resolved intervals are listed once. Repeat counts remain as saved in the editor.</p>
        <ol className="grid gap-2 p-0">{state.preparation.intervals.map(interval => <li key={interval.stepId} className="panel list-none"><WorkoutInterval interval={interval} /></li>)}</ol>
      </details>
      {state.preparation.erg && <div className="panel grid gap-3 text-sm">
        <details><summary>Trainer rounding</summary><WorkoutRounding preview={state.preparation.erg} /></details>
        {!canStartErg && <p className="text-warn">ERG needs a controllable trainer with no pending commands.</p>}
      </div>}
      <p className="note">Start records your ride. Completing or stopping the workout keeps the recording running until you finish and save it.</p>
    </>}
  </section>;
}
