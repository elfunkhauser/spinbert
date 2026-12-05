import { WorkoutInterval } from "../training/WorkoutInterval";
import { WorkoutRounding } from "../workouts/WorkoutRounding";
import { formatTimestamp } from "../../lib/presentation";
import type { SavedWorkoutPlan } from "../../generated/bindings";

export function HistoricalWorkoutPlan({ plan }: { plan: SavedWorkoutPlan }) {
  return <section className="grid gap-2 panel" aria-label="Saved workout plan">
    <h4 className="mt-3 text-sm font-semibold">{plan.name} · {plan.heartRateMode ? "Heart-rate plan" : plan.mode === "erg" ? "ERG plan" : "Guidance plan"}</h4>
    <p>{plan.activationRecorded ? "Workout activation is recorded." : "Prepared context only. Workout activation is not recorded."} This plan is read-only and cannot resume training.</p>
    <p>Prepared {formatTimestamp(plan.preparedUtcMs)} · profile {plan.settings.revision} · effective {formatTimestamp(plan.settings.effectiveUtcMs)}</p>
    <p>Saved FTP {plan.settings.ftpWatts ?? "not set"} W · saved maximum HR {plan.settings.maximumHeartRateBpm ?? "not set"} bpm</p>
    <details><summary>Saved zones</summary>{[
      { name: "Power", zones: plan.settings.powerZones, unit: "W", basis: "FTP" },
      { name: "Heart rate", zones: plan.settings.heartRateZones, unit: "bpm", basis: "maximum HR" },
    ].map(group => <div key={group.name}><p>{group.name}</p>{group.zones.length === 0 ? <p>No saved zones.</p> : <ul className="prose-list">{group.zones.map(zone => <li key={zone.id}>{zone.id} · {zone.band.kind === "absolute" ? `${zone.band.lower}–${zone.band.upper} ${group.unit}` : `${zone.band.lower / 100}–${zone.band.upper / 100}% ${group.basis}`}</li>)}</ul>}</div>)}</details>
    <p>Authored instructions and resolved targets are listed once per step. They are separate from trainer acknowledgements and measured values.</p>
    <ol className="prose-list">{plan.intervals.map((interval, index) => <li key={interval.stepId}>
      {plan.recipe.intervals[index] && <p>Authored · {plan.recipe.intervals[index].target} · {plan.recipe.intervals[index].ending}</p>}
      <WorkoutInterval interval={interval} planned />
    </li>)}</ol>
    <details><summary>Exact interval order · {plan.sequence.length} intervals</summary><p>{plan.sequence.map(index => `Step ${index}`).join(" → ")}</p></details>
    {plan.erg && <details><summary>Prepared trainer rounding</summary><WorkoutRounding preview={plan.erg} /></details>}
  </section>;
}
