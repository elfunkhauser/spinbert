import { Bike, Bluetooth, Check, Gamepad2, Heart, Loader2, Pencil, Zap, type LucideIcon } from "lucide-react";
import { useId, useLayoutEffect, useRef, type ComponentProps, type ReactNode, type Ref } from "react";
import { Popover } from "../base/ui";
import { branding } from "../../lib/branding";
import { ScanBluetooth, SensorConnectionControls, TrainerConnectionControl, TrainerDetails } from "./DeviceControls";
import { RecordingHeader } from "./RecordingControls";
import { RemoteSettings } from "../settings/RemoteSettings";
import { trainerControlMessage, trainerCapability, connectionDot, formatLivePower, formatMetric, formatTime, isAdditionalSensorForProtocol, recordingLabels } from "../../lib/presentation";
import type { RecordingStatus } from "../../generated/bindings";
import type { useRemoteControls } from "../../hooks/useRemoteControls";
import type { useTrainingSession } from "../../hooks/useTrainingSession";

// Always-visible ride HUD: connection, recording and the two numbers that matter mid-ride.
export function StatusBar({ session, remote, startPageEdit, onReturnToRide, onEditShortcuts, showReadout = true, phoneRide = false }: {
  session: ReturnType<typeof useTrainingSession>;
  remote: ReturnType<typeof useRemoteControls>;
  showReadout?: boolean;
  onReturnToRide?: () => void;
  onEditShortcuts: () => void;
  phoneRide?: boolean;
  startPageEdit?: { ref: Ref<HTMLButtonElement>; enabled: boolean; editing: boolean; onToggle: () => void };
}) {
  const snapshot = session.snapshot;
  const recording = snapshot?.recording;
  const connection = snapshot?.connection ?? "disconnected";
  const simulated = snapshot?.device?.simulated || snapshot?.sensors.some(sensor => sensor.device?.simulated);
  const heartMetric = recording?.metrics.find(metric => metric.metric === "heart_rate");
  const heartSource = heartMetric?.value != null ? heartMetric.source : null;
  const heartSensors = snapshot?.sensors.filter(sensor => isAdditionalSensorForProtocol(sensor, "heart_rate", snapshot.device?.id));
  const heartSensor = heartSource ? snapshot?.sensors.find(sensor => sensor.deviceId === heartSource.deviceId)
    : heartSensors?.find(sensor => sensor.connected) ?? heartSensors?.[0];
  const heartLabel = heartSource ? heartSensor?.device?.name
    ?? (snapshot?.device?.id === heartSource.deviceId ? snapshot.device.name : session.devices.find(device => device.id === heartSource.deviceId)?.name)
    ?? heartSource.deviceId
    : heartSensor?.connected ? heartSensor.device?.name ?? "Heart rate" : heartSensor?.connecting ? "Connecting…" : "No heart rate";
  const otherSensors = snapshot?.sensors.filter(sensor => sensor.connected && sensor.deviceId !== snapshot.device?.id && sensor !== heartSensor) ?? [];
  const editLabel = startPageEdit?.editing ? "Done editing start page" : "Edit start page";
  const Readout = onReturnToRide ? "button" : "div";
  const EditIcon = startPageEdit?.editing ? Check : Pencil;
  const clickLabel = remote.phone.settings?.connected ? "Phone connected" : remote.rightOnly ? "Right controller only" : remote.connected ? "Both Clicks" : remote.clicks.left ? "Left Click" : remote.clicks.right ? "Right Click" : remote.phone.desktop ? "Connect phone" : "No remote";
  const header = useRef<HTMLElement>(null);
  const editShortcutsOnClose = useRef(false);
  const extraNames = otherSensors.map(sensor => sensor.device?.name ?? "Sensor").join(", ");
  useLayoutEffect(() => {
    const bar = header.current;
    if (!bar || phoneRide || typeof ResizeObserver === "undefined") return;
    // Container queries handle the usual widths. Bluetooth names can be arbitrarily long.
    const fitNames = () => {
      delete bar.dataset.compactDevices;
      if ([...bar.querySelectorAll(".pill .truncate")].some(name => name.scrollWidth > name.clientWidth)) {
        bar.dataset.compactDevices = "";
      }
    };
    fitNames();
    const observer = new ResizeObserver(fitNames);
    observer.observe(bar);
    return () => { observer.disconnect(); delete bar.dataset.compactDevices; };
  }, [phoneRide, showReadout, connection, snapshot?.device?.name, heartLabel, clickLabel, simulated, extraNames]);
  return <header ref={header} className={`ride-status flex min-h-16 flex-none items-center gap-3 border-b border-line px-6 py-2${phoneRide ? " phone-ride-status" : ""}`}>
    <img className="phone-mark hidden size-7" src="/brand-mark.svg" alt={branding.name} />
    <div className="status-wordmark mr-2 flex-none font-brand text-2xl font-black lowercase italic leading-none tracking-tight" title={branding.tagline}>{branding.name}</div>
    {phoneRide && recording && <RecordingHeader recording={recording ?? null} phone />}
    <DeviceBadge icon={Bike} label="Trainer settings" simulated={phoneRide && simulated}
      status={{ connected: connection === "connected", connecting: connection === "connecting" }}
      text={connection === "connected" ? snapshot?.device?.name ?? "Trainer" : connection === "connecting" ? "Connecting…" : "No trainer"}>
      <TrainerConnectionControl session={session} />
      {connection === "connected" && <strong>{trainerCapability(snapshot?.trainerControl)}</strong>}
      {(snapshot?.trainerControl?.controlFailed || snapshot?.trainerControl?.stopNotice) &&
        <p role="status">{trainerControlMessage(snapshot.trainerControl)}</p>}
      <TrainerDetails session={session} />
      <ScanBluetooth session={session} />
    </DeviceBadge>
    <DeviceBadge icon={Heart} label="Heart rate settings"
      status={heartSource ? { connected: heartSource.available, connecting: false } : heartSensor} text={heartLabel}>
      <SensorConnectionControls session={session} protocol="heart_rate" />
      <ScanBluetooth session={session} />
    </DeviceBadge>
    <DeviceBadge icon={Gamepad2} label="Remote settings" className="max-h-(--radix-popover-content-available-height)"
      onCloseAutoFocus={event => {
        if (!editShortcutsOnClose.current) return;
        editShortcutsOnClose.current = false;
        event.preventDefault();
        onEditShortcuts();
      }}
      status={{ connected: Boolean(remote.phone.settings?.connected || remote.clicks.left || remote.clicks.right), connecting: false }} text={clickLabel}>
      <RemoteSettings remote={remote} onEditShortcuts={() => { editShortcutsOnClose.current = true; }} />
    </DeviceBadge>
    {otherSensors.length > 0 && <span className="pill min-w-0" title={extraNames} aria-label={extraNames}><span className="dot live" /><Bluetooth className="size-3.5 flex-none" /><span className="truncate">{extraNames}</span></span>}
    {simulated && !phoneRide && <span className="simulation-chip pill flex-none text-warn"><span className="status-long">SIMULATION · SYNTHETIC DATA</span><abbr className="phone-mark hidden no-underline" title="Simulation · synthetic data">SIM</abbr></span>}
    <span role="status" className="ml-1 flex min-w-0 items-center gap-1.5 truncate whitespace-nowrap text-sm text-muted">
      {session.busy ? <><Loader2 className="size-3.5 animate-spin" aria-hidden="true" /><span>{session.busy}…</span></> : session.ready ? null : "Starting…"}
    </span>
    {remote.error && <p role="alert" className="error min-w-0 wrap-anywhere">{remote.error}</p>}

    {/* The ride view already shows these large; elsewhere they keep the ride in sight. */}
    {startPageEdit ? <button type="button" ref={startPageEdit.ref}
      className={phoneRide ? "ghost bg-control" : `ghost ml-auto h-8 min-h-0 flex-none rounded-lg ${startPageEdit.editing ? "px-2 py-0" : "w-8 p-0"}`}
      aria-label={editLabel} title={editLabel} aria-pressed={startPageEdit.editing}
      disabled={!startPageEdit.enabled} onClick={startPageEdit.onToggle}>
      <EditIcon className="size-4" aria-hidden="true" />
      {startPageEdit.editing && !phoneRide && "Done"}
    </button> : showReadout && <Readout className="desktop-readout ml-auto flex flex-none items-center gap-5" onClick={onReturnToRide}
      title={onReturnToRide ? "Return to Ride" : undefined}><RideReadout recording={recording} displayWatts={session.powerDisplay.watts} showTime={!phoneRide} /></Readout>}
  </header>;
}

export function RideReadout({ recording, displayWatts, showTime = true }: { recording?: RecordingStatus | null; displayWatts: number | null; showTime?: boolean }) {
  const heartRate = recording?.metrics.find(item => item.metric === "heart_rate")?.value ?? null;
  const state = recording?.state ?? "idle";
  return <>
    <Hud icon={Zap} className="text-accent-fg" value={formatLivePower(displayWatts)} unit="W" />
    <Hud icon={Heart} className="text-heart" value={formatMetric("heart_rate", heartRate)} unit="bpm" />
    {showTime && (state === "recording" || state === "paused") && <span className="flex items-center gap-2 border-l border-line pl-5">
      <span className={`dot ${state === "recording" ? "rec" : "warn"}`} />
      <span className="flex flex-col leading-none">
        <span className="numeric text-2xl font-bold">{formatTime(recording?.activeMs ?? "0")}</span>
        <span className="text-sm font-semibold uppercase tracking-widest text-muted">{recordingLabels[state] ?? "Not recording"}</span>
      </span>
    </span>}
  </>;
}

function DeviceBadge({ icon: Icon, label, status, text, children, simulated, onCloseAutoFocus, className = "max-h-[min(32rem,var(--radix-popover-content-available-height))]" }: {
  icon: LucideIcon; label: string; status: Parameters<typeof connectionDot>[0]; text: string; children: ReactNode; simulated?: boolean;
  onCloseAutoFocus?: ComponentProps<typeof Popover>["onCloseAutoFocus"];
  className?: string;
}) {
  const deviceName = useId();
  return <Popover align="start" aria-label={label} onCloseAutoFocus={onCloseAutoFocus}
    className={`scroll-area w-[380px] max-w-(--radix-popover-content-available-width) gap-3 [&>.card]:p-0 ${className}`}
    trigger={
      <button type="button" className={`pill min-h-0 min-w-0 border-0 hover:bg-raised hover:text-fg${simulated ? " relative" : ""}`} aria-label={label} aria-describedby={deviceName} title={text}>
        <span className={`dot ${connectionDot(status)}`} />
        <Icon className="size-3.5 flex-none" aria-hidden="true" />
        <span id={deviceName} className="truncate">{text}{simulated && " · Simulation · synthetic data"}</span>
        {simulated && <abbr className="absolute -right-0.5 top-0 rounded-full bg-surface px-0.5 text-[0.5rem] leading-tight text-warn no-underline" title="Simulation · synthetic data" aria-hidden="true">SIM</abbr>}
      </button>
    }>
    {children}
  </Popover>;
}

function Hud({ icon: Icon, className, value, unit }: { icon: typeof Zap; className: string; value: string; unit: string }) {
  return <span className="flex items-baseline gap-1.5">
    <Icon className={`size-4 self-center ${className}`} strokeWidth={2.5} />
    <span className="numeric min-w-[3ch] text-right text-2xl font-bold">{value}</span>
    <span className="text-xs text-muted">{unit}</span>
  </span>;
}
