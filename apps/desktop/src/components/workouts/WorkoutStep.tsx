import { BandFields, DurationField, NumberField } from "./WorkoutFields";
import { WorkoutTarget } from "./WorkoutTarget";
import type { CueDocument, EndDocument, SettingsDocument, StepDocument, RampDocument } from "../../generated/bindings";

type Props = { step: StepDocument; profile: SettingsDocument | null; change: (step: StepDocument) => void };
export function WorkoutStep({ step, profile, change }: Props) {
  const prescription = step.prescription;
  const constant = "constant" in prescription ? prescription.constant : null;
  const ramp = "timed_power_ramp" in prescription ? prescription.timed_power_ramp : null;
  const end = constant?.end;
  const durationMs = ramp?.durationMs ?? (end && end !== "manual" && "time_ms" in end ? end.time_ms : null);
  function changeEnd(next: EndDocument) {
    if (constant) change({ ...step, prescription: { constant: { ...constant, end: next } } });
  }
  const changeRamp = (next: RampDocument) => change({ ...step, prescription: { timed_power_ramp: next } });
  const changeCue = (index: number, next: CueDocument) => change({ ...step, cues: step.cues.map((current, i) => i === index ? next : current) });
  const endpoints = ramp ? "watts" in ramp.endpoints ? ramp.endpoints.watts : ramp.endpoints.ftp_basis_points : null;
  const relativeRamp = ramp !== null && "ftp_basis_points" in ramp.endpoints;
  const scale = relativeRamp ? 100 : 1;
  return <>
    <div className="workout-step-fields">
      <label>Interval name<input value={step.label} onChange={event => change({ ...step, label: event.currentTarget.value })} /></label>
      {constant && <>
        {end && end !== "manual" && "time_ms" in end && <DurationField value={end.time_ms} change={time_ms => changeEnd({ time_ms })} />}
        {end && end !== "manual" && "distance_mm" in end && <NumberField label="Distance · metres" minimum={0.001} step={0.001} value={end.distance_mm / 1000} change={value => changeEnd({ distance_mm: Math.round(value * 1000) })} />}
        <div className="workout-target-fields"><WorkoutTarget target={constant.target} profile={profile} change={target => change({ ...step, prescription: { constant: { ...constant, target } } })} /></div>
      </>}
      {ramp && endpoints && <>
        <DurationField value={ramp.durationMs} change={durationMs => changeRamp({ ...ramp, durationMs })} />
        <div className="workout-target-fields">
          <label>Ramp units<select value={relativeRamp ? "ftp" : "watts"} onChange={event => changeRamp({ ...ramp, endpoints: event.currentTarget.value === "ftp" ? { ftp_basis_points: { from: 5000, to: 10000 } } : { watts: { from: 100, to: 200 } } })}>
            <option value="watts">Watts</option><option value="ftp">% FTP</option>
          </select></label>
          {(["from", "to"] satisfies Array<keyof typeof endpoints>).map(side => <NumberField key={`${relativeRamp}-${side}`} label={`Ramp ${side} · ${relativeRamp ? "% FTP" : "W"}`}
            step={1 / scale} value={endpoints[side] / scale} change={value => {
              const next = { ...endpoints, [side]: Math.round(value * scale) };
              changeRamp({ ...ramp, endpoints: relativeRamp ? { ftp_basis_points: next } : { watts: next } });
            }} />)}
        </div>
      </>}
      <div className="workout-mode-fields">
        <label>Interval type<select value={ramp ? "ramp" : "constant"} onChange={event => change({ ...step, prescription: event.currentTarget.value === "ramp"
          ? { timed_power_ramp: { durationMs: 60_000, endpoints: { watts: { from: 100, to: 200 } } } }
          : { constant: { end: { time_ms: 60_000 }, target: "open" } } })}>
          <option value="constant">Steady target</option><option value="ramp">Power ramp</option>
        </select></label>
        {constant && <label>End interval<select value={end === "manual" ? "manual" : end && "time_ms" in end ? "time" : "distance"}
          onChange={event => changeEnd(event.currentTarget.value === "manual" ? "manual" : event.currentTarget.value === "distance" ? { distance_mm: 1_000_000 } : { time_ms: 60_000 })}>
          <option value="time">After a duration</option><option value="distance">After a distance</option><option value="manual">When I advance manually</option>
        </select></label>}
      </div>
    </div>
    <details><summary>More options</summary>
      <div className="grid gap-3 pt-3">
        <label className="check-field"><input type="checkbox" checked={step.cadenceRpm !== null} onChange={event => change({ ...step, cadenceRpm: event.currentTarget.checked ? { lower: 85, upper: 95 } : null })} />Cadence guidance</label>
        {step.cadenceRpm && <BandFields label="Cadence" unit="rpm" band={step.cadenceRpm} change={band => change({ ...step, cadenceRpm: band })} />}
        <label>Notes<textarea value={step.notes} onChange={event => change({ ...step, notes: event.currentTarget.value })} /></label>
        {step.cues.map((cue, index) => <div className="workout-fields" key={index}>
          <label>Cue text<input required value={cue.text} onChange={event => changeCue(index, { ...cue, text: event.currentTarget.value })} /></label>
          <label>Cue timing<select value={cue.timing === "entry" ? "entry" : "offset"} onChange={event => changeCue(index, { ...cue, timing: event.currentTarget.value === "entry" ? "entry" : { at_ms: 0 } })}>
            <option value="entry">On interval start</option><option value="offset" disabled={durationMs === null}>After an offset</option>
          </select></label>
          {cue.timing !== "entry" && <NumberField label="Cue offset · seconds" step={0.001} maximum={durationMs === null ? undefined : (durationMs - 1) / 1000} value={cue.timing.at_ms / 1000}
            change={seconds => changeCue(index, { ...cue, timing: { at_ms: Math.round(seconds * 1000) } })} />}
          <button type="button" onClick={() => change({ ...step, cues: step.cues.filter((_, i) => i !== index) })}>Remove cue {index + 1}</button>
        </div>)}
        <button type="button" onClick={() => change({ ...step, cues: [...step.cues, { timing: "entry", text: "" }] })}>Add cue</button>
      </div>
    </details>
  </>;
}
