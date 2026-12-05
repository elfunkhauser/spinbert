import { Bluetooth, Radar } from "lucide-react";
import { useId, useState } from "react";
import { Card } from "../base/ui";
import { WheelCircumference } from "./WheelCircumference";
import { connectionDot, isAdditionalSensorForProtocol, recordingAvailability } from "../../lib/presentation";
import type { EquipmentRequest, useTrainingSession } from "../../hooks/useTrainingSession";
import type { DeviceSummary, MeasurementProtocol } from "../../generated/bindings";

type ConnectionProps = { session: ReturnType<typeof useTrainingSession> };
const sensorLabels = {
  heart_rate: "Heart rate",
  csc: "Cadence / speed",
  cycling_power: "Power meter",
} satisfies Record<Exclude<MeasurementProtocol, "ftms">, string>;

export function DeviceControls({ session, showTitle = false }: ConnectionProps & { showTitle?: boolean }) {
  const trainerWheel = session.snapshot?.recording?.wheelSettings.find(setting => setting.deviceId === session.snapshot?.device?.id);
  return <Card title="Equipment" icon={Bluetooth} id="device-label" hideTitle={!showTitle}
    actions={<ScanBluetooth session={session} />} className="grid gap-4">
    <TrainerConnectionControl session={session} />
    {trainerWheel && <WheelCircumference key={`${trainerWheel.deviceId}:${trainerWheel.circumferenceMm}`} setting={trainerWheel}
      busy={!session.ready || session.busy !== null || session.snapshot?.recording?.storage === "unavailable"}
      save={millimeters => session.setCircumference(trainerWheel.deviceId, millimeters)} />}
    <SensorConnectionControls session={session} protocol="heart_rate" />
    <SensorConnectionControls session={session} protocol="csc" />
    <SensorConnectionControls session={session} protocol="cycling_power" />
    <TrainerDetails session={session} />
  </Card>;
}

export function ScanBluetooth({ session }: ConnectionProps) {
  const request = session.equipmentRequests.get(null);
  const nothingFound = session.trainers.length === 0 && session.additionalSensors.length === 0 && !session.snapshot?.sensors.length;
  return <div className="grid gap-2 justify-items-end">
    <button className={nothingFound ? "primary" : ""} disabled={!session.ready || request?.kind === "Scanning"} onClick={() => void session.scan()}><Radar className="size-4" />Scan Bluetooth</button>
    {request?.kind === "error" && <p role="alert" className="error">{request.message}</p>}
  </div>;
}

export function TrainerConnectionControl({ session }: ConnectionProps) {
  const { state } = recordingAvailability(session.snapshot?.recording ?? null);
  const connection = session.snapshot?.connection ?? "disconnected";
  const current = connection === "disconnected" ? null : session.snapshot?.device;
  return <DeviceConnectionControl label="Trainer · Bluetooth FTMS" name="trainer" devices={session.trainers}
    current={current}
    selectedId={session.selectedId} onSelect={session.setSelectedId}
    active={connection !== "disconnected"} connecting={connection === "connecting"} busy={!session.ready}
    disconnectReason={state === "recording" ? "Pause the ride to disconnect the trainer." : undefined}
    request={session.equipmentRequests.get(current?.id ?? session.selectedId)}
    connect={session.connect} disconnect={session.disconnect} />;
}

export function SensorConnectionControls({ session, protocol }: ConnectionProps & { protocol: keyof typeof sensorLabels }) {
  const [selection, setSelection] = useState("");
  const { snapshot } = session;
  const trainerId = snapshot?.device?.id;
  const devices = session.additionalSensors.filter(device => device.advertisedProtocols.includes(protocol));
  const sensors = (snapshot?.sensors ?? []).filter(sensor => isAdditionalSensorForProtocol(sensor, protocol, trainerId)
    || devices.some(device => device.id === sensor.deviceId));
  const activeSensors = sensors.filter(sensor => sensor.connected || sensor.connecting);
  const selectedId = devices.some(device => device.id === selection) || activeSensors.some(sensor => sensor.deviceId === selection)
    ? selection
    : activeSensors[0]?.deviceId ?? devices[0]?.id ?? "";
  const selectedSensor = activeSensors.find(sensor => sensor.deviceId === selectedId);
  const label = sensorLabels[protocol];
  const listedIds = new Set(sensors.map(sensor => sensor.deviceId));
  for (const device of devices) {
    if (device.id !== selectedId && session.equipmentRequests.has(device.id)) listedIds.add(device.id);
  }
  return <>
    <DeviceConnectionControl label={label} name="sensor" devices={devices}
      current={selectedSensor?.connected ? selectedSensor.device : null}
      selectedId={selectedId} onSelect={setSelection} active={!!selectedSensor} connecting={selectedSensor?.connecting} busy={!session.ready}
      request={session.equipmentRequests.get(selectedId)}
      connect={() => session.connectSensor(selectedId)} disconnect={() => session.disconnectSensor(selectedId)} />
    <ul className="grid gap-2 p-0 empty:hidden" aria-label={`${label} connection status`}>
      {[...listedIds].map(id => {
        const sensor = sensors.find(sensor => sensor.deviceId === id);
        const device = sensor?.device ?? devices.find(device => device.id === id);
        const request = session.equipmentRequests.get(id);
        const selected = id === selectedId;
        const connecting = sensor?.connecting || request?.kind === "Connecting";
        const disconnecting = request?.kind === "Disconnecting";
        // Show one circumference setting for a sensor that appears in both wheel-capable rows.
        const wheel = sensor?.connected && (protocol === "csc" || (protocol === "cycling_power" && !isAdditionalSensorForProtocol(sensor, "csc", trainerId)))
          ? snapshot?.recording?.wheelSettings.find(setting => setting.deviceId === id)
          : undefined;
        if (selected && !sensor?.error && !sensor?.connecting && !wheel) return null;
        return <li key={id} className="grid gap-3 rounded-xl bg-raised px-3 py-2.5 text-sm">
          <div className="flex min-w-0 flex-wrap items-center justify-between gap-3">
            <span className="flex min-w-0 items-center gap-2">
              <span className={`dot ${connectionDot({ connecting, connected: sensor?.connected ?? false })}`} />
              <Bluetooth className="size-3.5 flex-none text-muted" />
              <span className="min-w-0 flex-1 truncate">{device?.name ?? "Sensor"} · {connecting ? "Connecting" : sensor?.connected ? "Connected" : "Disconnected"}{sensor?.error ? ` · ${sensor.error.replaceAll("_", " ")}` : ""}</span>
            </span>
            {sensor?.connected && !selected && <button className="ghost min-h-8 shrink-0 px-2 text-xs" disabled={!session.ready || connecting || disconnecting} onClick={() => void session.disconnectSensor(id)}>{disconnecting ? "Disconnecting…" : `Disconnect ${device?.name ?? "sensor"}`}</button>}
          </div>
          {!selected && request?.kind === "error" && <p role="alert" className="error">{request.message}</p>}
          {wheel && <WheelCircumference key={`${wheel.deviceId}:${wheel.circumferenceMm}`} setting={wheel}
            busy={!session.ready || session.busy !== null || snapshot?.recording?.storage === "unavailable"}
            save={millimeters => session.setCircumference(wheel.deviceId, millimeters)} />}
        </li>;
      })}
    </ul>
  </>;
}

export function TrainerDetails({ session }: ConnectionProps) {
  const information = session.snapshot?.deviceInformation;
  if (session.snapshot?.connection !== "connected" || !information) return null;
  return <details className="text-xs text-muted [&_dl]:mt-3 [&_dl]:grid [&_dl]:gap-1.5 [&_dl>div]:grid [&_dl>div]:grid-cols-[7rem_1fr] [&_dl>div]:gap-3 [&_dd]:m-0 [&_dd]:break-all [&_dd]:text-fg">
      <summary>Trainer details · {session.snapshot.device?.name ?? "Trainer"}</summary>
      <dl>{Object.entries({ Manufacturer: information.manufacturer, Model: information.model, Firmware: information.firmware, "Serial number": information.serialNumber })
        .map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value ?? "Unavailable"}</dd></div>)}</dl>
  </details>;
}

function DeviceConnectionControl({ label, name, devices, current, selectedId, onSelect, active, connecting, busy, disconnectReason, request, connect, disconnect }: {
  label: string; name: "trainer" | "sensor"; devices: DeviceSummary[]; current?: DeviceSummary | null;
  selectedId: string; onSelect: (id: string) => void; active: boolean; busy: boolean;
  connecting?: boolean; disconnectReason?: string; request?: EquipmentRequest; connect: () => Promise<void>; disconnect: () => Promise<void>;
}) {
  const hintId = useId();
  const activeDevice = active ? current : null;
  const reason = active ? disconnectReason : undefined;
  const pending = connecting ? "Connecting" : request?.kind === "error" ? undefined : request?.kind;
  return <div className="grid gap-2">
    <div className="device-row flex items-end gap-2">
      <label className="device-select">{label}
        <select value={activeDevice?.id ?? selectedId} onChange={event => onSelect(event.target.value)} disabled={busy || (name === "trainer" && (active || !!pending)) || (active && !devices.some(device => device.id !== selectedId))}>
          <option value="" disabled>Select a {name}</option>
          {activeDevice && !devices.some(device => device.id === activeDevice.id) && <option value={activeDevice.id}>{activeDevice.name}</option>}
          {devices.map(device => <option key={device.id} value={device.id}>{device.name}</option>)}
        </select>
      </label>
      <button className={active && pending !== "Connecting" ? "w-36" : "primary w-36"} disabled={busy || !!pending || !!reason || (!active && !selectedId)}
        aria-describedby={reason ? hintId : undefined} onClick={() => void (active ? disconnect() : connect())}>
        {pending ? `${pending}…` : `${active ? "Disconnect" : "Connect"} ${name}`}
      </button>
    </div>
    {reason && <p id={hintId} className="note text-sm">{reason}</p>}
    {request?.kind === "error" && <p role="alert" className="error">{request.message}</p>}
  </div>;
}
