import { ArrowRight, Gamepad2 } from "lucide-react";
import { useId, type Ref } from "react";
import { Card, InfoTip, PopoverClose } from "../base/ui";
import { remoteShortcuts } from "../../lib/remotePreferences";
import type { useRemoteControls } from "../../hooks/useRemoteControls";

const configurableButtons = [{ id: "plus", label: "Right Plus" }, { id: "minus", label: "Left Minus" }, { id: "y", label: "Y" }, { id: "z", label: "Z" }] as const;
export function RemoteSettings({ remote, onEditShortcuts, firstShortcutRef }: {
  remote: ReturnType<typeof useRemoteControls>;
  onEditShortcuts?: () => void;
  firstShortcutRef?: Ref<HTMLSelectElement>;
}) {
  const titleId = useId();
  const { phone } = remote;
  const settings = phone.settings;
  const phoneError = phone.error ?? settings?.error;
  const pairing = settings?.enabled && !settings.qrExpired && (Boolean(settings.qrSvg) || (!settings.connected && !settings.phone));
  return <Card title="Remote control" icon={Gamepad2} id={titleId}>
    {remote.controlLaptop && <button type="button" disabled={remote.busy} onClick={remote.controlLaptop}>Control a laptop</button>}
    {phone.desktop && <div className="grid gap-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className="card-title">Phone</h3>
        <input type="checkbox" role="switch" className="checkbox-switch" aria-label="Phone remote" checked={!!settings?.enabled}
          disabled={phone.busy || !settings}
          onChange={event => void phone.configure(event.currentTarget.checked ? "enable" : "disable")} />
      </div>
      <p role="status" className="flex items-center gap-1.5 text-sm">
        <span className={`dot ${settings?.connected ? "connected" : "offline"}`} aria-hidden="true" />
        <span className="min-w-0 wrap-anywhere">{settings?.connected ? "Connected" : pairing ? "Waiting for phone" : "Not connected"}{settings?.enabled && settings.phone && ` · ${settings.phone}`}</span>
      </p>
      {settings?.enabled && <>
        {settings.lockStateUnavailable && <p className="note">Can't read the screen lock state on this computer, so the phone remote is paused.</p>}
        {pairing && <>
          {settings.address && <p className="font-mono text-xs text-muted">{settings.address}</p>}
          {settings.qrSvg && <div role="img" aria-label="Scan this code in Spinbert on your phone"
            className="w-44 max-w-full [&_svg]:h-auto [&_svg]:w-full" dangerouslySetInnerHTML={{ __html: settings.qrSvg }} />}
          <p className="note">If your firewall asks, allow Spinbert on your private Wi-Fi network.</p>
        </>}
        {settings.qrExpired && <p role="status" className="note">Pairing code expired.</p>}
        {(settings.phone || settings.qrExpired) && <div className="button-row -ml-2 gap-1">
          <button type="button" className="ghost min-h-8 px-2" disabled={phone.busy || !settings.address} onClick={() => void phone.configure("pair")}>
            {settings.qrExpired ? "Create new code" : "Pair another phone"}
          </button>
          {settings.phone && <button type="button" className="ghost min-h-8 px-2" disabled={phone.busy} onClick={() => void phone.configure("forget")}>Forget phone</button>}
        </div>}
      </>}
      {phoneError && <p role="alert" className="error">{phoneError}</p>}
    </div>}
    <div className="grid gap-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className="card-title">Zwift Click</h3>
        <InfoTip label="About connecting the remote">Wake the right Click V2 to connect. Wake both controllers before scanning for paired navigation. Disconnect them from other apps first. Paired mode was tested with firmware 1.1.0.</InfoTip>
      </div>
      <p role="status" className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
        <span className="inline-flex items-center gap-1.5">
          <span className={`dot ${remote.connected ? "connected" : "offline"}`} aria-hidden="true" />
          {remote.connected ? "Connected" : remote.busy ? "Connecting…" : "Not connected"}
        </span>
        <span className="inline-flex items-center gap-2 text-muted">
          <span aria-hidden="true">·</span>
          {(["left", "right"] as const).map(side => {
            const click = remote.clicks[side];
            const status = click ? `Connected · ${click.lastInput ? `Last input ${click.lastInput.toLocaleTimeString()}` : "Awaiting input"}` : "Disconnected";
            return <span key={side} className="inline-flex items-center gap-1" title={status}>
              {side === "left" ? "Left" : "Right"}
              <span className={`dot ${click ? "connected" : "offline"}`} aria-hidden="true" />
              <span className="sr-only"> {status}</span>
            </span>;
          })}
        </span>
      </p>
      {(remote.connected || remote.busy) && <p role="status" className="note">{remote.status}</p>}
      <button type="button" className="justify-self-start" disabled={remote.busy} onClick={() => void (remote.connected ? remote.disconnect() : remote.connect())}>
        {remote.busy ? "Please wait…" : remote.connected ? "Disconnect remote" : "Connect remote"}
      </button>
    </div>
    {remote.error && <p className="error">{remote.error}</p>}
    {onEditShortcuts ? <PopoverClose asChild>
      <button type="button" className="ghost -ml-2 min-h-8 self-start px-2" onClick={onEditShortcuts}>
        Edit button shortcuts <ArrowRight aria-hidden="true" className="size-4" />
      </button>
    </PopoverClose> : <>
      <fieldset className="grid gap-3 border-t border-line pt-5">
        <legend className="float-left flex items-center gap-1 text-sm font-semibold">Paired button shortcuts
          <InfoTip label="How remote buttons work">
            <span className="block">Use the arrows to select a card or move between controls. Press A to enter a card or confirm a control. Press B to cancel or return to the cards.</span>
            <span className="block">Set an ERG target before using the 5 W power shortcuts. Pause/resume controls the ride. Keep Spinbert focused to use the remote.</span>
          </InfoTip>
        </legend>
        {configurableButtons.map((button, index) => <label key={button.id}>{button.label}
          <select ref={index === 0 ? firstShortcutRef : undefined} aria-label={`${button.label} shortcut`}
            value={remote.bindings[button.id]} onChange={event => remote.bind(button.id, event.target.value)}>
            {remoteShortcuts.map(action => <option key={action.id} value={action.id}>{action.label}</option>)}
          </select>
        </label>)}
      </fieldset>
      <button type="button" className="self-start" onClick={remote.reset}>Restore default bindings</button>
    </>}
    {remote.persistenceError && <p role="alert" className="error">Remote preferences could not be read or saved locally. Current selections work in this window; choose again to retry saving.</p>}
  </Card>;
}
