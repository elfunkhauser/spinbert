import { useLayoutEffect, useRef } from "react";
import { formatDuration, parseDuration } from "../../lib/presentation";
import type { BandDocument } from "../../generated/bindings";

export function NumberField({ label, value, change, step = 1, minimum = 0, maximum, hideLabel }: {
  label: string; value: number; change: (value: number) => void; step?: number; minimum?: number; maximum?: number; hideLabel?: boolean;
}) {
  const input = useRef<HTMLInputElement>(null);
  // Keep the focused input's draft, sync external values when unfocused, and reset when the label changes.
  useLayoutEffect(() => {
    if (input.current && document.activeElement !== input.current) input.current.value = Number.isFinite(value) ? String(value) : "";
  }, [value, label]);
  return <label><span className={hideLabel ? "sr-only" : undefined}>{label}</span><input ref={input} key={label} type="number" required min={minimum} max={maximum} step={step}
    defaultValue={Number.isFinite(value) ? value : ""} onChange={event => {
      const next = event.currentTarget.valueAsNumber;
      if (Number.isFinite(next)) change(next);
    }} /></label>;
}
export function DurationField({ label = "Duration", value, minimum = 1000, change }: {
  label?: string; value: number; minimum?: number; change: (ms: number) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const display = formatDuration(value);
  useLayoutEffect(() => {
    if (input.current && document.activeElement !== input.current) input.current.value = display;
  }, [display]);
  return <label>{label}<input ref={input} required defaultValue={display} placeholder="e.g. 5:00, 10m, 1h"
    onChange={({ currentTarget }) => {
      const ms = parseDuration(currentTarget.value);
      currentTarget.setCustomValidity(ms !== null && ms >= minimum ? "" : "Use e.g. 5:00, 10m or 1h 30m");
    }}
    onKeyDown={event => { if (event.key === "Enter" && event.currentTarget.validity.valid) event.currentTarget.blur(); }}
    onBlur={({ currentTarget }) => {
      if (currentTarget.value === display || !currentTarget.validity.valid) return;
      const ms = parseDuration(currentTarget.value);
      if (ms !== null) {
        currentTarget.value = formatDuration(ms);
        change(ms);
      }
    }} /></label>;
}

export function BandFields({ label, band, change, scale = 1, unit }: {
  label: string; band: BandDocument; change: (band: BandDocument) => void; scale?: number; unit: string;
}) {
  return <div className="workout-fields">
    {(["lower", "upper"] as const).map(side => <NumberField key={side} label={`${label} ${side} · ${unit}`} value={band[side] / scale} step={1 / scale}
      change={value => change({ ...band, [side]: Math.round(value * scale) })} />)}
  </div>;
}
