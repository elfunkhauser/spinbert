import { formatMetric, formatMetricWithUnit, formatWorkoutDistance, formatTime } from "../../lib/presentation";
import type { WorkoutIntervalStatus } from "../../generated/bindings";

export function WorkoutIntervalDetails({ interval, planned = false }: { interval: WorkoutIntervalStatus; planned?: boolean }) {
  const target = interval.target;
  const ending = interval.ending;
  return <>
    <span className="block">{ending.kind === "time" ? `Duration · ${formatTime(ending.milliseconds)}` : ending.kind === "distance"
      ? `Distance · ${formatWorkoutDistance(ending.millimetres)} km` : "Advance manually"}</span>
    {target.kind === "open" && <span className="block">Self-paced</span>}
    {target.kind === "power" && <span className="block">Power band · {formatMetric("power", target.lower_watts)}–{formatMetricWithUnit("power", target.upper_watts, "W")} · selected target {formatMetricWithUnit("power", target.setpoint_watts, "W")}</span>}
    {target.kind === "ramp" && <span className="block">Ramp · {formatMetric("power", target.from_watts)} → {formatMetricWithUnit("power", target.to_watts, "W")} · {planned ? "starting" : "current"} target {formatMetricWithUnit("power", target.setpoint_watts, "W")}</span>}
    {target.kind === "heart_rate" && <span className="block">Heart-rate guidance · {target.lower_bpm}–{target.upper_bpm} bpm</span>}
    {interval.cadence && <span className="block">Cadence guidance · {interval.cadence.lower}–{interval.cadence.upper} rpm</span>}
    {interval.notes && <span className="block">{interval.notes}</span>}
  </>;
}

export function WorkoutInterval({ interval, planned }: { interval: WorkoutIntervalStatus; planned?: boolean }) {
  return <div className="workout-interval">
    <h3>{interval.name}</h3>
    <WorkoutIntervalDetails interval={interval} planned={planned} />
    {interval.cues.length > 0 && <ul aria-label="Interval cues">{interval.cues.map((cue, index) => <li key={index}>{cue}</li>)}</ul>}
  </div>;
}
