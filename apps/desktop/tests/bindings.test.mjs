import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, afterEach, test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { formatMetric, formatTime, formatTimestamp, liveTimeWindow } from "../src/lib/presentation.ts";
import { trainingClient } from "../src/bindings.ts";

globalThis.window = { crypto: globalThis.crypto };
afterEach(clearMocks);

const server = await createServer({
  server: { middlewareMode: true, hmr: false, ws: false },
  appType: "custom",
  plugins: [{
    name: "saved-dashboard-test",
    enforce: "pre",
    resolveId(source, importer) {
      if (source === "../hooks/useDashboardSections") {
        if (importer?.endsWith("/TrainingScreen.tsx?equipment-hidden")) return "\0equipment-hidden";
        if (importer?.endsWith("/TrainingScreen.tsx?storage-unavailable")) return "\0storage-unavailable";
      }
    },
    load(id) {
      if (id === "\0equipment-hidden") return `export const useDashboardSections = () =>
        ({ state: { kind: "ready", hidden: ["equipment"], tiles: ["heart_rate", "distance", "cadence"] }, isVisible: section => section !== "equipment" });`;
      if (id === "\0storage-unavailable") return `
        import { useDashboardSections as useDashboard } from "/src/hooks/useDashboardSections.ts";
        export const useDashboardSections = () => useDashboard(false, 0);`;
    },
  }],
});
after(() => server.close());

const renderComponent = (Component, props) => renderToStaticMarkup(createElement(Component, props));
const snapshot = { generation: "1", sequence: "1", connection: "connected", freshness: "fresh", device: null, powerWatts: 183, sampleReceivedAtMs: "100", receivedPackets: "1", diagnosticCount: "0", error: null };

test("remembered equipment drops invalid sensor IDs and tolerates malformed storage", async t => {
  const { readEquipment } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const original = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  t.after(() => {
    if (original) Object.defineProperty(globalThis, "localStorage", original);
    else delete globalThis.localStorage;
  });
  let saved = JSON.stringify({ trainer: "trainer-1", sensors: ["hr-1", null, "", 42, "cadence-1"] });
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true, value: { getItem: key => key === "remembered-equipment" ? saved : null },
  });
  assert.deepEqual(readEquipment(), { trainer: "trainer-1", sensors: ["hr-1", "cadence-1"] });
  saved = JSON.stringify({ trainer: "device-1", sensors: ["device-2", "cadence-1"] });
  assert.deepEqual(readEquipment(), { trainer: "", sensors: ["cadence-1"] });
  saved = "{";
  assert.deepEqual(readEquipment(), { trainer: "", sensors: [] });
});

test("the first ready snapshot reconnects remembered equipment once", async t => {
  const { createStartupReconnect } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const saved = { trainer: "ble-2b3639e6188d1ab8", sensors: ["ble-0123456789abcdef"] };
  const original = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  t.after(() => {
    if (original) Object.defineProperty(globalThis, "localStorage", original);
    else delete globalThis.localStorage;
  });
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true, value: { getItem: key => key === "remembered-equipment" ? JSON.stringify(saved) : null },
  });

  const disconnected = { ...snapshot, connection: "disconnected", sensors: [] };
  const attempts = [];
  const reconnect = async equipment => { attempts.push(equipment); };
  const startup = createStartupReconnect(reconnect);
  await startup(true, null);
  await startup(false, disconnected);
  assert.deepEqual(attempts, []);
  await startup(true, disconnected);
  await startup(true, { ...disconnected, connection: "connected" });
  await startup(true, disconnected);
  assert.deepEqual(attempts, [saved]);

  await createStartupReconnect(reconnect)(true, { ...disconnected, sensors: [{ reconnectNotice: "Reconnecting…" }] });
  assert.deepEqual(attempts, [saved]);

  const alreadyConnected = createStartupReconnect(reconnect);
  await alreadyConnected(true, { ...disconnected, sensors: [{ connected: true }] });
  await alreadyConnected(true, disconnected);
  assert.deepEqual(attempts, [saved]);
});

test("the live power trace scales to a higher target and leaves gaps in missing samples", async () => {
  const { Sparkline } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const buckets = [0, null, 80, 120].map((value, i) => ({ atMs: i * 1000, pausedMs: 0, value }));
  const html = renderComponent(Sparkline, { buckets, window: liveTimeWindow(3000, null), target: 160, color: "blue" });
  assert.match(html, /viewBox="0 0 3000 100"/);
  assert.match(html, /<line x1="0" x2="3000" y1="20" y2="20"/);
  assert.match(html, /<path d="M0,100\.0M2000,60\.0L3000,40\.0" fill="none"/);
});

test("a workout started mid-ride uses that recording's clock and cannot advance a finished ride", async () => {
  const { advanceLivePowerTrace } = await server.ssrLoadModule("/src/lib/livePowerTrace.ts");
  const recording = { activityId: "ride", state: "recording", activeMs: "300000", elapsedMs: "310000",
    metrics: [{ metric: "power", value: 180 }] };
  const workout = { activityId: "ride", recordingStartActiveMs: "300000", plannedDurationMs: "600000",
    activeMs: "0", state: { kind: "running" }, interval: { target: { kind: "power", setpoint_watts: 200 } } };
  const trace = advanceLivePowerTrace(null, { recording, workout });
  assert.deepEqual(trace.buckets, [{ atMs: 300000, pausedMs: 10000, value: 180 }]);
  assert.equal(trace.window.startMs, 300000);
  assert.equal(trace.target, 200);
  const finished = { ...recording, state: "completed", activeMs: "301000" };
  assert.equal(advanceLivePowerTrace(trace, { recording: finished, workout }), trace);
  assert.equal(advanceLivePowerTrace(null, { recording: finished, workout }), null);
});

test("a stopped workout no longer supplies the live target", async () => {
  const { liveTargetWatts } = await server.ssrLoadModule("/src/lib/livePowerTrace.ts");
  const interval = { target: { kind: "power", setpoint_watts: 130 } };
  assert.equal(liveTargetWatts({ workout: { state: { kind: "running" }, interval } }), 130);
  assert.equal(liveTargetWatts({ workout: { state: { kind: "stopped" }, interval } }), null);
});

test("a manual ERG setpoint supplies the live target only while control is owned", async () => {
  const { liveTargetWatts } = await server.ssrLoadModule("/src/lib/livePowerTrace.ts");
  const trainerControl = { ready: true, owned: true, acknowledged: { kind: "power", watts: 90 } };
  assert.equal(liveTargetWatts({ trainerControl }), 90);
  assert.equal(liveTargetWatts({ trainerControl: { ...trainerControl, owned: false } }), null);
});

test("the live time axis keeps the planned workout width or scrolls a fixed 20-minute window", () => {
  const free = { startMs: 0, durationMs: 1_200_000, labelStartMs: 0 };
  assert.deepEqual(liveTimeWindow(0, null), free);
  assert.deepEqual(liveTimeWindow(1_200_000, null), free);
  assert.deepEqual(liveTimeWindow(1_260_000, null), { ...free, startMs: 60_000, labelStartMs: 60_000 });

  const workout = { startMs: 300_000, durationMs: 1_800_000 };
  assert.deepEqual(liveTimeWindow(300_000, workout), { ...workout, labelStartMs: 0 });
  assert.deepEqual(liveTimeWindow(2_100_000, workout), { ...workout, labelStartMs: 0 });
  assert.deepEqual(liveTimeWindow(2_160_000, workout), { ...free, startMs: 960_000, labelStartMs: 960_000 });
});

test("delayed registration, replacement and disposal cannot lose the current subscription", async () => {
  const commands = [];
  let releaseFirst;
  mockIPC((command, args) => {
    commands.push({ command, args });
    if (command === "watch_session" && commands.filter((call) => call.command === command).length === 1) {
      return new Promise((resolve) => { releaseFirst = resolve; });
    }
  });
  const oldValues = [], currentValues = [], errors = [];
  const old = trainingClient.watch((value) => oldValues.push(value), (error) => errors.push(error));
  const current = trainingClient.watch((value) => currentValues.push(value), (error) => errors.push(error));
  await new Promise(setImmediate);
  assert.equal(commands.length, 1); // Second install cannot overtake a delayed first one.
  releaseFirst();
  const disposeOld = await old, disposeCurrent = await current;
  const watches = commands.filter((call) => call.command === "watch_session");
  assert.equal(watches.length, 2);
  await disposeOld();
  window.__TAURI_INTERNALS__.runCallback(watches[0].args.onSnapshot.id, { index: 0, message: snapshot });
  window.__TAURI_INTERNALS__.runCallback(watches[1].args.onSnapshot.id, { index: 0, message: snapshot });
  await new Promise(setImmediate);
  assert.deepEqual(oldValues, []);
  assert.deepEqual(currentValues, [snapshot]);
  const acks = commands.filter((call) => call.command === "acknowledge_snapshot");
  assert.equal(acks.length, 1);
  assert.deepEqual(acks[0].args, { subscriptionId: watches[1].args.subscriptionId, sequence: "1" });
  await disposeCurrent();
  window.__TAURI_INTERNALS__.runCallback(watches[1].args.onSnapshot.id, { index: 1, message: snapshot });
  assert.equal(currentValues.length, 1);
  assert.deepEqual(errors, []);
});

test("a failed install does not prevent a later subscription", async () => {
  let installs = 0;
  mockIPC((command) => { if (command === "watch_session" && ++installs === 1) throw new Error("install failed"); });
  await assert.rejects(trainingClient.watch(() => {}, () => {}), /install failed/);
  const dispose = await trainingClient.watch(() => {}, () => {});
  assert.equal(installs, 2);
  await dispose();
});

test("acknowledgement failure reaches the UI error handler", async () => {
  const errors = [];
  let channel;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "acknowledge_snapshot") throw new Error("ack failed");
  });
  const dispose = await trainingClient.watch(() => {}, (error) => errors.push(error));
  window.__TAURI_INTERNALS__.runCallback(channel.id, { index: 0, message: snapshot });
  await new Promise(setImmediate);
  assert.equal(errors[0].message, "ack failed");
  await dispose();
});

test("opt-in presentation reports preserve delivery acknowledgements and cannot outlive disposal", async () => {
  const calls = [];
  let channel, presented;
  mockIPC((command, args) => { calls.push({ command, args }); if (command === "watch_session") channel = args.onSnapshot; });
  const dispose = await trainingClient.watch((_snapshot, report) => { presented = report; }, () => {});
  window.__TAURI_INTERNALS__.runCallback(channel.id, { index: 0, message: { ...snapshot, latencyProbe: true } });
  await new Promise(setImmediate);
  const delivery = calls.find((call) => call.command === "acknowledge_snapshot");
  assert.equal(delivery.args.presented, undefined);
  presented();
  await new Promise(setImmediate);
  assert.deepEqual(calls.filter((call) => call.command === "acknowledge_snapshot").map((call) => call.args), [
    delivery.args, { ...delivery.args, presented: true },
  ]);
  await dispose();
  presented();
  await new Promise(setImmediate);
  assert.equal(calls.filter((call) => call.command === "acknowledge_snapshot").length, 2);
});

function registeredCommands() {
  const host = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  const handler = host.match(/generate_handler!\[([\s\S]*?)^\s*\]\)/m)[1];
  return [...handler.replace(/#\[[^\]]*\]/g, "").matchAll(/\b(\w+)\s*,/g)].map(match => match[1]).sort();
}

test("desktop bindings match the commands registered in the host", () => {
  const bindings = readFileSync(new URL("../src/bindings.ts", import.meta.url), "utf8");
  const commands = [...bindings.matchAll(/\binvoke(?:<[^\n(]+>)?\(\s*"([a-z_]+)"/g)].map(match => match[1]);
  assert.deepEqual([...new Set(commands)].sort(), registeredCommands().filter(command => command !== "simulate_trainer_loss"));
});

test("simulator loss command is registered only for desktop debug builds", () => {
  const host = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  assert.match(host, /#\[cfg\(all\(debug_assertions, desktop\)\)\]\s*runtime::simulate_trainer_loss,/);
  const runtime = readFileSync(new URL("../src-tauri/src/runtime.rs", import.meta.url), "utf8");
  assert.match(runtime, /#\[cfg\(all\(debug_assertions, desktop\)\)\]\s*#\[tauri::command\]\s*pub async fn simulate_trainer_loss/);
});

test("packaged main-window permissions cover exactly the registered host commands", () => {
  const manifest = readFileSync(new URL("../src-tauri/build.rs", import.meta.url), "utf8");
  const permissions = ["default", "desktop-updater", "phone-remote", "mobile-remote"].flatMap(name => {
    const capability = JSON.parse(readFileSync(new URL(`../src-tauri/capabilities/${name}.json`, import.meta.url), "utf8"));
    assert.deepEqual(capability.windows, ["main"]);
    if (name === "mobile-remote") assert.deepEqual(capability.platforms, ["iOS", "android"]);
    if (name === "desktop-updater") assert.deepEqual(capability.platforms, ["macOS", "windows"]);
    if (name === "phone-remote") assert.deepEqual(capability.platforms, ["macOS", "windows", "linux"]);
    return capability.permissions.filter(permission => !permission.includes(":"));
  });
  const commands = registeredCommands();
  const declared = [...manifest.matchAll(/"([a-z_]+)"/g)].map(match => match[1]).sort();
  assert.deepEqual(declared, commands);
  assert.deepEqual(permissions.sort(), commands.map(command => `allow-${command.replaceAll("_", "-")}`).sort());
});

test("display conversions preserve missing, zero, negative power and long duration", () => {
  assert.equal(formatMetric("power", null), "—");
  assert.equal(formatMetric("power", 0), "0");
  assert.equal(formatMetric("power", -20), "-20");
  assert.equal(formatMetric("speed", 10), "36");
  assert.equal(formatMetric("distance", 1250), "1.25");
  assert.equal(formatTime("90061000"), "25:01:01");
  assert.equal(formatTime("1001", true), "00:00:01.001");
  assert.equal(formatTimestamp("1700000000001", "iso"), "2023-11-14T22:13:20.001Z");
  assert.equal(formatTimestamp("9223372036854775807"), "Timestamp unavailable");
});

test("the header announces the remote connection error and Settings displays it as plain text", async () => {
  const { StatusBar } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const { RemoteSettings } = await server.ssrLoadModule("/src/components/settings/RemoteSettings.tsx");
  const remote = { phone: {}, error: "Remote connection failed", bindings: {}, clicks: { left: null, right: null } };
  const header = renderComponent(StatusBar, { session: { powerDisplay: { watts: null } }, remote });
  const settings = renderComponent(RemoteSettings, { remote });
  assert.match(header, /<p role="alert"[^>]*>Remote connection failed<\/p>/);
  assert.match(settings, /<p class="error">Remote connection failed<\/p>/);
});

test("the header shows device settings buttons with connection status", async () => {
  const { StatusBar } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const render = (left, right = left) => renderComponent(StatusBar, { session: { powerDisplay: { watts: null } }, remote: {
    phone: {}, connected: left && right, clicks: { left: left ? { lastInput: null } : null, right: right ? { lastInput: null } : null },
  } });
  assert.match(render(true, false), /class="truncate">Left Click</);
  assert.match(render(false, true), /class="truncate">Right Click</);
  const disconnected = render(false);
  assert.match(disconnected, /<button[^>]*aria-label="Trainer settings"[^>]*>.*?<span[^>]*class="truncate">No trainer<\/span><\/button>/);
  assert.match(disconnected, /<button[^>]*aria-label="Heart rate settings"[^>]*>.*?<span[^>]*class="truncate">No heart rate<\/span><\/button>/);
  assert.match(disconnected, /<button[^>]*aria-label="Remote settings"[^>]*>.*?<span[^>]*class="truncate">No remote<\/span><\/button>/);
  assert.match(render(true), /<button[^>]*aria-label="Remote settings"[^>]*><span class="dot live".*?<span[^>]*class="truncate">Both Clicks<\/span><\/button>/);
});

test("the heart rate badge names the source of the displayed BPM", async () => {
  const { StatusBar } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const strap = { id: "strap", name: "Chest strap", advertisedProtocols: ["heart_rate"] };
  const watch = { id: "watch", name: "Wrist sensor", advertisedProtocols: ["heart_rate"] };
  const trainer = { id: "trainer", name: "Smart trainer", advertisedProtocols: ["ftms"] };
  const sensors = [strap, watch].map(device => ({ deviceId: device.id, device, connected: true, protocols: device.advertisedProtocols }));
  for (const device of [watch, trainer]) {
    const source = { deviceId: device.id, protocol: device.advertisedProtocols[0], available: true };
    const html = renderComponent(StatusBar, { remote: { phone: {}, clicks: {} }, session: { devices: [], powerDisplay: { watts: null }, snapshot: {
      connection: "connected", device: trainer, sensors, recording: { state: "idle", metrics: [{ metric: "heart_rate", value: 143, source }] },
    } } });
    assert.match(html, />143<\/span><span[^>]*>bpm</);
    assert.equal(html.match(/aria-label="Heart rate settings"[^>]* title="([^"]+)"/)?.[1], device.name);
  }
});

test("Equipment separates sensor options by protocol and shows connected sensors", async () => {
  const { DeviceControls, SensorConnectionControls } = await server.ssrLoadModule("/src/components/training/DeviceControls.tsx");
  const strap = { id: "hr", name: "Chest strap", advertisedProtocols: ["heart_rate"] };
  const wrist = { id: "wrist", name: "Wrist sensor", advertisedProtocols: ["heart_rate"] };
  const cadence = { id: "cadence", name: "Cadence pod", advertisedProtocols: ["csc"] };
  const power = { id: "power", name: "Power pedals", advertisedProtocols: ["cycling_power"] };
  const combined = { id: "combined", name: "Combined sensor", advertisedProtocols: ["csc", "cycling_power"] };
  const session = {
    ready: true, busy: null, equipmentRequests: new Map(), trainers: [], additionalSensors: [strap, cadence, power, combined],
    snapshot: { sensors: [strap, wrist].map(device => ({
      deviceId: device.id, device, connected: true, protocols: device.advertisedProtocols,
    })) },
  };
  const html = renderComponent(DeviceControls, { session });
  const rows = [...html.matchAll(/class="device-select">([^<]+)<select[^>]*>(.*?)<\/select>(.*?)<\/div>/g)];
  assert.deepEqual(rows.slice(1).map(([, label, options]) => [
    label, [...options.matchAll(/<option[^>]*>([^<]+)<\/option>/g)].map(([, option]) => option).slice(1),
  ]), [
    ["Heart rate", ["Chest strap"]],
    ["Cadence / speed", ["Cadence pod", "Combined sensor"]],
    ["Power meter", ["Power pedals", "Combined sensor"]],
  ]);
  assert.match(rows[1][2], /value="hr" selected="">Chest strap/);
  assert.match(rows[1][3], /Disconnect sensor/);
  assert.match(html, /Wrist sensor · Connected.*Disconnect Wrist sensor/);
  const popoverRow = renderComponent(SensorConnectionControls, { session, protocol: "heart_rate" });
  assert.match(popoverRow, /Heart rate<select/);
  assert.match(popoverRow, /Disconnect Wrist sensor/);
  assert.doesNotMatch(popoverRow, /Cadence pod|Power pedals|Combined sensor/);
});

test("the start page edit button shows Done text only on wider layouts", async () => {
  const { StatusBar } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const render = (editing, phoneRide = false) => renderComponent(StatusBar, {
    session: {}, remote: { phone: {}, connected: true, clicks: { left: { lastInput: null }, right: { lastInput: null } } }, phoneRide, startPageEdit: { enabled: true, editing, onToggle() {} },
  });
  assert.match(render(false), /aria-label="Edit start page" title="Edit start page" aria-pressed="false"[^>]*><svg.*<\/svg><\/button>/);
  assert.match(render(true), /aria-label="Done editing start page"[^>]*aria-pressed="true"[^>]*><svg.*<\/svg>Done<\/button>/);
  assert.match(render(true, true), /aria-label="Done editing start page" title="Done editing start page" aria-pressed="true"[^>]*><svg.*<\/svg><\/button>/);
});

test("Settings offers a customization entry point with no inline editing controls", async () => {
  const { DashboardSettings } = await server.ssrLoadModule("/src/components/settings/DashboardSettings.tsx");
  const html = renderComponent(DashboardSettings, { disabled: false, onCustomize() {}, powerDisplay: { mode: "3s" }, speedDisplay: { mode: "virtual" } });
  assert.match(html, /<button type="button" class="justify-self-start">Customize start page<\/button>/);
  assert.doesNotMatch(html, /<input/);
});

test("the Ride screen waits for the saved start page settings", async () => {
  const { TrainingScreen } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx");
  const html = renderComponent(TrainingScreen);
  assert.equal(html.match(/aria-label="(?:Live training metrics|Activity recording)"|<button[^>]+>(?:Trainer|Equipment)<span/g), null);
  assert.match(html, /<button[^>]* aria-label="Edit start page"[^>]* disabled="">/);
  assert.match(html, /<button[^>]* disabled="">Customize start page<\/button>/);
});

test("the Ride panel is skipped in the tab order", async () => {
  const { TrainingScreen } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx");
  const html = renderComponent(TrainingScreen);
  assert.match(html, /<div[^>]* role="tabpanel"[^>]* id="[^"]+-content-ride" tabindex="-1"/);
});

test("unavailable storage shows the default Ride sections and tiles and disables editing", async () => {
  const { TrainingScreen } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx?storage-unavailable");
  const html = renderComponent(TrainingScreen);
  assert.match(html, /<button[^>]* aria-label="Edit start page"[^>]* disabled="">/);
  assert.match(html, /<button[^>]* disabled="">Customize start page<\/button>/);
  assert.match(html, /aria-label="Live training metrics"/);
  assert.match(html, /aria-label="Activity recording"/);
  assert.match(html, />Trainer<span/);
  assert.match(html, />Equipment<span/);
  assert.deepEqual([...html.matchAll(/metric-tile[^>]*>.*?<span class="truncate">([^<]+)/g)].map(([, label]) => label),
    ["Heart rate", "Distance", "Cadence", "Speed"]);
});

test("Trainer opens when Equipment is hidden", async () => {
  const { TrainingScreen } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx?equipment-hidden");
  const html = renderComponent(TrainingScreen);
  const trainer = html.match(/<button[^>]+>Trainer<span/)?.[0] ?? "";
  assert.match(trainer, /aria-expanded="true"/);
  assert.equal(html.match(/<button[^>]+>Equipment<span/), null);
});

test("start page bindings read and replace the set of hidden sections", async () => {
  const calls = [];
  mockIPC((command, args) => {
    calls.push({ command, args });
    if (command === "hidden_dashboard_sections") return ["equipment"];
  });
  assert.deepEqual(await trainingClient.hiddenDashboardSections(), ["equipment"]);
  await trainingClient.saveHiddenDashboardSections(["liveMetrics"]);
  await trainingClient.saveHiddenDashboardSections([]);
  assert.deepEqual(calls, [
    { command: "hidden_dashboard_sections", args: {} },
    { command: "save_hidden_dashboard_sections", args: { sections: ["liveMetrics"] } },
    { command: "save_hidden_dashboard_sections", args: { sections: [] } },
  ]);
});

test("start page bindings preserve the saved tile order", async () => {
  let saved = ["heart_rate", "distance", "cadence"];
  mockIPC((command, args) => {
    if (command === "dashboard_tiles") return saved;
    assert.equal(command, "save_dashboard_tiles");
    saved = args.tiles;
  });
  assert.deepEqual(await trainingClient.dashboardTiles(), ["heart_rate", "distance", "cadence"]);
  await trainingClient.saveDashboardTiles(["cadence", "speed", "heart_rate"]);
  assert.deepEqual(await trainingClient.dashboardTiles(), ["cadence", "speed", "heart_rate"]);
});

const liveMetricsProps = { metrics: [], displayWatts: null, activeMs: null, ftpWatts: null, rideTotals: null,
  busy: false, sourceName: () => "", prefer() {} };

test("live tiles render the saved order, use display units and wrap after four columns", async () => {
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const render = props => renderComponent(LiveMetrics, {
    ...liveMetricsProps,
    selectedTiles: ["speed", "cadence", "percent_ftp", "ride_time", "heart_rate"],
    metrics: [{ metric: "power", value: 180 }, { metric: "speed", value: 10 }], activeMs: "3723000", ftpWatts: 240,
    displayWatts: 180,
    ...props,
  });
  for (const [target, sample, band, expected] of [
    [100, 95, null, "muted"], [100, 94.9, null, "warn"], [250, 257.5, null, "muted"], [250, 242.4, null, "warn"],
    [250, 260, [240, 260], "muted"], [250, 252, [249, 251], "warn"], [250, 257, [250, 250], "muted"],
  ]) {
    const markup = render({ targetWatts: target, metrics: [{ metric: "power", value: sample }],
      targetBand: band && { kind: "power", lower_watts: band[0], upper_watts: band[1], setpoint_watts: target } });
    assert.match(markup, new RegExp("rounded-lg px-2 py-0.5 text-2xl font-bold text-" + expected));
  }
  const html = render({ targetWatts: 127.583 });
  assert.match(html, />128 W</);
  const tileMarkup = value => [...value.matchAll(/<article class="card metric-tile[^>]*>.*?<\/article>/g)].map(([tile]) => tile);
  const tiles = tileMarkup(html);
  assert.match(html, /metric-hero.*?>Power<\/h2>/);
  assert.match(html, /grid-template-columns:repeat\(4, minmax\(0, 1fr\)\)/);
  assert.deepEqual(tiles.map(tile => tile.match(/<span class="truncate">([^<]+)/)?.[1]),
    ["Speed", "Cadence", "% FTP", "Ride time", "Heart rate"]);
  assert.deepEqual(tiles.map(tile => tile.match(/class="text-3xl[^"]*">([^<]+)/)?.[1]), ["36", "—", "75", "1:02:03", "—"]);
  assert.deepEqual(tileMarkup(render({ activeMs: null, ftpWatts: null })).slice(2, 4)
    .map(tile => tile.match(/class="text-3xl[^"]*">([^<]+)/)?.[1]), ["—", "—"]);
});

test("ride total tiles show formatted values, units and missing readings", async () => {
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const render = rideTotals => renderComponent(LiveMetrics, {
    ...liveMetricsProps, selectedTiles: ["avg_power", "avg_heart_rate", "avg_cadence", "work_kj"], rideTotals,
  });
  const readTiles = html => [...html.matchAll(/<span class="truncate">([^<]+)<\/span>.*?<span class="text-3xl[^"]*">([^<]+)<\/span><span class="text-lg[^"]*">([^<]+)<\/span>/g)]
    .map(([, label, value, unit]) => [label, value, unit]);
  assert.deepEqual(readTiles(render({ avgPower: 183.7, avgHeartRate: 146.4, avgCadence: 89.8, workKj: 0 })), [
    ["Avg power", "184", "W"], ["Avg heart rate", "146", "bpm"], ["Avg cadence", "90", "rpm"], ["Work", "0", "kJ"],
  ]);
  assert.deepEqual(readTiles(render({ avgPower: null, avgHeartRate: null, avgCadence: null, workKj: null })), [
    ["Avg power", "—", "W"], ["Avg heart rate", "—", "bpm"], ["Avg cadence", "—", "rpm"], ["Work", "—", "kJ"],
  ]);
});

test("adding, moving and removing live tiles produces the order to save", async () => {
  const { LiveMetrics, editDashboardTiles } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  let tiles = ["heart_rate", "distance", "cadence"];
  const apply = edit => { tiles = editDashboardTiles(tiles, edit); };
  apply({ kind: "add", metric: "speed" });
  assert.deepEqual(tiles, ["heart_rate", "distance", "cadence", "speed"]);
  apply({ kind: "move", metric: "speed", direction: -1 });
  apply({ kind: "move", metric: "heart_rate", direction: 1 });
  assert.deepEqual(tiles, ["distance", "heart_rate", "speed", "cadence"]);
  apply({ kind: "remove", metric: "heart_rate" });
  assert.deepEqual(tiles, ["distance", "speed", "cadence"]);

  const props = { ...liveMetricsProps, selectedTiles: tiles };
  const html = renderComponent(LiveMetrics, { ...props, saveTiles: async () => {} });
  assert.match(html, /<button[^>]* aria-label="Move Cadence left"><svg/);
  assert.match(html, /<button[^>]* aria-label="Move Cadence right" disabled=""><svg/);
  assert.match(html, /<button[^>]* aria-label="Remove Cadence"><svg/);
  assert.match(html, /Add metric<\/button>/);
  assert.doesNotMatch(renderComponent(LiveMetrics, props), /Move Cadence|Add metric|Remove Cadence/);
  assert.deepEqual(editDashboardTiles(["cadence"], { kind: "remove", metric: "cadence" }), ["cadence"]);
  const oneTile = renderComponent(LiveMetrics, { ...props, selectedTiles: ["cadence"], saveTiles: async () => {} });
  assert.match(oneTile, /aria-label="Remove Cadence" disabled="" title="Keep at least one tile"/);
  for (const metric of ["avg_power", "avg_heart_rate", "avg_cadence", "work_kj"]) {
    apply({ kind: "add", metric });
  }
  assert.deepEqual(tiles, ["distance", "speed", "cadence", "avg_power", "avg_heart_rate", "avg_cadence", "work_kj"]);
});

test("appearance restores valid preferences and falls back for obsolete or blocked storage", async () => {
  const { readAppearance } = await import("../src/hooks/useAppearance.ts");
  try {
    for (const theme of ["performance", "race", "studio", "sunny"]) {
      globalThis.localStorage = { getItem: key => { assert.equal(key, "appearance-theme"); return theme; } };
      assert.deepEqual(readAppearance(), { theme, persistenceError: false });
    }
    for (const stored of [null, "obsolete", "", "STUDIO", "bloom"]) {
      globalThis.localStorage = { getItem: () => stored };
      assert.deepEqual(readAppearance(), { theme: "performance", persistenceError: false });
    }
    Object.defineProperty(globalThis, "localStorage", { configurable: true, get() { throw new Error("storage blocked"); } });
    assert.deepEqual(readAppearance(), { theme: "performance", persistenceError: true });
  } finally { delete globalThis.localStorage; }
});

test("every theme keeps readable text, accent labels and identifiable control boundaries", () => {
  const css = readFileSync(new URL("../src/styles.css", import.meta.url), "utf8");
  const tokens = block => Object.fromEntries([...block.matchAll(/(--[\w-]+):\s*(#[\da-f]{6});/gi)].map(match => [match[1], match[2]]));
  const themeRules = [...css.matchAll(/^((?:\[data-theme="[\w-]+"\]|:root)(?:,\s*(?:\[data-theme="[\w-]+"\]|:root))*)\s*\{([^}]+)}/gm)];
  const defaults = Object.assign({}, ...themeRules.filter(([, selector]) => selector.includes(":root")).map(([, , block]) => tokens(block)));
  const luminance = color => {
    const channels = color.slice(1).match(/../g).map(hex => parseInt(hex, 16) / 255).map(value => value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4);
    return channels[0] * .2126 + channels[1] * .7152 + channels[2] * .0722;
  };
  const contrast = (a, b) => { const x = luminance(a), y = luminance(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };
  for (const name of ["performance", "race", "studio", "sunny", "sunrise", "ember", "gumwall", "coral"]) {
    const overrides = themeRules.filter(([, selector]) => selector.includes(`[data-theme="${name}"]`));
    assert.ok(overrides.length > 0, `Missing theme rules for ${name}`);
    const palette = Object.assign({}, defaults, ...overrides.map(([, , block]) => tokens(block)));
    for (let zone = 1; zone <= 7; zone++) {
      for (const background of ["--background", "--raised", "--control"]) {
        assert.ok(contrast(palette[`--power-zone-${zone}`], palette[background]) >= 3, `${name}: Z${zone} on ${background}`);
      }
    }
    for (const [foreground, background, minimum] of [
      ["--text", "--surface", 4.5], ["--muted", "--surface", 4.5], ["--muted", "--background", 4.5],
      ["--text", "--control", 4.5], ["--on-accent", "--accent", 4.5],
      ["--accent-text", "--gradient", 4.5], ["--accent-text", "--background", 4.5],
      ["--warning-text", "--background", 4.5], ["--error-text", "--error-surface", 4.5],
      ["--border", "--control", 3], ["--accent", "--surface", 3],
      ["--disabled-text", "--background", 3], ["--disabled-text", "--surface", 3], ["--disabled-text", "--control", 3],
    ]) assert.ok(contrast(palette[foreground], palette[background]) >= minimum, `${name}: ${foreground}/${background} must reach ${minimum}:1`);
  }
});

test("trainer and selected sensor share connection controls while other sensors remain reachable", async () => {
  const { DeviceControls } = await server.ssrLoadModule("/src/components/training/DeviceControls.tsx");
  const trainer = { id: "trainer", name: "Trainer", advertisedProtocols: ["ftms"] };
  const strap = { id: "strap", name: "Heart strap", advertisedProtocols: ["heart_rate"] };
  const spare = { id: "spare", name: "Spare heart strap", advertisedProtocols: ["heart_rate"] };
  const session = {
    ready: true, busy: null, equipmentRequests: new Map(), selectedId: "trainer", error: null,
    trainers: [trainer], additionalSensors: [strap, spare],
    snapshot: { connection: "connected", device: trainer, recording: null, sensors: [
      { deviceId: "trainer", device: trainer, connected: true, connecting: false, protocols: ["ftms"] },
      { deviceId: "strap", device: strap, connected: true, connecting: false, protocols: ["heart_rate"] },
    ] },
  };
  const render = value => renderComponent(DeviceControls, { session: value });
  const controls = html => [...html.matchAll(/<label class="device-select">[\s\S]*?<select([^>]*)>[\s\S]*?<\/label><button([^>]*)>([^<]+)<\/button>/g)]
    .map(([, select, button, text]) => ({ selectDisabled: /\bdisabled\b/.test(select), buttonDisabled: /\bdisabled\b/.test(button), text: text.trim() }));
  const connected = render(session);
  const noDevice = { selectDisabled: false, buttonDisabled: true, text: "Connect sensor" };
  assert.deepEqual(controls(connected), [
    { selectDisabled: true, buttonDisabled: false, text: "Disconnect trainer" },
    { selectDisabled: false, buttonDisabled: false, text: "Disconnect sensor" },
    noDevice, noDevice,
  ]);
  assert.doesNotMatch(connected, />Add another sensor<\/button>/);
  assert.doesNotMatch(connected, />Disconnect Heart strap<\/button>/);
  for (const state of ["recording", "paused", "finishing"]) {
    const snapshot = { ...session.snapshot, recording: { state, wheelSettings: [] } };
    const riding = render({ ...session, snapshot });
    assert.deepEqual(controls(riding).slice(0, 2), [
      { selectDisabled: true, buttonDisabled: state === "recording", text: "Disconnect trainer" },
      { selectDisabled: false, buttonDisabled: false, text: "Disconnect sensor" },
    ]);
    if (state === "recording") {
      assert.match(riding, /aria-describedby="([^"]+)"[^>]*>Disconnect trainer<\/button><\/div><p id="\1"[^>]*>Pause the ride to disconnect the trainer\.<\/p>/);
    } else {
      assert.doesNotMatch(riding, /Pause the ride to disconnect the trainer\./);
    }
    const linkLost = render({ ...session, snapshot: { ...snapshot, connection: "disconnected", sensors: [] } });
    assert.deepEqual(controls(linkLost)[0], { selectDisabled: false, buttonDisabled: false, text: "Connect trainer" });
    assert.doesNotMatch(linkLost, /Pause the ride to disconnect the trainer\./);
  }
  assert.deepEqual(controls(render({ ...session, snapshot: { ...session.snapshot, connection: "disconnected", sensors: [] } })), [
    { selectDisabled: false, buttonDisabled: false, text: "Connect trainer" },
    { selectDisabled: false, buttonDisabled: false, text: "Connect sensor" },
    noDevice, noDevice,
  ]);
  assert.deepEqual(controls(render({ ...session, ready: false })), [
    { selectDisabled: true, buttonDisabled: true, text: "Disconnect trainer" },
    { selectDisabled: true, buttonDisabled: true, text: "Disconnect sensor" },
    { ...noDevice, selectDisabled: true }, { ...noDevice, selectDisabled: true },
  ]);
  const deviceInformation = { manufacturer: "Synthetic maker", model: "Synthetic model", firmware: "test-1", serialNumber: "synthetic-serial" };
  const detailed = { ...session, snapshot: { ...session.snapshot, deviceInformation } };
  const details = render(detailed);
  assert.match(details, /<summary>Trainer details · Trainer<\/summary>/);
  assert.match(details, /<dt>Firmware<\/dt><dd>test-1<\/dd>/);
  assert.match(details, /<dt>Serial number<\/dt><dd>synthetic-serial<\/dd>/);
  const missing = render({ ...session, snapshot: { ...session.snapshot, deviceInformation: { manufacturer: null, model: null, firmware: null, serialNumber: null } } });
  assert.equal((missing.match(/<dd>Unavailable<\/dd>/g) ?? []).length, 4);
  assert.doesNotMatch(render({ ...detailed, snapshot: { ...detailed.snapshot, connection: "disconnected" } }), /Trainer details|synthetic-serial/);
});

test("a fast recording action keeps controls busy until a scan finishes", async () => {
  const { createSessionRunner } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const busy = [];
  const run = createSessionRunner(value => busy.push(value), () => {});
  const scan = Promise.withResolvers();
  const scanning = run("Scanning", () => scan.promise);
  await run("Pausing", async () => {});
  assert.deepEqual(busy, ["Scanning"]);
  scan.resolve();
  await scanning;
  assert.deepEqual(busy, ["Scanning", null]);
});

test("Start ride stays available to retry unavailable storage", async () => {
  const { RecordingControls } = await server.ssrLoadModule("/src/components/training/RecordingControls.tsx");
  const html = renderComponent(RecordingControls, {
    recording: { state: "idle", storage: "unavailable", activeMs: "0", elapsedMs: "0", persistedThroughMs: "0", pendingFragments: 0, pendingEvents: 0 },
    busy: false, ready: true,
  });
  const start = [...html.matchAll(/<button([^>]*)>([\s\S]*?)<\/button>/g)].find(button => button[2].endsWith("Start ride"));
  assert.ok(start);
  assert.doesNotMatch(start[1], /disabled/);
});

test("recording pause and finish remain reachable during sensor operations", async () => {
  const { RecordingControls } = await server.ssrLoadModule("/src/components/training/RecordingControls.tsx");
  const html = renderComponent(RecordingControls, {
    recording: { state: "recording", storage: "healthy", activeMs: "1000", elapsedMs: "1000", persistedThroughMs: "1000", pendingFragments: 0, pendingEvents: 0 },
    busy: true, ready: true, start() {}, pause() {}, resume() {}, finish() {},
  });
  const buttons = [...html.matchAll(/<button([^>]*)>([\s\S]*?)<\/button>/g)];
  const pause = buttons.find(button => button[1].includes('aria-label="Pause ride"'));
  const finish = buttons.find(button => button[1].includes('aria-label="Finish &amp; save"'));
  assert.ok(pause);
  assert.ok(finish);
  assert.doesNotMatch(pause[1], /disabled/);
  assert.doesNotMatch(finish[1], /disabled/);
});

test("trainer controls show confirmed power and unconfirmed control loss", async () => {
  const { TrainerSettings } = await server.ssrLoadModule("/src/components/settings/TrainerSettings.tsx");
  const control = { generation: "1", editRevision: "3", ready: true, owned: true, canAcquire: false, pending: null, queued: null, requestedSetting: "ERG 200 W", acknowledgedSetting: "ERG 183 W", acknowledged: { kind: "power", watts: 183 }, slopeControl: { kind: "unavailable", reason: "No verified slope profile." }, stopRequired: true, powerRange: { minimumWatts: 50, maximumWatts: 600, incrementWatts: 1 }, message: "Waiting for trainer confirmation." };
  const render = (value, busy = true) => renderComponent(TrainerSettings, { connected: true, control: value, busy, send: async () => {} });
  const html = render(control);
  assert.doesNotMatch(html, />(?:Start|Stop) trainer<\/button>/);
  assert.match(html, /Requested: ERG 200 W/);
  assert.match(html, /Confirmed: ERG 183 W/);
  assert.doesNotMatch(html, /Apply target/);
  assert.match(html, /value="183"/);
  assert.doesNotMatch(html, /disabled="" placeholder="50–600"/);
  assert.match(html, /aria-label="Raise target by 5 W" disabled=""/);
  const unowned = render({ ...control, owned: false, canAcquire: true }, false);
  assert.match(unowned, /<button class="primary">Start trainer<\/button>/);
  assert.match(unowned, /aria-label="Raise target by 5 W" disabled=""/);
  const lost = render({ ...control, ready: false, owned: false, stopNotice: "Stop unconfirmed. Stop pedalling and check the trainer.", message: "Trainer control was interrupted. Reconnect in Trainer settings." });
  assert.match(lost, /Stop unconfirmed. Stop pedalling and check the trainer. Trainer control was interrupted/);
  assert.doesNotMatch(html, /Stop unconfirmed/);
  assert.doesNotMatch(lost, />(?:Start|Stop) trainer<\/button>/);
});

test("slope settings show the declared mode and expose only grade", async () => {
  const { SlopeSettings } = await server.ssrLoadModule("/src/components/settings/SlopeSettings.tsx");
  const render = control => renderComponent(SlopeSettings, { control, disabled: false, send: async () => {} });
  const range = { minimumPercent: -5, maximumPercent: 15, incrementPercent: 0.1 };
  const direct = render({ kind: "inclination", range });
  assert.match(direct, /Incline/);
  assert.match(direct, /min="-5" max="15" step="0.1"/);
  assert.equal((direct.match(/required=""/g) ?? []).length, 1);
  const simulation = render({ kind: "simulation", range: { ...range, incrementPercent: 0.01 } });
  assert.match(simulation, /Simulated grade/);
  assert.equal((simulation.match(/required=""/g) ?? []).length, 1);
  assert.doesNotMatch(simulation, /Wind coefficient|Rolling coefficient|Apply slope/);
  const unavailable = render({ kind: "unavailable", reason: "Operating profile not verified." });
  assert.match(unavailable, /Operating profile not verified/);
  assert.doesNotMatch(unavailable, /<form/);
  const { TrainerSettings } = await server.ssrLoadModule("/src/components/settings/TrainerSettings.tsx");
  const slopeOnly = renderComponent(TrainerSettings, { connected: true, control: { ready: true, owned: false, canAcquire: true, powerRange: null, slopeControl: { kind: "inclination", range } }, busy: false, send: async () => {} });
  const acquire = slopeOnly.match(/<button([^>]*)>Start trainer<\/button>/);
  assert.ok(acquire);
  assert.doesNotMatch(acquire[1], /disabled/);
});

test("resistance uses the advertised level grid and explains unavailable controls", async () => {
  const { TrainerSettings } = await server.ssrLoadModule("/src/components/settings/TrainerSettings.tsx");
  const base = { ready: true, editRevision: "3", owned: false, canAcquire: true, powerRange: null,
    slopeControl: { kind: "unavailable", reason: "No verified slope profile." },
    resistanceControl: { kind: "available", minimum_level: 1, maximum_level: 20, increment_level: 0.5 } };
  const render = (control, busy = false) => renderComponent(TrainerSettings, { connected: true, control, busy, send: async () => {} });
  const unowned = render(base);
  assert.doesNotMatch(unowned.match(/<button([^>]*)>Start trainer<\/button>/)[1], /disabled/);
  assert.doesNotMatch(unowned, /Apply resistance/);
  assert.match(unowned, /step="0.5" disabled=""/);
  const owned = render({ ...base, owned: true, canAcquire: false });
  assert.doesNotMatch(owned, />Start trainer<\/button>/);
  assert.match(owned, /min="1" max="20" step="0.5"/);
  assert.match(owned, /Resistance · level/);
  assert.doesNotMatch(owned, /Apply resistance/);
  assert.doesNotMatch(render({ ...base, owned: true, canAcquire: false }, true), /step="0.5" disabled=""/);
  const unavailable = render({ ...base, resistanceControl: { kind: "unavailable", reason: "Units not verified." } });
  assert.match(unavailable, /Resistance unavailable: Units not verified/);
  assert.doesNotMatch(unavailable, /Apply resistance/);
});

test("athlete settings use the bounded document command and preserve timestamp strings", async () => {
  const document = { version: 1, revision: "r1", effectiveUtcMs: "9223372036854775807", ftpWatts: 241, maximumHeartRateBpm: 191, powerZones: [], heartRateZones: [] };
  const calls = [];
  mockIPC((command, args) => { calls.push([command, args]); return document; });
  assert.deepEqual(await trainingClient.athleteSettings(), document);
  assert.deepEqual(await trainingClient.saveAthleteSettings(document), document);
  assert.deepEqual(calls, [["athlete_settings", {}], ["save_athlete_settings", { document: JSON.stringify(document) }]]);
});

test("athlete forms preserve missing values and convert display units without resolving targets", async () => {
  const { formFromSettings, settingsDocument } = await import("../src/lib/athleteSettingsForm.ts");
  const identity = { revision: "r1", effectiveUtcMs: "100" };
  const empty = formFromSettings(null);
  assert.equal(empty.ftp, "");
  assert.equal(empty.maximumHeartRate, "");
  assert.equal(empty.bodyWeight, "");
  assert.deepEqual(settingsDocument(empty, identity), { version: 1, ...identity, ftpWatts: null, bodyWeightKg: null, maximumHeartRateBpm: null, powerZones: [], heartRateZones: [] });
  const form = { ftp: "241", bodyWeight: "75", maximumHeartRate: "191", power: { basis: "relative_basis_points", rows: [{ id: "power-z2", lower: "60.25", upper: "75" }] },
    heartRate: { basis: "absolute", rows: [{ id: "hr-z2", lower: "130", upper: "145" }] } };
  const document = settingsDocument(form, identity);
  assert.deepEqual(document, { version: 1, ...identity, ftpWatts: 241, bodyWeightKg: 75, maximumHeartRateBpm: 191,
    powerZones: [{ id: "power-z2", band: { kind: "relative_basis_points", lower: 6025, upper: 7500 } }],
    heartRateZones: [{ id: "hr-z2", band: { kind: "absolute", lower: 130, upper: 145 } }] });
  assert.deepEqual(formFromSettings(document), form);
  form.power.rows[0].lower = "";
  assert.equal(JSON.parse(JSON.stringify(settingsDocument(form, identity))).powerZones[0].band.lower, null);
});

test("workout library preserves document identity, pagination and native preview boundaries", async () => {
  const calls = [];
  const document = { header: { version: 1, id: "immutable-version", name: "Intervals", sport: "cycling" }, nodes: [] };
  const preview = { occurrences: "3", timedMs: "150000", distanceMm: "0", manualSteps: "0", intervals: [{ id: "work", label: "", name: "Interval 1", ending: "50 seconds", target: "Open / recovery", prescription: { constant: { end: { time_ms: 50000 }, target: "open" } } }], sequence: [0, 0, 0] };
  mockIPC((command,args) => { calls.push({ command,args }); return command === "preview_workout" ? preview : command === "saved_workout" ? document : null; });
  await trainingClient.savedWorkouts(20);
  assert.deepEqual(await trainingClient.savedWorkout("immutable-version"), document);
  assert.deepEqual(await trainingClient.previewWorkout(document), preview);
  await trainingClient.saveWorkout(document);
  await trainingClient.saveWorkout(document, "original-version");
  assert.deepEqual(calls,[
    { command:"saved_workouts",args:{ offset:20 } },
    { command:"saved_workout",args:{ id:"immutable-version" } },
    { command:"preview_workout",args:{ document:JSON.stringify(document) } },
    { command:"save_workout",args:{ document:JSON.stringify(document), replaces:null } },
    { command:"save_workout",args:{ document:JSON.stringify(document), replaces:"original-version" } },
  ]);
});

test("workout execution preserves native preparation identity, rounding consent and cursor tokens", async () => {
  const calls = [];
  mockIPC((command, args) => { calls.push({ command, args }); return null; });
  const request = { workoutId: "recipe", executionId: "execution", activityId: "ride", erg: true, selections: [{ stepId: "work", choice: { manual_milliwatts: 183500 } }] };
  await trainingClient.prepareWorkout(request);
  await trainingClient.startWorkout("execution", false);
  await trainingClient.startWorkout("execution", true);
  const next = { kind: "next", execution_id: "execution", revision: "18446744073709551615" };
  await trainingClient.workoutAction(next);
  await trainingClient.workoutAction({ kind: "pause" });
  await trainingClient.workoutAction({ kind: "stop" });
  assert.deepEqual(calls, [
    { command: "prepare_workout", args: { document: JSON.stringify(request) } },
    { command: "start_workout", args: { executionId: "execution", acceptApproximation: false } },
    { command: "start_workout", args: { executionId: "execution", acceptApproximation: true } },
    { command: "workout_action", args: { command: next } },
    { command: "workout_action", args: { command: { kind: "pause" } } },
    { command: "workout_action", args: { command: { kind: "stop" } } },
  ]);
});

test("workout controls retain urgent actions and require reviewed consent plus confirmed ownership", async () => {
  const { WorkoutProgress } = await server.ssrLoadModule("/src/components/training/WorkoutProgress.tsx");
  const { WorkoutPreparationActions } = await server.ssrLoadModule("/src/components/workouts/WorkoutPreparation.tsx");
  const interval = { stepId: "power", name: "Work", notes: "Relax shoulders", ending: { kind: "distance", millimetres: "1000000" }, target: { kind: "power", lower_watts: 150, upper_watts: 160, setpoint_watts: 155 }, cadence: { lower: 80, upper: 90 }, cues: ["Steady"] };
  const workout = { executionId: "run", revision: "18446744073709551615", name: "Intervals", canFinishRamp: false, state: { kind: "running" }, mode: "erg", ordinal: 0, totalIntervals: 3, activeMs: "15000", stepElapsedMs: "15000", distanceMm: "250000", calculatedDistance: true, overrideWatts: 158, interval };
  const live = renderComponent(WorkoutProgress, { workout, ready: true, busy: true, recordingState: "recording" });
  assert.match(live, /Intervals · 1\/3/);
  assert.match(live, /Work · 155 W/);
  assert.match(live, /0.75<\/b> km left/);
  assert.doesNotMatch(live, /Interval time ·/);
  const timed = renderComponent(WorkoutProgress, { workout: { ...workout, interval: { ...interval,
    ending: { kind: "time", milliseconds: "120000" } } }, ready: true, busy: false });
  assert.match(timed, /1:45<\/b> left/);
  const testBlock = renderComponent(WorkoutProgress, { workout: { ...workout, mode: "guidance",
    overrideWatts: null, testBlockAverageWatts: 247, interval: { ...interval, name: "Hold your highest even power",
      target: { kind: "open" }, ending: { kind: "time", milliseconds: "1200000" } } }, ready: true });
  assert.match(testBlock, /Block average · 247 W/);
  assert.match(testBlock, /19:45<\/b> left/);
  assert.doesNotMatch(testBlock, /selected target|Power band|Manual power override/);
  assert.match(live, /Workout time 00:00:15/);
  assert.match(live, /calculated from speed and active time/);
  assert.match(live, /158 W until the next interval\. Workout time continues\./);
  assert.doesNotMatch(live, /<details|data-remote-play|>Pause workout<|>Resume workout</);
  assert.match(live, /<button[^>]*aria-label="Stop workout" title="Stop workout"[^>]*><svg.*<\/svg><\/button>/);
  assert.match(live, /<button[^>]*\bdisabled=""[^>]*>Next interval<\/button>/);
  assert.match(live, /aria-label="Workout details"/);
  assert.match(live, /Power band · 150–160 W/);
  assert.match(live, /Relax shoulders/);
  assert.match(timed, /Duration · 00:02:00/);
  const paused = renderComponent(WorkoutProgress, {
    workout: { ...workout, state: { kind: "paused", reason: "Distance unavailable. Resume explicitly.", requiresResume: true } },
    ready: true, busy: false,
  });
  assert.match(paused, /Distance unavailable. Resume explicitly./);
  assert.match(paused, /158 W until the next interval/);
  assert.doesNotMatch(paused, /Workout time continues|>Pause workout<|>Resume workout</);
  assert.match(paused, /<button[^>]*\bdisabled=""[^>]*>Next interval<\/button>/);
  const renderRamp = (ordinal, state = { kind: "running" }, busy = false) => renderComponent(WorkoutProgress, {
    workout: { ...workout, rampTest: true, canFinishRamp: ordinal === 1, ordinal, state }, ready: true, busy,
  });
  assert.match(renderRamp(0), /<button(?![^>]*\bdisabled\b)[^>]*>Next interval<\/button>/);
  assert.doesNotMatch(renderRamp(2), /Finish ramp and cool down/);
  for (const state of [{ kind: "running" }, { kind: "paused", reason: "Paused by you." }]) {
    assert.match(renderRamp(1, state, true), /<button(?![^>]*\bdisabled\b)[^>]*>Finish ramp and cool down<\/button>/);
  }
  const draft = { workoutId: "recipe", name: "Intervals", erg: true, heartRate: false, requiresFtp: false, heartRateZoneCount: null, selections: [] };
  const preparation = { executionId: "run", activityId: "ride", preparedAtUtcMs: "1", settings: { ftpWatts: 241, maximumHeartRateBpm: 190 }, name: "Intervals", mode: "erg", totalIntervals: 3, intervals: [interval], erg: { range: { minimumWatts: 50, maximumWatts: 600, incrementWatts: 1 }, steps: [], maximumErrorMilliwatts: 500 }, approximationRequired: true };
  const render = (kind, accepted, canStartErg) => renderComponent(WorkoutPreparationActions, {
    model: { state: kind === "reviewed" ? { kind, draft, preparation, accepted } : { kind, draft, reference: preparation, message: null }, draft, reference: preparation },
    canStartErg, blocked: false,
  });
  assert.match(render("reviewed", false, true), /<button class="primary" disabled="" aria-describedby="[^"]+"><svg.*<\/svg>Start workout<\/button>/);
  assert.match(render("reviewed", true, false), /<button class="primary" disabled="" aria-describedby="[^"]+"><svg.*<\/svg>Start workout<\/button>/);
  assert.match(render("reviewed", true, true), /<button class="primary"><svg.*<\/svg>Start workout<\/button>/);
  assert.doesNotMatch(render("editing", true, true), />Start workout<\/button>/);
});

test("file preview shows sequence, losses and numeric bounds before enabling an explicit commit", async () => {
  const { WorkoutFilePanel } = await server.ssrLoadModule("/src/components/workouts/WorkoutFilePanel.tsx");
  const preview = { id: "preview", direction: "export", format: "zwo", name: "Intervals", filename: "workout.zwo", ftpWatts: 241, sequence: "Interval 1 → Repeat 2 times (Interval 2 → Interval 3)", workout: { occurrences: "5", timedMs: "210000", distanceMm: "0", manualSteps: "0", intervals: [{ name: "Interval 1", ending: "60 seconds", target: "Power 74.69 % FTP" }] }, notices: [{ field: "power", message: "Receiving FTP changes watts.", occurrence: 0, stepId: "work", maximumErrorMilliwatts: 3 }] };
  const render = (kind, accepted, value = preview, feedback = null) => renderComponent(WorkoutFilePanel, { ready: true, model: { state: { kind, preview: value, accepted, feedback } } });
  const html = render("preview", false);
  assert.match(html, /Repeat 2 times/);
  assert.match(html, /Power 74.69 % FTP/);
  assert.match(html, /Receiving FTP changes watts/);
  assert.match(html, /Numeric error bound · 3 mW/);
  assert.match(html, /<button(?: class="[^"]*")? disabled="">Export ZWO file<\/button>/);
  assert.match(render("preview", true), /<button(?: class="[^"]*")?>Export ZWO file<\/button>/);
  const fit = render("preview", false, { ...preview, format: "fit", filename: "workout.fit", ftpWatts: null, workout: { ...preview.workout, distanceMm: "1000050", manualSteps: "1" } });
  assert.match(fit, /Export FIT/);
  assert.match(fit, /<button(?: class="[^"]*")? disabled="">Export FIT file<\/button>/);
  assert.match(fit, /Distance portion · 1.00005 km/);
  assert.match(fit, /1 interval advances manually/);
  assert.doesNotMatch(fit, /at the displayed FTP/);

  assert.match(render("preview", true, preview, { kind: "status", message: "Export cancelled." }), /role="status">Export cancelled.<\/p>/);
  assert.match(render("applying", true), /<button(?: class="[^"]*")? disabled="">Discard file preview<\/button>/);
  assert.match(render("preview", false, { ...preview, direction: "import", notices: [] }), /<button(?: class="[^"]*")?>Import workout<\/button>/);
});

test("history presentation keeps missing conclusions, late evidence, baseline and legacy receipt limits explicit", async () => {
  const { ControlHistoryPanel } = await server.ssrLoadModule("/src/components/activities/ActivityControlHistory.tsx");
  const generation = "18446744073709551615";
  const value = {
    baseline: null, workouts: [],
    events: [{ sequence: "1", elapsedMs: "1000", detail: { kind: "request", command: "ERG 185 W", deviceId: "trainer", generation } }],
    procedures: [{
      deviceId: "trainer", generation, operation: generation, command: "ERG 185 W", origin: { kind: "manual" },
      issuedUtcMs: "1700000000000", beforeRecording: true, activityElapsedMs: "0", nativeWrite: "Bluetooth write completed",
      transportObservedUtcMs: "1700000000001", conclusion: "No recorded conclusion", concludedUtcMs: null,
      receiptTracking: false, receipts: [], omittedReceiptsAtLeast: null,
    }],
  };
  const render = state => renderComponent(ControlHistoryPanel, {
    model: { state, plan: { kind: "closed" }, offsets: { events: 0, procedures: 0, workouts: 0 } },
  });
  const html = render({ kind: "ready", value });
  for (const expected of [/No trainer start observation was recorded/, /Accepted request · ERG 185 W/, /before recording started/,
    /No recorded conclusion/, /legacy record has no receipt tracking/, /18446744073709551615/]) assert.match(html, expected);
  assert.doesNotMatch(html, />Start workout<|>Acquire trainer|>Resume/);

  const baseline = { deviceId: "trainer", generation: "1", state: "Owned", ready: false, requested: "ERG 200 W",
    acknowledged: "ERG 180 W", pending: "ERG 200 W · operation 2", queued: null, stopRequired: true };
  const changed = render({ kind: "ready", value: { ...value, baseline } });
  assert.match(changed, /Requested · ERG 200 W · last acknowledged · ERG 180 W/);
  assert.match(changed, /Stop was not confirmed/);
  const error = render({ kind: "failed", message: "Read failed" });
  assert.match(error, /role="alert" class="error">Read failed/);
  assert.match(error, /Retry trainer history/);
});

test("saved plan renders original thresholds, future cues and authored targets without presenting a running ramp", async () => {
  const { HistoricalWorkoutPlan } = await server.ssrLoadModule("/src/components/activities/HistoricalWorkoutPlan.tsx");
  const plan = {
    executionId: "saved", preparedUtcMs: "1700000000000", activationRecorded: false, name: "Original plan", mode: "guidance",
    settings: { revision: "original-profile", effectiveUtcMs: "1699999999000", ftpWatts: 241, maximumHeartRateBpm: 190, powerZones: [], heartRateZones: [] },
    recipe: { intervals: [{ name: "Ramp", ending: "10 seconds", target: "Ramp 65 to 75 % FTP" }] },
    intervals: [{ stepId: "step", name: "Ramp", notes: "Original note", ending: { kind: "time", milliseconds: "10000" },
      target: { kind: "ramp", from_watts: 156.65, to_watts: 180.75, setpoint_watts: 156.65 }, cadence: null, cues: ["At 5 seconds: Drink"] }],
    sequence: [1, 1], erg: null,
  };
  const html = renderComponent(HistoricalWorkoutPlan, { plan });
  for (const expected of [/Workout activation is not recorded/, /Saved FTP 241 W/, /Ramp 65 to 75 % FTP/,
    /Ramp · 157 → 181 W · starting target 157 W/, /At 5 seconds: Drink/, /Step 1 → Step 1/]) assert.match(html, expected);
  assert.doesNotMatch(html, /current target|<button/);
});

test("workout distance labels retain short interval and millimetre precision", async () => {
  const { WorkoutProgress } = await server.ssrLoadModule("/src/components/training/WorkoutProgress.tsx");
  const interval = { stepId: "distance", name: "Short interval", notes: "", ending: { kind: "distance", millimetres: "75000" }, target: { kind: "open" }, cadence: null, cues: [] };
  const workout = { executionId: "run", revision: "1", name: "Short workout", canFinishRamp: false, state: { kind: "running" }, mode: "guidance", ordinal: 0, totalIntervals: 1, activeMs: "1000", stepElapsedMs: "1000", distanceMm: "1001", calculatedDistance: true, overrideWatts: null, interval };
  const render = () => renderComponent(WorkoutProgress, { workout, ready: true, busy: false, act: async () => {} });
  assert.match(render(), /Distance · 0.075 km/);
  assert.match(render(), /Interval distance · 0.001001.*km/);
  interval.ending.millimetres = "1";
  assert.match(render(), /Distance · 0.000001 km/);
});

test("remote disposal retains its own registration instead of closing a replacement", async () => {
  const calls = [];
  mockIPC((command, args) => { calls.push({ command, args }); });
  const old = await trainingClient.connectRemote(() => {});
  const replacement = await trainingClient.connectRemote(() => {});
  const registrations = calls.filter(call => call.command === "connect_remote");
  assert.notEqual(registrations[0].args.id, registrations[1].args.id);
  await old();
  assert.deepEqual(calls.at(-1), { command: "disconnect_remote", args: { id: registrations[0].args.id } });
  await replacement();
  assert.deepEqual(calls.at(-1), { command: "disconnect_remote", args: { id: registrations[1].args.id } });
});

test("saved ride charts show gaps, measured zero, pauses and estimated values", async () => {
  const { RideChart } = await server.ssrLoadModule("/src/components/activities/RideChart.tsx");
  const bucket = (mean, estimated = false) => ({ mean, coverageMs: "1000", estimated });
  const remainingBuckets = Array(176).fill(null);
  const series = {
    bucketMs: "1000",
    pauseSpans: [["2000", "3000"]],
    power: [bucket(220), bucket(0), null, bucket(180), bucket(210), ...remainingBuckets],
    heartRate: [bucket(140), bucket(142), null, bucket(144), bucket(146), ...remainingBuckets],
    cadence: Array(181).fill(null),
    speed: [bucket(8), bucket(9), null, bucket(9, true), bucket(10, true), ...remainingBuckets],
  };
  const metrics = [
    { metric: "power", mean: 152.5, coverageMs: "4000", missingActiveMs: "0", estimated: false, sources: ["Trainer"] },
    { metric: "speed", mean: 9, coverageMs: "4000", missingActiveMs: "0", estimated: true, sources: ["Trainer"] },
  ];
  const html = renderComponent(RideChart, { series, metrics, elapsedMs: "180897" });
  const power = html.match(/<svg[^>]*aria-label="Power over the ride, average 153 W"[^>]*>.*?<\/svg>/)?.[0] ?? "";
  assert.match(power, /role="img"/);
  assert.match(power, /viewBox="0 0 181 88"/);
  assert.match(html, /<span>00:03:00<\/span>/);
  assert.doesNotMatch(html, />00:03:01</);
  assert.match(power, /<path d="M0,[\d.]+L1,88\.0M3,[\d.]+L4,[\d.]+" vector-effect="non-scaling-stroke"/);
  assert.match(power, /<rect x="2" y="0" width="1" height="88" fill="var\(--line\)" fill-opacity="0\.5"/);
  assert.match(html, /aria-label="Heart rate over the ride"/);
  assert.match(html, /Not recorded: Cadence<\/p>/);
  assert.doesNotMatch(html, /Cadence over the ride/);
  assert.match(html, /aria-label="Speed over the ride, average 32\.4 km\/h"[^>]*>.*stroke-dasharray="4 3"/);
});

test("saved ride comparison rendering", async t => {
  const ride = (id, workoutId, startUtcMs) => ({ id, workoutId, startUtcMs, activeMs: "3400000" });
  const a = ride("selected", "revision-1", "1795179600000");
  const b = ride("same", "revision-1", "1795006800000");
  const other = ride("different", null, "1794834000000");
  const { ComparisonPicker, ComparisonTable } = await server.ssrLoadModule("/src/components/activities/ActivityComparison.tsx");
  const { RideChart } = await server.ssrLoadModule("/src/components/activities/RideChart.tsx");

  await t.test("picker puts the same workout first and excludes the selected ride", () => {
    const props = { rides: [other, a, b], value: "", onChange() {}, onClose() {} };
    const html = renderComponent(ComparisonPicker, { ...props, ride: a });
    assert.match(html, /<option value="" selected="">Choose a ride<\/option>/);
    assert.match(html, /<optgroup label="Same workout"><option value="same">[^<]+ · 00:56:40<\/option><\/optgroup><optgroup label="Other rides"><option value="different">/);
    assert.doesNotMatch(html, /value="selected"/);
    const flat = renderComponent(ComparisonPicker, { ...props, ride: other });
    assert.match(flat, /<option value="selected">.*<option value="same">/);
    assert.doesNotMatch(flat, /optgroup|value="different"/);
  });

  await t.test("table formats signed differences, rounded zeros, coverage and missing values", () => {
    const summary = (mean, coverageMs = "3400000") => ({ mean, coverageMs });
    const comparison = {
      activeMs: { a: "3400000", b: "3530000", delta: "130000" },
      elapsedMs: { a: "3600000", b: "3530000", delta: "-70000" },
      distanceM: { a: 31000, b: 30600, delta: -400 },
      power: { a: summary(235), b: summary(247), delta: 12 },
      heartRate: { a: summary(145), b: summary(142), delta: -3 },
      cadence: { a: summary(0, "3000"), b: null, delta: null },
      speed: { a: null, b: null, delta: null },
    };
    const props = { a: { ride: a }, b: { ride: b }, sameWorkout: true, comparison };
    const html = renderComponent(ComparisonTable, props);
    assert.match(html, /class="pill">Same workout<\/span>/);
    assert.match(html, /Other ride <div class="note [^"]+">[^<]+<\/div>/);
    for (const difference of ["+00:02:10", "−00:01:10", "−0.4 km", "+12 W", "−3 bpm"]) {
      assert.ok(html.includes(`>${difference}</td>`));
    }
    assert.match(html, /<td[^>]*>235 W<div class="note">coverage 00:56:40<\/div><\/td>/);
    assert.match(html, /scope="row">Cadence<\/th><td[^>]*>0 rpm<div class="note">coverage 00:00:03<\/div><\/td><td[^>]*>—<\/td><td[^>]*>—<\/td>/);

    const rounded = renderComponent(ComparisonTable, {
      ...props,
      comparison: {
        ...comparison,
        elapsedMs: { a: "3600000", b: "3599919", delta: "-81" },
        power: { a: summary(235), b: summary(235.3), delta: 0.3 },
      },
    });
    assert.match(rounded, /scope="row">Elapsed time<\/th>.*?<td[^>]*>00:00:00<\/td><\/tr>/);
    assert.match(rounded, /scope="row">Power<\/th>.*?<td[^>]*>0 W<\/td><\/tr>/);
  });

  await t.test("charts overlay both rides with a shared scale and accessible averages", () => {
    const bucket = (mean, estimated = false) => ({ mean, coverageMs: "2000", estimated });
    const series = { bucketMs: "2000", pauseSpans: [["0", "1000"]], power: [bucket(247), bucket(100)],
      heartRate: [null, null], cadence: [null, null], speed: [bucket(8, true), bucket(9, true)] };
    const overlay = { bucketMs: "2000", pauseSpans: [["1000", "2000"]], power: [bucket(239), bucket(150), bucket(180), bucket(190)],
      heartRate: [null, null, null, null], cadence: [bucket(80), bucket(90), null, null], speed: [bucket(7, true), bucket(8, true), null, null] };
    const html = renderComponent(RideChart, { series, metrics: [{ metric: "power", mean: 247 }], elapsedMs: "8000",
      other: { series: overlay, metrics: [{ metric: "power", mean: 239 }], label: "Other ride date" } });
    const power = html.match(/<svg[^>]*aria-label="Power over the ride, average 247 W, other ride average 239 W"[^>]*>.*?<\/svg>/)?.[0] ?? "";
    assert.match(html, />247 W · 239 W<\/span>/);
    assert.match(html, /Other ride · Other ride date/);
    assert.match(power, /viewBox="0 0 4 88"/);
    assert.match(power, /stroke-width="1\.5"[^>]*><path d="M0,24\.7L1,[\d.]+L2,[\d.]+L3,[\d.]+" vector-effect="non-scaling-stroke" stroke-opacity="0\.45"><\/path><path d="M0,22\.5L1,[\d.]+" vector-effect="non-scaling-stroke"><\/path>/);
    assert.equal([...power.matchAll(/<rect\b/g)].length, 1);
    assert.equal([...power.matchAll(/<path[^>]+fill-opacity=/g)].length, 1);
    assert.match(html, /aria-label="Speed over the ride"[^>]*>.*stroke-opacity="0\.45" stroke-dasharray="4 3".*stroke-dasharray="4 3"/);
    assert.match(html, /aria-label="Cadence over the ride"/);
    assert.match(html, /Not recorded: Heart rate<\/p>/);
  });
});

test("weekly distance discloses rides without distance in the summary and chart", async () => {
  const { WeeklyTotals } = await server.ssrLoadModule("/src/components/activities/WeeklyTotals.tsx");
  const week = { startUtcMs: "0", rideCount: 2, activeMs: "3600000", distanceIncludesEstimated: false };
  const render = (distanceM, ridesWithoutDistance) => renderComponent(WeeklyTotals, { weeks: [{ ...week, distanceM, ridesWithoutDistance }] });
  const partial = render(20000, 1);
  assert.match(partial, /<title>This week · 2 rides · 01:00:00 · 20 km · 1 ride without distance<\/title>/);
  assert.match(partial, /<p[^>]*>This week · 2 rides · 01:00:00 · 20 km · 1 ride without distance<\/p>/);
  assert.match(render(null, 2), /01:00:00 · 2 rides without distance<\/p>/);
  assert.match(render(0, 0), /01:00:00 · 0 km<\/p>/);
});

test("weekly totals render bars, current-week summary and accessible total", async () => {
  const { WeeklyTotals } = await server.ssrLoadModule("/src/components/activities/WeeklyTotals.tsx");
  const weeks = Array.from({ length: 12 }, (_, index) => ({
    startUtcMs: String(new Date(2026, 8, 7 + index * 7).getTime()),
    rideCount: index === 0 ? 0 : 1,
    activeMs: index === 0 ? "0" : index === 1 ? "1680000" : "720000",
    distanceM: null,
    distanceIncludesEstimated: false,
    ridesWithoutDistance: index === 0 ? 0 : 1,
  }));
  Object.assign(weeks[11], { rideCount: 3, activeMs: "10560000", distanceM: 92400, distanceIncludesEstimated: true, ridesWithoutDistance: 0 });
  const html = renderComponent(WeeklyTotals, { weeks });
  assert.equal([...html.matchAll(/<rect\b/g)].length, 12);
  assert.equal([...html.matchAll(/<title>/g)].length, 12);
  assert.equal([...html.matchAll(/height="2" fill="var\(--line\)"/g)].length, 1);
  assert.match(html, /height="56" fill="var\(--accent\)" opacity="1"/);
  assert.match(html, /<p class="text-sm tabular-nums">This week · 3 rides · 02:56:00 · 92\.4 km<span class="note"> · includes estimated<\/span><\/p>/);
  assert.match(html, /role="img" aria-label="Active time per week for the last 12 weeks, 5 h 12 min in total"/);
});
