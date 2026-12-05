import { useState } from "react";
import type { WheelSetting } from "../../generated/bindings";

export function WheelCircumference({ setting, busy, save }: {
  setting: WheelSetting;
  busy: boolean;
  save: (millimeters: number | null) => Promise<unknown>;
}) {
  // Remounted (keyed) when the saved circumference changes, which resets the draft.
  const [draft, setDraft] = useState(setting.circumferenceMm?.toString() ?? "");
  if (!setting.wheelObserved) return <p className="note">Wheel data not observed. Crank-only sensors do not need a wheel circumference.</p>;
  return <form className="grid gap-2" onSubmit={event => { event.preventDefault(); void save(Number(draft)); }}>
    <label>Wheel circumference (mm)
      <input type="number" min="1" max="10000" step="1" required value={draft}
        disabled={busy} onChange={event => setDraft(event.currentTarget.value)} />
    </label>
    <p className="note">{setting.circumferenceMm === null ? "Not configured. Wheel speed and distance remain unavailable." : `Saved: ${setting.circumferenceMm} mm. Wheel speed and distance are estimates.`}</p>
    <div className="button-row">
      <button type="submit" className="primary" disabled={busy}>Save circumference</button>
      <button type="button" disabled={busy || setting.circumferenceMm === null} onClick={() => void save(null)}>Clear circumference</button>
    </div>
    <p className="note">Use the measured circumference for this wheel source. Changes require fresh wheel readings; previous ride data stays unchanged.</p>
  </form>;
}
