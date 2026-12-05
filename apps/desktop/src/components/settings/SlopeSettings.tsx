import { useRef } from "react";
import type { SlopeControl, TrainerIntent } from "../../generated/bindings";
import { stepAndClamp } from "../../lib/presentation";

export function SlopeSettings({ control, disabled, value, changeTarget }: {
  control: SlopeControl | null; disabled: boolean;
  value: string; changeTarget: (input: HTMLInputElement, command: TrainerIntent, typed: boolean) => void;
}) {
  const gradeInput = useRef<HTMLInputElement>(null);
  if (!control || control.kind === "unavailable") return <p className="note text-sm">Unavailable: {control?.reason ?? "Connect a compatible trainer."}</p>;
  const { range, kind } = control;
  const label = kind === "inclination" ? "Incline" : "Simulated grade";
  function change(input: HTMLInputElement | null, delta?: -1 | 1) {
    if (!input) return;
    if (delta) stepAndClamp(input, delta);
    changeTarget(input, kind === "inclination" ? { kind, tenths_percent: Math.round(input.valueAsNumber * 10) }
      : { kind, grade_hundredths_percent: Math.round(input.valueAsNumber * 100) }, !delta);
  }
  return <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-3">
    <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-end gap-1.5">
      <button type="button" className="stepper" aria-label="Lower grade" disabled={disabled} onClick={() => change(gradeInput.current, -1)}>−</button>
      <label className="min-w-0 text-center">{label} · %<input ref={gradeInput} type="number" required min={range.minimumPercent} max={range.maximumPercent} step={range.incrementPercent}
        value={value} onChange={event => change(event.target)} disabled={disabled} /></label>
      <button type="button" className="stepper" aria-label="Raise grade" disabled={disabled} onClick={() => change(gradeInput.current, 1)}>+</button>
    </div>
    <p className="note">Range {range.minimumPercent}–{range.maximumPercent}%</p>
  </div>;
}
