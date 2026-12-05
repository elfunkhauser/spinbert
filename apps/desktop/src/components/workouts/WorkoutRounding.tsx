import type { ErgPreview } from "../../generated/bindings";

export function WorkoutRounding({ preview }: { preview: ErgPreview }) {
  return <>
        <p>Trainer range {preview.range.minimumWatts}–{preview.range.maximumWatts} W · increment {preview.range.incrementWatts} W</p>
        <ul className="prose-list">{preview.steps.map(step => "point" in step ? <li key={step.point.stepId}>
          Requested {step.point.power.requestedMilliwatts / 1000} W → trainer command {step.point.power.commandWatts} W · rounding {step.point.power.errorMilliwatts / 1000} W{step.point.outsideAuthoredBand ? " · outside the authored band" : ""}
        </li> : <li key={step.ramp.stepId}>Ramp commands {step.ramp.from.commandWatts} → {step.ramp.to.commandWatts} W · maximum rounding {step.ramp.maximumErrorMilliwatts / 1000} W</li>)}</ul>
  </>;
}
