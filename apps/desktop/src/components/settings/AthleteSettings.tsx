import { Heart } from "lucide-react";
import { memo, useState } from "react";
import { Card, InfoTip } from "../base/ui";
import { errorMessage } from "../../hooks/useTrainingSession";
import { formatTimestamp } from "../../lib/presentation";
import type { useAthleteSettings } from "../../hooks/useAthleteSettings";
import type { ReactNode } from "react";
import { athleteValueFields } from "../../lib/athleteSettingsForm";
import type { AthleteValue, SettingsForm, ZoneForm } from "../../lib/athleteSettingsForm";

const shell = (body: ReactNode) => <Card icon={Heart} title="Athlete" id="athlete-settings-title">{body}</Card>;

type AthleteModel = ReturnType<typeof useAthleteSettings>;

function AthleteValueField({ model, field, required = false }: { model: AthleteModel; field: AthleteValue; required?: boolean }) {
  if (!("form" in model.state)) return null;
  return <label>{athleteValueFields[field].label}<input type="number" min={field === "bodyWeight" ? 30 : 1} max={field === "bodyWeight" ? 250 : undefined} step={1} required={required} value={model.state.form[field]}
    onChange={event => {
      const value = event.currentTarget.value;
      model.change(previous => ({ ...previous, [field]: value }));
    }} /></label>;
}

export function InlineAthleteValue({ model, field }: { model: AthleteModel; field: AthleteValue }) {
  const [error, setError] = useState("");
  if (!("form" in model.state)) return null;
  const value = model.state.form[field];
  return <form className="grid gap-2" onSubmit={event => {
    event.preventDefault();
    setError("");
    void model.save({ field, value: Number(value) }).catch(error => setError(errorMessage(error)));
  }}>
    <fieldset className="flex items-end gap-2 [&_label]:w-24" disabled={model.state.kind === "saving"}>
      <AthleteValueField model={model} field={field} required />
      <button disabled={!value}>Save</button>
    </fieldset>
    {error && <p role="alert" className="error">{error}</p>}
  </form>;
}

export const AthleteSettings = memo(function AthleteSettings({ model }: { model: AthleteModel }) {
  const state = model.state;
  if (state.kind === "unavailable") return shell(<p className="text-sm">Local storage is unavailable.</p>);
  if (state.kind === "loading") return shell(<p role="status" className="text-sm">Loading athlete settings…</p>);
  if (state.kind === "load_failed") return shell(<><p role="alert" className="error">{state.message}</p><button onClick={model.reload}>Retry loading athlete settings</button></>);
  const { form, saved } = state;
  const set = <K extends keyof SettingsForm>(key: K) => (value: SettingsForm[K]) => model.change(previous => ({ ...previous, [key]: value }));
  return shell(<>
    <p className="note">Changes apply to future workouts. <InfoTip label="About athlete settings">Leave unused values empty. Enter zones in order. Adjacent ranges can share a boundary. Earlier workouts keep their original settings.</InfoTip></p>
    {saved && <p className="note">Effective since {formatTimestamp(saved.effectiveUtcMs)}</p>}
    <form onSubmit={event => { event.preventDefault(); void model.save(); }}>
      <fieldset className="grid gap-5" disabled={state.kind === "saving"}>
        <div className="grid grid-cols-2 gap-3 [&_input]:!text-xl [&_input]:!font-semibold">
        <AthleteValueField model={model} field="ftp" />
        <AthleteValueField model={model} field="maximumHeartRate" />
        <AthleteValueField model={model} field="bodyWeight" />
        </div>
        <ZoneEditor family="Power" value={form.power} onChange={set("power")} />
        <ZoneEditor family="Heart rate" value={form.heartRate} onChange={set("heartRate")} />
        {state.kind !== "clean" && <div className="button-row">
          <button className="primary">{state.kind === "saving" ? "Saving athlete settings…" : state.kind === "save_failed" ? "Retry saving athlete settings" : "Save athlete settings"}</button>
          <button type="button" onClick={model.reload}>Discard changes</button>
        </div>}
      </fieldset>
    </form>
    {state.kind === "clean" && <p role="status" className="note text-sm">{state.message}</p>}
    {state.kind === "save_failed" && <p role="alert" className="error">{state.message} Your entries are kept for retry.</p>}
  </>);
});

function ZoneEditor({ family, value, onChange }: { family: "Power" | "Heart rate"; value: ZoneForm; onChange: (value: ZoneForm) => void }) {
  const relative = value.basis === "relative_basis_points";
  const unit = relative ? family === "Power" ? "% FTP" : "% maximum HR" : family === "Power" ? "W" : "bpm";
  return <fieldset className="grid gap-3 border-t border-line pt-5">
    <legend className="float-left text-sm font-semibold">{family} zones</legend>
    <label>{family} zone units<select value={value.basis} onChange={event => {
      const basis = event.currentTarget.value;
      if (basis === "absolute" || basis === "relative_basis_points") onChange({ basis, rows: value.rows.map(row => ({ ...row, lower: "", upper: "" })) });
    }}><option value="relative_basis_points">{family === "Power" ? "% FTP" : "% maximum HR"}</option><option value="absolute">{family === "Power" ? "Watts" : "bpm"}</option></select></label>
    {value.rows.map((row, index) => <div className="zone-row" key={row.id}>
      <label>{family} zone {index + 1} lower · {unit}<input type="number" required step={relative ? 0.01 : 1} value={row.lower}
        onChange={event => onChange({ ...value, rows: value.rows.map(item => item.id === row.id ? { ...item, lower: event.target.value } : item) })} /></label>
      <label>{family} zone {index + 1} upper · {unit}<input type="number" required step={relative ? 0.01 : 1} value={row.upper}
        onChange={event => onChange({ ...value, rows: value.rows.map(item => item.id === row.id ? { ...item, upper: event.target.value } : item) })} /></label>
      <button type="button" className="ghost" onClick={() => onChange({ ...value, rows: value.rows.filter(item => item.id !== row.id) })}>Remove {family.toLowerCase()} zone {index + 1}</button>
    </div>)}
    <button type="button" className="justify-self-start" onClick={() => onChange({ ...value, rows: [...value.rows, { id: crypto.randomUUID(), lower: "", upper: "" }] })}>Add {family.toLowerCase()} zone</button>
  </fieldset>;
}
