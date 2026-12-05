import { LayoutDashboard } from "lucide-react";
import { Card } from "../base/ui";
import type { usePowerDisplay } from "../../hooks/usePowerDisplay";
import type { useSpeedDisplay } from "../../hooks/useSpeedDisplay";

export function DashboardSettings({ disabled, onCustomize, powerDisplay, speedDisplay }: {
  disabled: boolean; onCustomize: () => void; powerDisplay: ReturnType<typeof usePowerDisplay>;
  speedDisplay: ReturnType<typeof useSpeedDisplay>;
}) {
  return <Card title="Start page" icon={LayoutDashboard} id="dashboard-settings-title">
    <p className="note">Choose which sections and metric tiles appear on Ride.</p>
    <button type="button" className="justify-self-start" disabled={disabled} onClick={onCustomize}>Customize start page</button>
    <label>Power display
      <select value={powerDisplay.mode} onChange={event => powerDisplay.select(event.currentTarget.value === "instant" ? "instant" : "3s")}>
        <option value="3s">3 s</option>
        <option value="instant">Instant</option>
      </select>
    </label>
    {powerDisplay.saveError && <p role="alert">Could not save your power display preference on this device.</p>}
    <label>Speed
      <select value={speedDisplay.mode} disabled={speedDisplay.busy} onChange={event => speedDisplay.select(event.currentTarget.value === "trainer" ? "trainer" : "virtual")}>
        <option value="virtual">Virtual</option>
        <option value="trainer">Trainer</option>
      </select>
    </label>
    {speedDisplay.needsWeight && <p className="note">Enter your weight for virtual speed. Using Trainer speed.</p>}
    {speedDisplay.saveError && <p role="alert">Could not apply or save your speed preference on this device.</p>}
  </Card>;
}
