import { useEffect, useRef, useState } from "react";
import { Tabs } from "radix-ui";
import { SlopeSettings } from "./SlopeSettings";
import { Card, InfoTip, tabClass } from "../base/ui";
import { confirmedErgWatts, confirmedTrainerSetting, stepAndClamp, trainerCapability, trainerControlMessage } from "../../lib/presentation";
import { maximumStartingWatts, minimumStartingWatts, readStartingPower, startingPowerKey } from "../../lib/trainerPreferences";
import type { TrainerIntent, TrainerControl, WorkoutStatus } from "../../generated/bindings";

function StartingPowerSettings() {
  const [preference, setPreference] = useState(readStartingPower);
  const [error, setError] = useState(false);
  function save(next: typeof preference) {
    try {
      localStorage.setItem(startingPowerKey, JSON.stringify(next));
      setPreference(next);
      setError(false);
    } catch {
      setError(true);
    }
  }

  return <div className="grid gap-3 border-b border-line pb-4">
    <label className="check-field">
      <input type="checkbox" role="switch" checked={preference.enabled}
        onChange={event => save({ ...preference, enabled: event.currentTarget.checked })} />
      Set a starting power when the trainer connects
    </label>
    <label className="w-36">Starting power · W
      <input type="number" required min={minimumStartingWatts} max={maximumStartingWatts} step={1}
        key={preference.watts} defaultValue={preference.watts} disabled={!preference.enabled}
        onBlur={({ currentTarget }) => {
          if (currentTarget.validity.valid) save({ ...preference, watts: currentTarget.valueAsNumber });
          else currentTarget.value = String(preference.watts);
        }} onKeyDown={event => { if (event.key === "Enter" && event.currentTarget.reportValidity()) event.currentTarget.blur(); }} />
    </label>
    {error && <p className="error" role="alert">Spinbert couldn't save your starting power.</p>}
  </div>;
}

function trainerTargetLocked(control: TrainerControl | null, cleanupRequested: boolean) {
  return cleanupRequested || control?.editRevision == null || !control.ready || !control.owned
    || control.pending?.kind === "stop" || control.queued?.kind === "stop";
}

export function canNudge(control: TrainerControl | null, busy: boolean, cleanupRequested: boolean) {
  return !busy && !trainerTargetLocked(control, cleanupRequested) && !!control?.powerRange
    && (confirmedErgWatts(control.acknowledged) !== null || control.pending?.kind === "power" || control.queued?.kind === "power");
}

export function TrainerSettings({ ergWorkout, selfPacedTest, cancelEdit, cleanupRequested, connected, control, busy, send, nudgePower, nudgeRevision, showTitle = false }: {
  cleanupRequested: boolean; ergWorkout?: WorkoutStatus["state"]; cancelEdit: () => void; connected: boolean; control: TrainerControl | null; busy: boolean; showTitle?: boolean;
  selfPacedTest?: boolean; send: (command: TrainerIntent, typed?: boolean) => void;
  nudgePower: (delta: -10 | -5 | 5 | 10) => Promise<unknown>; nudgeRevision?: number;
}) {
  const [selectedMode, setMode] = useState("erg");
  const mode = selfPacedTest && selectedMode === "erg" ? "resistance" : selectedMode;
  const [draft, setDraft] = useState<string | null>(null);
  const resistanceInput = useRef<HTMLInputElement>(null);

  const resistance = control?.resistanceControl;
  const range = control?.powerRange;
  const ready = control?.ready ?? false;
  const owned = control?.owned ?? false;
  const pending = !!control?.pending || !!control?.queued;
  const canAcquire = connected && control?.canAcquire;
  const targetLocked = trainerTargetLocked(control, cleanupRequested);
  const locked = targetLocked || busy;
  const canAdjust = !targetLocked && !!range;
  const acknowledged = control?.acknowledged;
  const confirmedWatts = confirmedErgWatts(acknowledged);

  const confirmed = mode === "erg" ? confirmedWatts :
    mode === "resistance" && acknowledged?.kind === "resistance" ? acknowledged.tenths_level / 10 :
    mode === "inclination" && acknowledged?.kind === "inclination" ? acknowledged.tenths_percent / 10 :
    mode === "simulation" && acknowledged?.kind === "simulation" ? acknowledged.grade_hundredths_percent / 100 : null;
  const initial = mode === "resistance" && resistance?.kind === "available" ? resistance.minimum_level : mode === "erg" ? "" : 0;
  const shown = draft ?? String(confirmed ?? initial);
  const needsErgStop = mode !== "erg" && (ergWorkout?.kind === "running" || control?.ergStopRequired);
  useEffect(() => {
    setDraft(null);
    return cancelEdit;
  }, [cancelEdit, control?.generation, control?.editRevision, cleanupRequested, ready, owned, ergWorkout?.kind, selfPacedTest]);
  useEffect(() => {
    if (draft !== null && draft !== "" && Number(draft) === confirmed) setDraft(null);
  }, [draft, confirmed]);
  function changeTarget(input: HTMLInputElement, command: TrainerIntent, typed = true) {
    cancelEdit();
    if (targetLocked) return;
    setDraft(input.value);
    if (input.value === "" || !input.validity.valid) return;
    send(needsErgStop ? { kind: "stop" } : command, typed);
  }
  function changeResistance(input: HTMLInputElement | null, delta?: -1 | 1) {
    if (!input) return;
    if (delta) stepAndClamp(input, delta);
    changeTarget(input, { kind: "resistance", tenths_level: Math.round(input.valueAsNumber * 10) }, !delta);
  }
  const nudgeAvailable = canNudge(control, busy, cleanupRequested);
  useEffect(() => { setDraft(null); }, [nudgeRevision]);

  return <Card title="Trainer control" id="trainer-settings-label" hideTitle={!showTitle} className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-5">
    {showTitle && <StartingPowerSettings />}
    {connected && <strong>{trainerCapability(control)}</strong>}
    {/* While in control the confirmed setting below says it all; the message stays for screen readers. */}
    <div className={owned && !control?.controlFailed && !control?.stopNotice ? "sr-only" : "flex flex-wrap items-start gap-2"}>
      <p role="status" className="note flex-[1_1_9rem] text-sm">{control ? trainerControlMessage(control) : "Connect a compatible FTMS trainer to control its resistance."}</p>
      {canAcquire && <button className="primary" disabled={cleanupRequested || busy || pending} onClick={() => void send({ kind: "acquire" })}>{control.confirmationRequired ? "Retry trainer control" : "Start trainer"}</button>}
    </div>

    <Tabs.Root value={mode} activationMode="manual" className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-5" onValueChange={next => {
      cancelEdit();
      setDraft(null);
      setMode(next);
    }}>
      <Tabs.List aria-label="Trainer mode" className="grid grid-cols-2 gap-1 rounded-xl bg-control p-1">
        <Tabs.Trigger value="erg" disabled={selfPacedTest} className={tabClass}>ERG</Tabs.Trigger>
        <Tabs.Trigger value="resistance" className={tabClass}>Resistance</Tabs.Trigger>
        <Tabs.Trigger value="inclination" className={tabClass}>Incline</Tabs.Trigger>
        <Tabs.Trigger value="simulation" className={tabClass}>Simulated grade</Tabs.Trigger>
      </Tabs.List>

      {needsErgStop && <p className="note text-sm">Changing this target first stops ERG. After the trainer confirms Stop, choose the new target.</p>}
      <Tabs.Content value="erg" forceMount className="grid gap-4 data-[state=inactive]:hidden">
        {ready && !range && <p className="note text-sm">ERG unavailable: the trainer did not provide a valid supported power range.</p>}
        <div className="erg-stepper grid grid-cols-[2.75rem_2.75rem_minmax(0,1fr)_2.75rem_2.75rem] items-end gap-1">
          <button type="button" className="stepper" aria-label="Lower target by 10 W" disabled={!nudgeAvailable} onClick={() => void nudgePower(-10)}>−10</button>
          <button type="button" className="stepper" aria-label="Lower target by 5 W" disabled={!nudgeAvailable} onClick={() => void nudgePower(-5)}>−5</button>
          <label className="min-w-0 text-center">Target power · W
            <input type={canAdjust ? "number" : "text"} required min={range?.minimumWatts} max={range?.maximumWatts} step={range?.incrementWatts || 1}
              className="numeric min-w-0 !text-center !font-bold" value={mode === "erg" && canAdjust ? shown : confirmedWatts ?? ""} onChange={event => {
                changeTarget(event.target, { kind: "power", watts: event.target.valueAsNumber });
              }} disabled={!canAdjust}
              placeholder={canAdjust ? `${range.minimumWatts}–${range.maximumWatts}` : "—"} />
          </label>
          <button type="button" className="stepper" aria-label="Raise target by 5 W" disabled={!nudgeAvailable} onClick={() => void nudgePower(5)}>+5</button>
          <button type="button" className="stepper" aria-label="Raise target by 10 W" disabled={!nudgeAvailable} onClick={() => void nudgePower(10)}>+10</button>
        </div>
      </Tabs.Content>

      <Tabs.Content value="resistance" forceMount className="grid gap-4 data-[state=inactive]:hidden">
        {resistance?.kind === "available" ? <>
          <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-end gap-1.5">
            <button type="button" className="stepper" aria-label="Lower resistance" disabled={locked} onClick={() => changeResistance(resistanceInput.current, -1)}>−</button>
            <label className="min-w-0 text-center">Resistance · level<input ref={resistanceInput} type="number" required
              min={resistance.minimum_level} max={resistance.maximum_level} step={resistance.increment_level}
              value={shown} onChange={event => changeResistance(event.target)} disabled={targetLocked} /></label>
            <button type="button" className="stepper" aria-label="Raise resistance" disabled={locked} onClick={() => changeResistance(resistanceInput.current, 1)}>+</button>
          </div>
          <p className="note flex items-center gap-1">Levels {resistance.minimum_level}–{resistance.maximum_level}<InfoTip label="About resistance levels"><span className="block">Available range {resistance.minimum_level}–{resistance.maximum_level} levels · increment {resistance.increment_level}.</span></InfoTip></p>
        </> : <p className="note">Resistance unavailable: {resistance?.reason ?? "Connect a compatible trainer."}</p>}
      </Tabs.Content>

      <Tabs.Content value="inclination">
        <SlopeSettings control={control?.slopeControl ?? null} disabled={targetLocked} value={shown} changeTarget={changeTarget} />
      </Tabs.Content>
      <Tabs.Content value="simulation">
        <SlopeSettings control={control?.simulationControl ?? null} disabled={targetLocked} value={shown} changeTarget={changeTarget} />
      </Tabs.Content>
    </Tabs.Root>

    <div className="flex min-w-0 items-center gap-1 text-sm text-muted">
      <span className="truncate text-fg">Confirmed: {confirmedTrainerSetting(control) ?? "—"}</span>
      <InfoTip label="How trainer control works">
        <span className="block">Confirmed setting: {control?.acknowledgedSetting ?? "—"}</span>
        <span className="block">Requested: {control?.requestedSetting ?? "—"}</span>
        {range && <span className="block">Supported {range.minimumWatts}–{range.maximumWatts} W · increment {range.incrementWatts} W</span>}
        <span className="block">Typed targets are sent after one second and wait for trainer confirmation. The trainer keeps its last confirmed setting when you pause or finish a ride, or pause or end a workout.</span>
      </InfoTip>
    </div>
  </Card>;
}
