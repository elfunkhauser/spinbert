import assert from "node:assert/strict";
import { after, test } from "node:test";
import { setTimeout } from "node:timers/promises";
import { act, createElement, useLayoutEffect, useState } from "react";
import { createServer } from "vite";
import { JSDOM } from "jsdom";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";

const { window } = new JSDOM("<main></main>", { url: "http://localhost", pretendToBeVisual: true });
let phoneLandscape = false;
let phonePortrait = false;
const mediaChanges = new window.EventTarget();
window.matchMedia = query => ({
  get matches() {
    return (phoneLandscape && !query.includes("min-height: 481px"))
      || (phonePortrait && (query.startsWith("(max-width: 640px),") || query.includes("(orientation: portrait)")));
  },
  addEventListener: mediaChanges.addEventListener.bind(mediaChanges),
  removeEventListener: mediaChanges.removeEventListener.bind(mediaChanges),
});
Object.assign(globalThis, { window, document: window.document, localStorage: window.localStorage, IS_REACT_ACT_ENVIRONMENT: true });
for (const name of ["CustomEvent", "Element", "HTMLElement", "HTMLInputElement", "HTMLSelectElement", "HTMLTextAreaElement", "HTMLDialogElement", "HTMLFormElement", "KeyboardEvent", "MutationObserver", "Node", "NodeFilter"]) {
  globalThis[name] = window[name];
}
globalThis.getComputedStyle = window.getComputedStyle.bind(window);
globalThis.requestAnimationFrame = window.requestAnimationFrame.bind(window);
globalThis.cancelAnimationFrame = window.cancelAnimationFrame.bind(window);
const { createRoot } = await import("react-dom/client");
const server = await createServer({ define: { "import.meta.env.TAURI_ENV_TARGET_TRIPLE": '"aarch64-apple-darwin"' },
  server: { middlewareMode: true, hmr: false, ws: false }, appType: "custom" });
after(async () => {
  await server.close();
  window.close();
});

const container = document.querySelector("main");
test("speed defaults to Virtual, falls back with a weight hint and remembers Trainer", async t => {
  const { DashboardSettings } = await server.ssrLoadModule("/src/components/settings/DashboardSettings.tsx");
  const { useSpeedDisplay } = await server.ssrLoadModule("/src/hooks/useSpeedDisplay.ts");
  localStorage.removeItem("speed-display");
  const calls = [];
  mockIPC((command, args) => { assert.equal(command, "set_virtual_speed"); calls.push(args.enabled); });
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); localStorage.removeItem("speed-display"); });
  function Settings() {
    const speedDisplay = useSpeedDisplay({ virtualSpeedNeedsWeight: true });
    return createElement(DashboardSettings, { disabled: false, onCustomize() {}, speedDisplay,
      powerDisplay: { mode: "3s", select() {}, saveError: false } });
  }
  await act(() => root.render(createElement(Settings)));
  assert.match(container.textContent, /Enter your weight for virtual speed/);
  const select = [...container.querySelectorAll("select")].find(s => s.value === "virtual");
  assert.ok(select);
  await act(async () => { select.value = "trainer"; select.dispatchEvent(new window.Event("change", { bubbles: true })); });
  assert.equal(localStorage.getItem("speed-display"), "trainer");
  assert.deepEqual(calls, [true, false]);
  assert.doesNotMatch(container.textContent, /Enter your weight/);
  await act(() => root.render(createElement(Settings, { key: "reloaded" })));
  assert.ok([...container.querySelectorAll("select")].some(s => s.value === "trainer"));
  assert.deepEqual(calls, [true, false, false]);
});
test("the saved 20-minute suggestion changes FTP only when accepted", async t => {
  const { SavedRampFtpSuggestion } = await server.ssrLoadModule("/src/components/activities/RampFtpSuggestion.tsx");
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); });
  const saves = [];
  mockIPC(command => {
    assert.equal(command, "saved_activity");
    return { rampFtpEstimate: { kind: "twenty_minute", ftpWatts: 237, averageWatts: 250 } };
  });
  const athlete = { state: { kind: "ready", saved: { ftpWatts: 210 } },
    save: async edit => { saves.push(edit); return true; } };
  await act(() => root.render(createElement(SavedRampFtpSuggestion, { activityId: "ride", athlete })));
  assert.match(container.textContent, /95%.*20-minute.*250 W/);
  assert.deepEqual(saves, []);
  await act(() => container.querySelector("button").click());
  assert.deepEqual(saves, [{ field: "ftp", value: 237 }]);
});
const liveMetricsProps = { metrics: [], displayWatts: null, activeMs: null, ftpWatts: null, rideTotals: null,
  busy: false, sourceName: () => "", prefer() {} };

test("a missing remembered source offers its picker even for a hidden metric", async t => {
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));
  await act(() => root.render(createElement(LiveMetrics, { ...liveMetricsProps, selectedTiles: [], sourceName: () => "Strap",
    metrics: [{ metric: "heart_rate", value: null, source: null, candidates: [], preferred: { deviceId: "strap", protocol: "heart_rate", available: false } }] })));
  assert.match(container.textContent, /Strap unavailable. Choose a source/);
  assert.ok(container.querySelector('button[aria-label*="Heart rate"][aria-label*="Strap"]'));
});

test("Spinbert workouts have their own section and can be copied to Your workouts", async t => {
  let reportIntersection;
  globalThis.IntersectionObserver = class {
    constructor(report) { reportIntersection = report; }
    observe() {}
    disconnect() {}
  };
  t.after(() => { delete globalThis.IntersectionObserver; });
  const { WorkoutLibrary } = await server.ssrLoadModule("/src/components/workouts/WorkoutLibrary.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });
  const builtIn = { header: { version: 1, id: "spinbert-4x4", name: "Norwegian 4×4", sport: "cycling" },
    nodes: [{ step: { id: "work", label: "Hard effort", notes: "Pace the efforts evenly.", cadenceRpm: null, cues: [],
      prescription: { constant: { end: { time_ms: 240000 }, target: { power: { ftp_basis_points: { lower: 10600, upper: 11000 } } } } } } }] };
  const { id, label, prescription } = builtIn.nodes[0].step;
  const preview = { occurrences: "1", timedMs: "240000", distanceMm: "0", manualSteps: "0",
    intervals: [{ id, label, prescription, name: label, ending: "240 seconds", target: "Power 106 to 110 % FTP" }], sequence: [0] };
  const personal = [{ id: "my-4x4", name: builtIn.header.name }];
  let emptyCatalog = false;
  let copy;
  let savedSettings;
  mockIPC((command, args) => {
    if (command === "built_in_workouts") return emptyCatalog ? [] : [
      { document: builtIn, preview, workoutType: "VO2max" },
      { document: { ...builtIn, header: { ...builtIn.header, id: "spinbert-test", name: "Ramp test" } }, preview, workoutType: "Test" },
    ];
    if (command === "saved_workouts") return personal;
    if (command === "athlete_settings") return { version: 1, revision: "original", effectiveUtcMs: "0",
      ftpWatts: null, maximumHeartRateBpm: 185, powerZones: [], heartRateZones: [] };
    if (command === "save_athlete_settings") return savedSettings = JSON.parse(args.document);
    if (command === "saved_workout") return args.id === copy?.header.id ? copy : builtIn;
    if (command === "preview_workout") return preview;
    assert.equal(command, "save_workout");
    assert.equal(args.replaces, null);
    copy = JSON.parse(args.document);
    personal.unshift(copy.header);
    return copy;
  });

  const { useAthleteSettings } = await server.ssrLoadModule("/src/hooks/useAthleteSettings.ts");
  function Library() {
    return createElement(WorkoutLibrary, { athlete: useAthleteSettings(true, 0), ready: true, busy: false,
      active: false, canStartErg: false, startWorkout: () => assert.fail("Copying a workout must not start it") });
  }
  await act(() => root.render(createElement(Library)));
  const sections = () => container.querySelectorAll('[aria-label="Workout library"] > section');
  const [userList, catalog] = sections();
  assert.equal(userList.querySelector("h3").textContent, "Your workouts · 1");
  assert.equal(catalog.querySelector("h3").textContent, "Spinbert workouts · 2");
  assert.equal(userList.querySelectorAll("li button").length, 1);
  assert.match(catalog.querySelector("li button").textContent, /4:00/);
  assert.match(userList.querySelector("li button").textContent, /4:00/);
  const vo2Tab = [...catalog.querySelectorAll('[role="tab"]')].find(tab => tab.textContent === "VO2max");
  reportIntersection([{ intersectionRatio: 0.5 }]);
  assert.equal(vo2Tab.parentElement.hasAttribute("data-more-filters"), true);
  reportIntersection([{ intersectionRatio: 1 }]);
  assert.equal(vo2Tab.parentElement.hasAttribute("data-more-filters"), false);
  await act(() => vo2Tab.focus());
  assert.equal(catalog.querySelectorAll(".workout-list-row").length, 1);
  assert.equal(userList.querySelectorAll(".workout-list-row").length, 1);
  await act(() => catalog.querySelector("h3 button").click());
  assert.equal(catalog.querySelector("li"), null);
  await act(() => container.querySelector('[aria-label="Reload workouts"]').click());
  assert.equal(sections()[1].querySelector("li"), null);
  await act(() => sections()[1].querySelector("h3 button").click());
  await act(() => sections()[1].querySelector("li button").click());
  const detail = container.querySelector("#workout-detail");
  assert.match(detail.textContent, /106–110% FTP/);
  const prepare = detail.querySelector('[aria-label^="Prepare"]');
  assert.equal(prepare.disabled, true);
  const ftpHint = prepare.parentElement.nextElementSibling;
  assert.equal(ftpHint.textContent, "Needs your FTP");
  assert.equal(prepare.getAttribute("aria-describedby"), ftpHint.id);
  assert.deepEqual([...prepare.parentElement.querySelectorAll("button")].map(button => button.textContent), ["Prepare", "Copy"]);
  assert.equal(detail.querySelector("form"), null);

  const ftp = container.querySelector('[aria-label="Workout library"] input[type="number"]');
  await act(() => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value").set.call(ftp, "250");
    ftp.dispatchEvent(new window.Event("input", { bubbles: true }));
  });
  await act(() => ftp.form.querySelector("button").click());
  assert.equal(savedSettings.ftpWatts, 250);
  assert.equal(savedSettings.maximumHeartRateBpm, 185);
  assert.equal(detail.querySelector('[aria-label^="Prepare"]').disabled, false);
  assert.doesNotMatch(container.textContent, /Needs your FTP|Set your FTP to ride/);

  await act(() => detail.querySelector('button[aria-label="Copy Norwegian 4×4"]').click());
  assert.notEqual(copy.header.id, builtIn.header.id);
  assert.deepEqual(copy.nodes, builtIn.nodes);
  await act(() => sections()[0].querySelector("li button").click());
  assert.ok(container.querySelector('button[aria-label="Edit Norwegian 4×4 (copy)"]'));
  assert.equal(sections()[1].querySelectorAll("li").length, 1);
  emptyCatalog = true;
  await act(() => container.querySelector('[aria-label="Reload workouts"]').click());
  assert.equal(sections()[1].querySelector("h3").textContent, "Spinbert workouts · 0");
  assert.equal(sections()[1].querySelector('[role="tablist"]'), null);
});

test("accepting a ZWO conversion unlocks the imported workout row", async t => {
  const { WorkoutLibrary } = await server.ssrLoadModule("/src/components/workouts/WorkoutLibrary.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });
  const item = { id: "zwo-workout", name: "Converted intervals" };
  const existing = { id: "existing", name: "Existing workout" };
  let saved = false;
  mockIPC((command, args) => {
    switch (command) {
      case "built_in_workouts": return [];
      case "saved_workouts": return saved ? [item, existing] : [existing];
      case "saved_workout": return { header: { id: args.id, name: item.name }, nodes: [] };
      case "preview_workout_import":
        assert.equal(args.format, "zwo");
        return { id: "preview", format: "zwo", direction: "import", name: item.name, filename: "intervals.zwo",
          sequence: "1", ftpWatts: null, workout: { occurrences: "1", timedMs: "60000", distanceMm: "0", manualSteps: "0", intervals: [], sequence: [] },
          notices: [{ occurrence: 0, field: "Target", message: "Rounded power", maximumErrorMilliwatts: null }] };
      case "apply_workout_file":
        assert.deepEqual(args, { id: "preview", acceptChanges: true });
        saved = true;
        return { kind: "imported", name: item.name };
      default: assert.fail(`Unexpected command ${command}`);
    }
  });
  await act(() => root.render(createElement(WorkoutLibrary, {
    ready: true, busy: false, active: false, visible: false, athlete: { state: { kind: "loading" } },
  })));
  const button = text => [...container.querySelectorAll("button")].find(element => element.textContent === text);
  const row = name => [...container.querySelectorAll(".workout-list-row")].find(element => element.textContent === name);
  const format = container.querySelector("select");
  await act(() => {
    format.value = "zwo";
    format.dispatchEvent(new window.Event("change", { bubbles: true }));
  });
  await act(() => button("Import ZWO").click());
  assert.equal(row(existing.name).disabled, true);
  assert.equal(button("Import workout").disabled, true);
  await act(() => container.querySelector("#workout-file-title").parentElement.querySelector('input[type="checkbox"]').click());
  await act(() => button("Import workout").click());
  assert.match(container.textContent, /Imported Converted intervals\./);
  assert.equal(row(existing.name).disabled, false);
  assert.equal(row(item.name).disabled, false);
  await act(() => row(item.name).click());
  assert.equal(row(item.name).getAttribute("aria-expanded"), "true");
});

test("Start trainer is available after initial control is denied", async t => {
  const { TrainerSettings } = await server.ssrLoadModule("/src/components/settings/TrainerSettings.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));
  const sent = [];
  const message = "Trainer control denied. Close any other trainer app and retry.";
  const denied = { generation: "1", ready: false, owned: false, canAcquire: true, controlFailed: true, message,
    powerRange: { minimumWatts: 50, maximumWatts: 600, incrementWatts: 1 } };
  const props = { cancelEdit() {}, cleanupRequested: false, connected: true, busy: false,
    send: command => sent.push(command), nudgePower: async () => {} };
  const render = (control, connected = true) => act(() => root.render(createElement(TrainerSettings, { ...props, control, connected })));
  const start = () => [...container.querySelectorAll("button")].find(button => button.textContent === "Start trainer");

  await render(denied);
  assert.equal(container.querySelector('[role="status"]').textContent, message);
  assert.equal(start()?.disabled, false);
  await act(() => start().click());
  assert.deepEqual(sent, [{ kind: "acquire" }]);
  await render({ ...denied, owned: true, ready: true, canAcquire: false });
  assert.equal(start(), undefined);
  await render({ ...denied, confirmationRequired: true, controlFailed: false });
  const retry = [...container.querySelectorAll("button")].find(button => button.textContent === "Retry trainer control");
  assert.equal(retry.disabled, false);
  assert.equal(sent.length, 1);
  await act(() => retry.click());
  assert.deepEqual(sent[1], { kind: "acquire" });
  await render(denied, false);
  assert.equal(start(), undefined);
});

test("preparation explains each start gate and accepts rounding beside the actions", async t => {
  const { WorkoutPreparationActions } = await server.ssrLoadModule("/src/components/workouts/WorkoutPreparation.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));
  let starts = 0;
  function Preparation({ canStartErg }) {
    const [accepted, accept] = useState(false);
    const model = { state: { kind: "reviewed", draft: { erg: true }, preparation: { approximationRequired: true }, accepted },
      accept, start: () => starts++ };
    return createElement(WorkoutPreparationActions, { model, canStartErg, blocked: false });
  }
  const render = canStartErg => act(() => root.render(createElement(Preparation, { canStartErg })));
  await render(false);
  const start = container.querySelector(".primary");
  const hint = () => document.getElementById(start.getAttribute("aria-describedby"))?.textContent;
  assert.equal(start.disabled, true);
  assert.equal(hint(), "Confirm trainer rounding to start");
  const checkbox = container.querySelector(".workout-prepare-actions input");
  assert.equal(checkbox.closest("details"), null);
  await act(() => checkbox.click());
  assert.equal(hint(), "Take trainer control to start ERG");
  await render(true);
  assert.equal(start.disabled, false);
  assert.equal(hint(), undefined);
  await act(() => start.click());
  assert.equal(starts, 1);
});

test("start page keeps preferences during reload and saves section edits", async t => {
  const { useDashboardSections } = await server.ssrLoadModule("/src/hooks/useDashboardSections.ts");
  const { RideDashboardSection } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx");
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });

  const firstLoad = Promise.withResolvers();
  const restored = Promise.withResolvers();
  let preferences = firstLoad.promise;
  const saves = [];
  mockIPC((command, args) => {
    if (command === "save_hidden_dashboard_sections") return saves.push(args.sections);
    if (command === "hidden_dashboard_sections") return preferences.then(({ hidden }) => hidden);
    if (command === "workout_placement") return "main";
    assert.equal(command, "dashboard_tiles");
    return preferences.then(({ tiles }) => tiles);
  });

  function Dashboard({ revision, editing }) {
    const dashboard = useDashboardSections(true, revision);
    return [
      createElement(RideDashboardSection, { key: "liveMetrics", id: "liveMetrics", dashboard, editing: false },
        createElement(LiveMetrics, { ...liveMetricsProps, selectedTiles: dashboard.state.tiles })),
      createElement(RideDashboardSection, { key: "equipment", id: "equipment", label: "Equipment", dashboard, editing }, "Equipment controls"),
    ];
  }
  const render = (revision, editing = false) => act(() => root.render(createElement(Dashboard, { revision, editing })));
  const tileLabels = () => [...container.querySelectorAll(".metric-tile h2")].map(tile => tile.textContent);

  await render(0);
  assert.equal(container.textContent, "");
  await act(async () => firstLoad.resolve({ hidden: ["equipment"], tiles: ["speed"] }));
  assert.deepEqual(tileLabels(), ["Speed"]);
  assert.doesNotMatch(container.textContent, /Equipment controls/);

  preferences = restored.promise;
  await render(1);
  assert.deepEqual(tileLabels(), ["Speed"]);
  assert.doesNotMatch(container.textContent, /Equipment controls/);
  await act(async () => restored.resolve({ hidden: [], tiles: ["distance"] }));
  assert.deepEqual(tileLabels(), ["Distance"]);
  assert.match(container.textContent, /Equipment controls/);
  await render(1, true);
  const checkbox = container.querySelector('input[type="checkbox"]');
  assert.equal(checkbox.labels[0].textContent, "Show Equipment");
  assert.equal(checkbox.checked, true);
  await act(() => checkbox.click());
  assert.equal(checkbox.checked, false);
  assert.match(checkbox.closest("label").nextElementSibling.className, /opacity-50/);
  await act(() => checkbox.click());
  assert.deepEqual(saves, [["equipment"], []]);
  assert.equal(checkbox.checked, true);
  await render(1);
  assert.match(container.textContent, /Equipment controls/);
});

test("rapid dashboard edits persist in order and a failed edit stays visible", async t => {
  const writes = [];
  const tileWrites = [];
  const first = Promise.withResolvers();
  const publish = mockTrainingSession((command, args) => {
    if (command === "workout_placement") return "main";
    if (command === "save_dashboard_tiles") tileWrites.push(args.tiles);
    if (command === "save_hidden_dashboard_sections") {
      writes.push(args.sections);
      if (writes.length === 1) return first.promise;
      if (writes.length === 2) throw Error("Could not save dashboard sections");
    }
    return [];
  });
  await mountTraining(t);
  await publish({ recording: { state: "idle", storage: "healthy", activeMs: "0", elapsedMs: "0", metrics: [], wheelSettings: [] } });
  await act(() => container.querySelector('[aria-label="Edit start page"]').click());
  const checkbox = label => [...container.querySelectorAll("label")].find(node => node.textContent === label).querySelector("input");
  await act(() => checkbox("Show Equipment").click());
  await act(() => checkbox("Show Trainer").click());
  await act(() => container.querySelector('[aria-label="Remove Speed"]').click());
  assert.equal(checkbox("Show Trainer").checked, false);
  assert.deepEqual(writes, [["equipment"]]);
  assert.deepEqual(tileWrites, []);
  await act(() => first.resolve());
  assert.deepEqual(writes, [["equipment"], ["equipment", "trainer"]]);
  assert.deepEqual(tileWrites, [["heart_rate", "distance", "cadence"]]);
  assert.equal(checkbox("Show Equipment").checked, false);
  assert.equal(checkbox("Show Trainer").checked, true);
  assert.equal(container.querySelector('[aria-label="Remove Speed"]'), null);
  assert.match(container.textContent, /Could not save dashboard sections/);
});

test("the phone header announces the full equipment reconnect status", async t => {
  const { StatusBar } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));
  await act(() => root.render(createElement(StatusBar, {
    phoneRide: true, session: { busy: "Reconnecting equipment", ready: true, powerDisplay: { watts: null } },
    remote: { phone: {}, clicks: { left: null, right: null } },
  })));
  const status = container.querySelector('header > [role="status"]');
  assert.equal(status.textContent, "Reconnecting equipment…");
  assert.equal(status.querySelector("svg").getAttribute("aria-hidden"), "true");
});

test("both live power readouts display zero below 5 W", async t => {
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const { RideReadout } = await server.ssrLoadModule("/src/components/training/StatusBar.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));

  for (const [value, shown] of [[null, "—"], [2, "0"], [4.9, "0"], [5, "5"]]) {
    const metrics = [{ metric: "power", value, candidates: [] }];
    await act(() => root.render(createElement("div", null,
      createElement(LiveMetrics, { ...liveMetricsProps, displayWatts: value, selectedTiles: [], metrics }),
      createElement("div", { id: "ride-hud" }, createElement(RideReadout, { recording: { metrics }, displayWatts: value })),
    )));
    assert.equal(container.querySelector(".power-readout .numeric > span").textContent, shown);
    assert.equal(container.querySelector("#ride-hud .numeric").textContent, shown);
  }
});

test("choosing any metric focuses its first edit button, including the last available metric", async t => {
  const { LiveMetrics } = await server.ssrLoadModule("/src/components/training/LiveMetrics.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));

  function Editor() {
    const [selectedTiles, setTiles] = useState([
      "heart_rate", "distance", "cadence", "speed", "ride_time", "percent_ftp", "avg_heart_rate", "avg_cadence",
    ]);
    return createElement(LiveMetrics, { ...liveMetricsProps, selectedTiles, saveTiles: async next => setTiles(next) });
  }

  const press = (element, key) => act(() => {
    element.dispatchEvent(new window.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  });
  await act(() => root.render(createElement(Editor)));
  const addTile = () => container.querySelector('button[aria-label="Add metric"]');
  for (const [label, last] of [["Avg power", false], ["Work", true]]) {
    const add = addTile();
    assert.equal(add.textContent, "Add metric");
    assert.equal(add.parentElement.lastElementChild, add);
    assert.ok(add.previousElementSibling.matches("article.metric-tile"));
    add.focus();
    await press(add, "Enter");
    const item = [...document.querySelectorAll('[role="menuitem"]')].find(item => item.textContent === label);
    assert.ok(item, `${label} is in the Add metric menu`);
    item.focus();
    await press(item, "Enter");
    // Radix restores focus on a timer after the menu unmounts.
    await act(() => setTimeout(0));
    assert.equal(addTile() === null, last);
    assert.equal(document.activeElement?.getAttribute("aria-label"), `Move ${label} left`);
  }
  await act(() => container.querySelector('button[aria-label="Remove Work"]').click());
  assert.equal(document.activeElement, addTile());
});

test("successful manual disconnect forgets only that device for startup", async t => {
  const { useTrainingSession, readEquipment } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
    localStorage.clear();
  });
  const saved = { trainer: "trainer", sensors: ["strap", "cadence"] };
  localStorage.setItem("remembered-equipment", JSON.stringify(saved));
  let rejectDisconnect = true;
  const disconnected = [];
  mockIPC((command, args) => {
    if (command === "watch_session") window.__TAURI_INTERNALS__.runCallback(args.onSnapshot.id, {
      index: 0, message: { connection: "connected", device: { id: "trainer" }, sensors: [] },
    });
    if (command === "disconnect_sensor") {
      disconnected.push(args.deviceId);
      if (rejectDisconnect) throw Error("Still connected");
    }
  });
  let session;
  function Equipment() {
    session = useTrainingSession();
    return null;
  }
  await act(() => root.render(createElement(Equipment)));
  await act(() => session.disconnect());
  assert.deepEqual(readEquipment(), saved);
  rejectDisconnect = false;
  await act(() => session.connectSensor("power", "cycling_power"));
  assert.deepEqual(readEquipment().sensors, ["strap", "cadence", "power"]);
  await act(() => session.disconnectSensor("strap"));
  assert.deepEqual(readEquipment(), { trainer: "trainer", sensors: ["cadence", "power"] });
  await act(() => session.disconnect());
  assert.deepEqual(readEquipment(), { trainer: "", sensors: ["cadence", "power"] });
  assert.deepEqual(disconnected, ["trainer", "strap", "trainer"]);
});

test("startup misses stay quiet and manual equipment failures appear next to their controls", async t => {
  const { useTrainingSession } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const { DeviceControls } = await server.ssrLoadModule("/src/components/training/DeviceControls.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
    localStorage.clear();
  });
  localStorage.setItem("remembered-equipment", JSON.stringify({ trainer: "trainer", sensors: [] }));
  let scans = 0;
  let result = "empty";
  const trainer = { id: "trainer", name: "Test trainer", advertisedProtocols: ["ftms"] };
  mockIPC((command, args) => {
    if (command === "watch_session") window.__TAURI_INTERNALS__.runCallback(args.onSnapshot.id, {
      index: 0, message: { connection: "disconnected", sensors: [] },
    });
    if (command === "connect_device") throw Error("The trainer stopped responding.");
    if (command !== "scan_devices") return;
    scans++;
    if (result === "denied") throw { code: { type: "bluetooth", reason: "permission_denied" }, message: "Allow Bluetooth access in system settings, then retry." };
    return result === "empty" ? [] : [trainer];
  });
  let session;
  function Equipment() {
    session = useTrainingSession();
    return createElement(DeviceControls, { session });
  }
  await act(() => root.render(createElement(Equipment)));
  const button = label => [...container.querySelectorAll("button")].find(button => button.textContent === label);
  const scan = button("Scan Bluetooth");
  assert.equal(scans, 1);
  assert.equal(session.error, null);
  assert.equal(container.querySelector('[role="alert"]'), null);
  await act(() => scan.click());
  assert.match(scan.parentElement.querySelector(".error")?.textContent, /Pedal to wake the trainer/);
  assert.deepEqual(session.trainers, []);
  result = "denied";
  await act(() => scan.click());
  assert.match(scan.parentElement.querySelector(".error")?.textContent, /Allow Bluetooth access in system settings/);
  result = "awake";
  await act(() => scan.click());
  assert.equal(session.error, null);
  assert.equal(session.selectedId, "trainer");
  assert.deepEqual(session.trainers, [trainer]);
  assert.equal(container.querySelector('[role="alert"]'), null);
  const connect = button("Connect trainer");
  await act(() => connect.click());
  assert.equal(session.error, null);
  assert.equal(connect.parentElement.parentElement.querySelector(".error")?.textContent, "The trainer stopped responding.");
});

test("equipment connect buttons track their own pending requests and errors", async t => {
  const { useTrainingSession } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const { DeviceControls } = await server.ssrLoadModule("/src/components/training/DeviceControls.tsx");
  const { useRemoteControls } = await server.ssrLoadModule("/src/hooks/useRemoteControls.ts");
  const { RemoteSettings } = await server.ssrLoadModule("/src/components/settings/RemoteSettings.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
    localStorage.clear();
  });
  const trainer = { id: "trainer", name: "Test trainer", advertisedProtocols: ["ftms"] };
  const strap = { id: "strap", name: "Chest strap", advertisedProtocols: ["heart_rate"] };
  const spare = { id: "spare", name: "Spare strap", advertisedProtocols: ["heart_rate"] };
  const cadence = { id: "cadence", name: "Cadence sensor", advertisedProtocols: ["csc"] };
  const sensors = [{ deviceId: cadence.id, device: cadence, connected: true, protocols: ["csc"] }];
  const trainerConnect = Promise.withResolvers();
  const sensorConnect = Promise.withResolvers();
  const spareConnect = Promise.withResolvers();
  const remoteConnect = Promise.withResolvers();
  const scan = Promise.withResolvers();
  const found = [trainer, strap, spare, cadence];
  const requests = [];
  let sendSnapshot;
  let scans = 0;
  mockIPC((command, args) => {
    if (command === "watch_session") {
      let index = 0;
      sendSnapshot = message => window.__TAURI_INTERNALS__.runCallback(args.onSnapshot.id, { index: index++, message });
      sendSnapshot({ connection: "disconnected", sensors });
    }
    if (command === "scan_devices") return scans++ === 0 ? found : scan.promise;
    if (command === "connect_device" || command === "connect_sensor" || command === "connect_remote") {
      requests.push([command, args.deviceId]);
      if (args.deviceId === spare.id) return spareConnect.promise;
      return { connect_device: trainerConnect, connect_sensor: sensorConnect, connect_remote: remoteConnect }[command].promise;
    }
  });
  function Equipment() {
    const session = useTrainingSession();
    const remote = useRemoteControls(session, "ride", () => {});
    return [createElement(DeviceControls, { key: "devices", session }),
      createElement(RemoteSettings, { key: "remote", remote })];
  }
  await act(() => root.render(createElement(Equipment)));
  const button = label => [...container.querySelectorAll("button")].find(button => button.textContent === label);
  await act(() => button("Scan Bluetooth").click());
  const trainerButton = button("Connect trainer");
  const sensorButton = button("Connect sensor");
  const remoteButton = button("Connect remote");
  await act(() => trainerButton.click());
  assert.equal(sensorButton.disabled, false);
  assert.equal(remoteButton.disabled, false);
  assert.equal(button("Disconnect sensor").disabled, false);
  assert.equal(trainerButton.disabled, true);
  assert.equal(trainerButton.textContent, "Connecting…");
  await act(() => sensorButton.click());
  await act(() => remoteButton.click());
  assert.deepEqual(requests, [["connect_device", trainer.id], ["connect_sensor", strap.id], ["connect_remote", undefined]]);
  assert.equal(sensorButton.disabled, true);
  assert.equal(sensorButton.textContent, "Connecting…");
  assert.equal(remoteButton.textContent, "Please wait…");
  const select = sensorButton.closest(".device-row").querySelector("select");
  await act(() => {
    select.value = spare.id;
    select.dispatchEvent(new window.Event("change", { bubbles: true }));
  });
  assert.equal(sensorButton.disabled, false);
  assert.match(container.querySelector('[aria-label="Heart rate connection status"]').textContent, /Chest strap · Connecting/);
  await act(() => sensorButton.click());
  assert.deepEqual(requests.at(-1), ["connect_sensor", spare.id]);
  await act(() => spareConnect.reject(Error("Spare strap stopped responding.")));
  assert.equal(sensorButton.disabled, false);
  assert.equal(sensorButton.closest(".device-row").parentElement.querySelector('[role="alert"]').textContent, "Spare strap stopped responding.");
  await act(() => {
    select.value = strap.id;
    select.dispatchEvent(new window.Event("change", { bubbles: true }));
  });
  assert.equal(sensorButton.textContent, "Connecting…");
  const scanButton = button("Scan Bluetooth");
  assert.equal(scanButton.disabled, false);
  await act(() => scanButton.click());
  assert.equal(scanButton.disabled, true);

  await act(() => {
    sendSnapshot({ connection: "connected", device: trainer, sensors });
    trainerConnect.resolve();
  });
  assert.equal(trainerButton.textContent, "Disconnect trainer");
  assert.equal(trainerButton.disabled, false);
  assert.equal(sensorButton.textContent, "Connecting…");
  await act(() => {
    sendSnapshot({ connection: "connected", device: trainer, sensors: [...sensors, {
      deviceId: strap.id, device: strap, connected: true, protocols: ["heart_rate"],
    }] });
    sensorConnect.resolve();
  });
  assert.equal(sensorButton.textContent, "Disconnect sensor");
  assert.equal(sensorButton.disabled, false);
  assert.equal(container.querySelector('[aria-label="Heart rate connection status"] [role="alert"]').textContent, "Spare strap stopped responding.");
  assert.equal(remoteButton.disabled, true);
  await act(() => remoteConnect.reject(Error("Controllers unavailable.")));
  await act(() => scan.resolve(found));
  assert.equal(remoteButton.disabled, false);
  assert.equal(scanButton.disabled, false);
});

test("wider History selects the newest saved ride when opened and keeps a manual selection", async t => {
  const { ActivityHistory } = await server.ssrLoadModule("/src/components/activities/ActivityHistory.tsx");
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); });
  const rides = ["new", "old"].map((id, i) => ({ id, startUtcMs: String(2000 - i * 1000), state: "completed", activeMs: "1000" }));
  const requests = [];
  mockIPC((command, args) => {
    if (command === "saved_rides") return rides;
    if (command === "saved_activity") { requests.push(args.activityId); throw Error("Unavailable"); }
    return [];
  });
  const render = visible => act(() => root.render(createElement(ActivityHistory, { ready: true, phone: false, visible })));
  await render(false);
  assert.deepEqual(requests, []);
  await render(true);
  assert.deepEqual(requests, ["new"]);
  await act(() => container.querySelectorAll("li button")[1].click());
  await render(false);
  await render(true);
  assert.deepEqual(requests, ["new", "old"]);
});

test("phone history opens one ride and returns to its list page", async t => {
  const { ActivityHistory } = await server.ssrLoadModule("/src/components/activities/ActivityHistory.tsx");
  const { savedRidePageSize } = await server.ssrLoadModule("/src/generated/bindings.ts");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });
  const rides = Array.from({ length: savedRidePageSize + 2 }, (_, i) => ({
    id: String(i), startUtcMs: String(1700000000000 - i * 3600000), state: "completed",
    elapsedMs: "60000", activeMs: "60000", workoutId: null, interruptionReason: null,
  }));
  const activity = { ride: rides[savedRidePageSize], metrics: [], pausedMs: "0", distanceM: null,
    distanceMethod: null, distanceCoverageMs: "0", distanceSources: [] };
  const pending = Promise.withResolvers();
  let summary = pending.promise;
  let deleted;
  mockIPC((command, args) => {
    if (command === "saved_rides") return rides.slice(args.offset, args.offset + savedRidePageSize);
    if (command === "weekly_totals") return [];
    if (command === "saved_activity") {
      assert.equal(args.activityId, activity.ride.id);
      return summary;
    }
    if (command === "saved_activity_series") return { bucketMs: "1000", power: [], heartRate: [], cadence: [], speed: [] };
    assert.equal(command, "delete_activity");
    deleted = args.activityId;
    rides.splice(rides.indexOf(activity.ride), 1);
  });
  const render = phone => act(() => root.render(createElement(ActivityHistory, { phone, ready: true, savedId: null })));
  const button = label => [...document.querySelectorAll("button")].find(node => node.textContent === label);
  const click = element => act(() => element.click());
  await render(true);
  const [list, detail] = container.querySelector(".activity-history").children;
  assert.equal(detail.hidden, true);
  await click(button("Older rides"));
  const row = list.querySelector("li button");
  await click(row);
  assert.equal(list.hidden, true);
  assert.equal(detail.hidden, false);
  assert.equal(document.activeElement, button("History"));
  assert.match(detail.textContent, /Loading activity/);
  await click(button("History"));
  await new Promise(requestAnimationFrame);
  assert.equal(document.activeElement, row);
  assert.equal(list.hidden, false);
  assert.equal(detail.hidden, true);
  assert.equal(button("Newer rides").disabled, false);
  await act(() => pending.resolve(activity));
  assert.equal(detail.hidden, true);

  const failure = Promise.withResolvers();
  summary = failure.promise;
  await click(row);
  await act(() => failure.reject(new Error("Ride unavailable")));
  assert.match(detail.querySelector('[role="alert"]').textContent, /Ride unavailable/);
  await click(button("History"));
  summary = activity;
  await click(row);
  await click(button("Compare"));
  const comparisonPicker = () => detail.querySelector('select:has(option[value=""])');
  assert.equal(comparisonPicker().options[1].value, rides.at(-1).id);
  await click(button("History"));
  await click(row);
  assert.equal(comparisonPicker(), null);

  await render(false);
  assert.equal(list.hidden, false);
  assert.equal(detail.hidden, false);
  assert.equal(button("History"), undefined);
  await click(detail.querySelector('[aria-label="Close summary"]'));
  assert.match(detail.textContent, /Select a ride/);

  await render(true);
  await click(row);
  await click(button("Delete saved ride"));
  await click(button("Confirm deletion"));
  assert.equal(deleted, activity.ride.id);
  assert.equal(list.hidden, false);
  assert.equal(detail.hidden, true);
  assert.equal(button("Newer rides").disabled, true);
});

const { TrainingScreen } = await server.ssrLoadModule("/src/pages/TrainingScreen.tsx");
test("the editor uses the native interval order and ignores stale profiles", async t => {
  const { WorkoutNodes } = await server.ssrLoadModule("/src/components/workouts/WorkoutNodes.tsx");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });
  const calls = [];
  mockIPC((command, args) => {
    assert.equal(command, "preview_workout");
    return new Promise(resolve => calls.push({ document: JSON.parse(args.document), resolve }));
  });
  const step = (id, label) => ({ id, label, notes: "", cadenceRpm: null, cues: [],
    prescription: { constant: { end: { time_ms: 60_000 }, target: "open" } } });
  const work = step("work", "Work");
  const recovery = step("recovery", "Recover");
  const draft = [{ repeat: { id: "pair", count: 2, children: [{ step: work }, { step: recovery }] } }];
  const updated = [{ ...draft[0], repeat: { ...draft[0].repeat, count: 1 } }];
  const render = nodes => act(() => root.render(createElement(WorkoutNodes, { nodes, profile: null, change: () => {} })));
  await render(draft);
  await render(updated);
  assert.deepEqual(calls.map(call => call.document.nodes), [draft, updated]);
  const titles = () => [...container.querySelectorAll(".workout-profile-editor button")].map(button => button.title);
  await act(() => calls[1].resolve({ intervals: [work, recovery], sequence: [0, 1] }));
  assert.deepEqual(titles(), ["1. Work · 1:00 · Open", "2. Recover · 1:00 · Open"]);
  await act(() => calls[0].resolve({ intervals: [work, recovery], sequence: [0, 1, 0, 1] }));
  assert.equal(titles().length, 2);
});

test("the builder adds, edits and removes workout cues with exact second offsets", async t => {
  const { WorkoutStep } = await server.ssrLoadModule("/src/components/workouts/WorkoutStep.tsx");
  const root = createRoot(container);
  t.after(() => act(() => root.unmount()));
  let latest;
  function Editor() {
    const [step, change] = useState({ id: "work", label: "", notes: "", cadenceRpm: null, cues: [],
      prescription: { constant: { end: { time_ms: 20_000 }, target: "open" } } });
    latest = step;
    return createElement(WorkoutStep, { step, change, profile: null });
  }
  await act(() => root.render(createElement(Editor)));
  const button = text => [...container.querySelectorAll("button")].find(node => node.textContent === text);
  const field = text => [...container.querySelectorAll("label")].find(node => node.textContent.startsWith(text))?.control;
  const edit = (input, value) => act(() => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value").set.call(input, value);
    input.dispatchEvent(new window.Event("input", { bubbles: true }));
  });
  await act(() => button("Add cue").click());
  await edit(field("Cue text"), "Breathe");
  await act(() => {
    field("Cue timing").value = "offset";
    field("Cue timing").dispatchEvent(new window.Event("change", { bubbles: true }));
  });
  const offset = field("Cue offset");
  assert.equal(offset.max, "19.999");
  await edit(offset, "1.125");
  assert.deepEqual(latest.cues, [{ timing: { at_ms: 1125 }, text: "Breathe" }]);
  await act(() => button("Remove cue 1").click());
  assert.deepEqual(latest.cues, []);
});

test("workout cues appear over Ride with workout progress hidden and clear on expiry", async t => {
  const publish = mockTrainingSession(command => command === "hidden_dashboard_sections" ? ["workoutProgress"] : []);
  await mountTraining(t);
  const showCues = cues => publish({
    recording: { state: "recording", storage: "healthy", activityId: "ride", elapsedMs: "5000", activeMs: "5000", metrics: [], wheelSettings: [] },
    workout: { canFinishRamp: false, activityId: "ride", mode: "guidance", state: { kind: "running" }, ordinal: 0, totalIntervals: 1,
      activeMs: "5000", stepElapsedMs: "5000", overrideWatts: null, activeCues: cues,
      interval: { name: "Work", ending: { kind: "time", milliseconds: "20000" }, target: { kind: "open" }, cues: [] } },
  });
  const banner = () => container.querySelector('[role="status"][aria-label="Workout cues"]');
  await showCues(["Breathe"]);
  assert.equal(banner()?.textContent, "Breathe");
  assert.equal(banner().querySelector("button, [tabindex]"), null);
  await showCues([]);
  assert.ok(!banner()?.textContent);
});

function mountTraining(t, Screen = TrainingScreen) {
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); phoneLandscape = false; phonePortrait = false; clearMocks(); });
  return act(() => root.render(createElement(Screen)));
}

function mockTrainingSession(invoke = () => []) {
  let channel;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    return invoke(command, args);
  });
  return snapshot => act(() => channel.onmessage({ connection: "disconnected", sensors: [], ...snapshot }));
}

test("hidden ride sections keep recording actions and the free ride receipt available", async t => {
  let phoneHandler;
  const commands = [];
  const publish = mockTrainingSession((command, args) => {
    if (command === "plugin:event|listen" && args.event === "phone-command") phoneHandler = args.handler;
    if (command === "hidden_dashboard_sections") return ["activityRecording", "workoutProgress", "liveMetrics"];
    if (command === "workout_placement") return "main";
    if (["pause_recording", "apply_phone_command", "finish_recording"].includes(command)) commands.push(command);
    if (command === "saved_activity") throw Error("Detail requested");
    return [];
  });
  await mountTraining(t);
  const updateRide = state => publish({
    workout: null,
    recording: { state, storage: "healthy", activityId: "ride", elapsedMs: "600000", activeMs: "600000",
      metrics: [], wheelSettings: [], suspendObservationAvailable: true },
  });
  await updateRide("recording");
  await act(() => window.__TAURI_INTERNALS__.runCallback(phoneHandler, { payload: { id: "1-1", command: { kind: "pause" } } }));
  assert.deepEqual(commands, ["apply_phone_command"]);
  const pause = container.querySelector('[aria-label="Pause ride"]');
  assert.ok(pause, "Pause ride remains available");
  await act(() => pause.click());
  await updateRide("paused");
  await act(() => container.querySelector('[aria-label="Finish & save"]').click());
  await act(() => [...document.querySelectorAll('[role="dialog"] button')].find(button => button.textContent === "Save ride").click());
  assert.deepEqual(commands, ["apply_phone_command", "pause_recording", "finish_recording"]);
  await updateRide("completed");
  const receipt = container.querySelector('[aria-label="Ride saved"] button');
  assert.equal(receipt?.textContent, "View in History");
  await act(() => receipt.click());
  assert.equal(container.querySelector('[role="tab"][title="History"]').ariaSelected, "true");
});

test("a hidden recording section keeps the completed FTP test suggestion", async t => {
  const publish = mockTrainingSession(command => {
    if (command === "hidden_dashboard_sections") return ["activityRecording"];
    if (command === "workout_placement") return "main";
    if (command === "ramp_result") return { kind: "twenty_minute", ftpWatts: 237, averageWatts: 250 };
    return [];
  });
  await mountTraining(t);
  await publish({
    workout: { name: "20-minute test", rampTest: false, canFinishRamp: false, twentyMinuteTest: true, ordinal: 4, totalIntervals: 5,
      state: { kind: "completed" }, activityId: "ride", executionId: "test", revision: "1",
      activeMs: "0", interval: null, overrideWatts: null },
    recording: { state: "recording", storage: "healthy", activityId: "ride", elapsedMs: "1000", activeMs: "1000",
      persistedThroughMs: "1000", metrics: [], wheelSettings: [], suspendObservationAvailable: true },
  });
  await act(async () => {});
  assert.match(container.textContent, /Estimated FTP: 237 W/);
});

test("power display defaults to 3 s and persists Instant for the ride readouts and % FTP", async t => {
  const publish = mockTrainingSession(command => {
    if (command === "dashboard_tiles") return ["percent_ftp", "avg_power"];
    if (command === "athlete_settings") return { ftpWatts: 200, powerZones: [], heartRateZones: [] };
    return [];
  });
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); localStorage.removeItem("power-display"); });
  async function mount(key) {
    await act(() => root.render(createElement(TrainingScreen, { key })));
    await publish({ workout: null,
      recording: { state: "recording", activityId: "ride", elapsedMs: "2000", activeMs: "2000", storage: "healthy",
        metrics: [{ metric: "power", value: 250, candidates: [] }], threeSecondPower: 150,
        rideTotals: { avgPower: 100 }, wheelSettings: [] } });
  }
  const power = () => container.querySelector(".power-readout .numeric > span").textContent;
  const tiles = () => [...container.querySelectorAll(".metric-tile .numeric > span:first-child")].map(s => s.textContent);
  const settings = async () => {
    await act(() => container.querySelector('[role="tab"][title="Settings"]').focus());
    await act(() => [...container.querySelectorAll(".settings-category")].find(tab => tab.textContent === "Dashboard").focus());
    return [...container.querySelectorAll("select")].find(select => select.labels[0]?.textContent.includes("Power display"));
  };
  await mount(1);
  assert.equal(power(), "150");
  assert.deepEqual(tiles(), ["75", "100"]);
  const select = await settings();
  assert.equal(select.selectedOptions[0].textContent, "3 s");
  assert.equal(container.querySelector(".desktop-readout .numeric").textContent, "150");
  await act(() => { select.value = "instant"; select.dispatchEvent(new window.Event("change", { bubbles: true })); });
  assert.equal(container.querySelector(".desktop-readout .numeric").textContent, "250");
  await mount(2);
  assert.equal(power(), "250");
  assert.deepEqual(tiles(), ["125", "100"]);
  const restored = await settings();
  assert.equal(restored.selectedOptions[0].textContent, "Instant");
  await act(() => { restored.selectedIndex = 0; restored.dispatchEvent(new window.Event("change", { bubbles: true })); });
  assert.equal(container.querySelector(".desktop-readout .numeric").textContent, "150");
});

test("the live target and deviation follow a manual ERG override until it clears", async t => {
  const publish = mockTrainingSession();
  await mountTraining(t);
  const interval = { name: "Threshold", ending: { kind: "manual" }, cues: [],
    target: { kind: "power", lower_watts: 240, upper_watts: 260, setpoint_watts: 250 } };
  const update = overrideWatts => publish({
    recording: { state: "recording", storage: "healthy", activityId: "ride", elapsedMs: "0", activeMs: "0",
      threeSecondPower: 170, metrics: [{ metric: "power", value: 200, candidates: [] }], wheelSettings: [] },
    workout: { canFinishRamp: false, activityId: "ride", state: { kind: "running" }, mode: "erg", interval, ordinal: 0,
      totalIntervals: 1, activeMs: "0", stepElapsedMs: "0", overrideWatts },
  });
  const target = () => container.querySelector(".target-chip .numeric").textContent;
  const delta = () => container.querySelector(".power-readout .numeric > .rounded-lg");
  await update(200);
  assert.equal(target(), "200 W");
  assert.equal(delta().textContent, "0");
  assert.ok(delta().classList.contains("text-muted"));
  await update(null);
  assert.equal(target(), "250 W");
  assert.equal(delta().textContent, "-50");
  assert.ok(delta().classList.contains("text-warn"));
});

test("the remote popup opens the only shortcut editor in Settings and moves focus there", async t => {
  mockIPC(() => null);
  await mountTraining(t);
  const trigger = container.querySelector('button[aria-label="Remote settings"]');
  await act(() => trigger.click());
  const popup = document.querySelector('[role="dialog"][aria-label="Remote settings"]');
  assert.equal(popup.querySelector("select"), null);
  const shortcut = [...popup.querySelectorAll("button")].find(button => button.textContent.trim() === "Edit button shortcuts");
  await act(() => shortcut.click());
  await act(() => setTimeout(25));
  await act(() => setTimeout(25));
  assert.equal(document.querySelector('[role="dialog"][aria-label="Remote settings"]'), null);
  assert.equal(container.querySelector('[role="tab"][title="Settings"]').getAttribute("aria-selected"), "true");
  assert.equal(container.querySelector('[role="tab"].settings-category[aria-selected="true"]').textContent, "Remote");
  const firstShortcut = container.querySelector('[aria-label="Right Plus shortcut"]');
  assert.equal(document.activeElement, firstShortcut);
  assert.equal(firstShortcut.closest("fieldset").querySelectorAll("select").length, 4);
});

test("the Ride power trace follows active recording time through pause, background updates, finish and restart", async t => {
  let channel, activityId = null;
  let hidden = [];
  const commands = [];
  const historyRequests = [];
  let placement = "main";
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "hidden_dashboard_sections") return hidden;
    if (command === "save_hidden_dashboard_sections") hidden = args.sections;
    if (command === "athlete_settings" || command === "strava_status" || command === "plugin:updater|check") return null;
    if (command === "workout_placement") return placement;
    if (command === "save_workout_placement") placement = args.placement;
    if (command === "saved_activity") { historyRequests.push(args.activityId); throw Error("Detail requested"); }
    if (command.endsWith("_recording")) {
      commands.push(command);
      if (command === "start_recording") activityId = args.activityId;
      return { activityId };
    }
    return [];
  });
  await mountTraining(t);
  let now = 0;
  t.mock.method(performance, "now", () => now);
  const snapshot = (state, activeMs, elapsedMs, watts, target = null, workout = null) => act(() => channel.onmessage({
    connection: "disconnected", sensors: [], workout,
    trainerControl: target === null ? null : { owned: true, acknowledged: { kind: "power", watts: target } },
    recording: { state, storage: "healthy", activityId, activeMs: String(activeMs), elapsedMs: String(elapsedMs),
      threeSecondPower: watts, metrics: [{ metric: "power", value: watts, candidates: [] }], wheelSettings: [], suspendObservationAvailable: true,
      pendingFragments: 0, pendingEvents: 0, persistedThroughMs: "0" },
  }));
  const trace = () => container.querySelector(".power-trace svg");
  const line = () => trace()?.querySelector('path[fill="none"]').getAttribute("d");
  const click = selector => act(() => container.querySelector(selector).click());
  const button = label => act(() => [...container.querySelectorAll(".recording-actions button")]
    .find(button => (button.ariaLabel ?? button.textContent) === label).click());

  await snapshot("idle", 0, 0, 80);
  now += 9_300_000;
  await snapshot("idle", 0, 0, 140);
  assert.equal(container.querySelector(".power-readout .numeric").textContent, "140W");
  assert.equal(container.querySelector(".power-trace").childElementCount, 0);

  await button("Start ride");
  await snapshot("recording", 0, 0, 100);
  assert.equal(trace(), null);
  await snapshot("recording", 1000, 1000, 120);
  assert.match(line(), /^M0,[\d.]+L1000,/);
  await snapshot("recording", 1000, 1000, 135, 250);
  assert.ok(trace().querySelector("line"));
  assert.equal(trace().getAttribute("viewBox"), "0 0 1000 100");
  const beforePause = trace().innerHTML;
  await button("Pause ride");
  await snapshot("paused", 2000, 2000, 350);
  await click('[role="tab"][title="Settings"]');
  now += 3_600_000;
  await snapshot("paused", 2000, 3_602_000, 500, 700);
  await click('[role="tab"][title="Ride"]');
  assert.equal(trace().innerHTML, beforePause);
  assert.equal(trace().getAttribute("viewBox"), "0 0 1000 100");

  await button("Resume ride");
  await snapshot("recording", 2000, 3_602_000, 140);
  await snapshot("recording", 3000, 3_603_000, 160);
  assert.match(line(), /^M0,[\d.]+L1000,[\d.]+M2000,[\d.]+L3000,/);
  await snapshot("recording", 10_000, 3_610_000, 170);
  assert.match(line(), /M10000,[\d.]+$/);

  await click('[aria-label="Edit start page"]');
  const toggle = () => act(() => [...container.querySelectorAll("label")]
    .find(label => label.textContent === "Show Live metrics").querySelector("input").click());
  await toggle();
  await click('[aria-label="Done editing start page"]');
  assert.equal(container.querySelector(".power-trace"), null);
  await snapshot("recording", 11000, 3_611_000, 180);
  await click('[aria-label="Edit start page"]');
  await toggle();
  await click('[aria-label="Done editing start page"]');
  assert.match(line(), /^M0,.*M10000,[\d.]+L11000,/);
  const finished = trace().outerHTML;
  const confirmAction = label => act(() => [...document.querySelectorAll('[role="dialog"] button')]
    .find(button => button.textContent === label).click());
  await button("Finish & save");
  assert.ok(!commands.includes("finish_recording"));
  assert.equal(document.activeElement?.textContent, "Keep riding");
  await confirmAction("Keep riding");
  assert.ok(!commands.includes("finish_recording"));
  await button("Finish & save");
  await confirmAction("Save ride");
  assert.equal(commands.filter(command => command === "finish_recording").length, 1);
  const stopped = { name: "Threshold", state: { kind: "stopped" }, ordinal: null, interval: null };
  await snapshot("finishing", 12000, 3_612_000, 700, null, stopped);
  assert.match(container.textContent, /Workout stopped\. Use the recording controls/);
  await snapshot("completed", 12000, 3_612_000, 800, null, stopped);
  assert.doesNotMatch(container.textContent, /Workout stopped\. Use the recording controls/);
  assert.equal(trace().outerHTML, finished);
  assert.equal(container.querySelector(".recording-panel strong").textContent, "00:00:00");
  const saved = container.querySelector('[aria-label="Ride saved"]');
  assert.match(saved.textContent, /00:00:12 active/);
  assert.ok(saved.closest(".ride-canvas"));
  await click('[aria-label="Edit start page"]');
  const position = [...container.querySelectorAll("select")].find(select => select.labels[0]?.textContent.includes("Workout position"));
  await act(() => { position.value = "rightColumn"; position.dispatchEvent(new window.Event("change", { bubbles: true })); });
  await click('[aria-label="Done editing start page"]');
  assert.equal(placement, "rightColumn");
  assert.ok(container.querySelector('aside [aria-label="Ride saved"]'));
  historyRequests.length = 0;
  await act(() => container.querySelector('aside [aria-label="Ride saved"] button').click());
  assert.equal(container.querySelector(".split").dataset.view, "history");
  assert.deepEqual(historyRequests, [activityId]);
  await click('[role="tab"][title="Ride"]');
  await button("Start ride");
  await snapshot("recording", 0, 0, 0);
  assert.equal(trace(), null);
  await snapshot("recording", 1000, 1000, 120);
  assert.match(line(), /^M0,100.0L1000,[\d.]+$/);
  assert.deepEqual(commands, ["start_recording", "pause_recording", "resume_recording", "finish_recording", "start_recording"]);
});

test("compact workout controls use the existing action paths and the ride panel still pauses and resumes", async t => {
  let channel;
  const commands = [];
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (["pause_recording", "resume_recording", "workout_action"].includes(command)) commands.push({ command, args });
    if (["athlete_settings", "strava_status", "plugin:updater|check"].includes(command)) return null;
    return [];
  });
  await mountTraining(t);
  const publish = (recordingState, workoutState) => act(() => channel.onmessage({
    connection: "disconnected", sensors: [],
    recording: { state: recordingState, storage: "healthy", activityId: "ride", activeMs: "1000", elapsedMs: "1000",
      metrics: [], wheelSettings: [], suspendObservationAvailable: true, pendingFragments: 0, pendingEvents: 0, persistedThroughMs: "0" },
    workout: { canFinishRamp: false, activityId: "ride", executionId: "run", revision: "18446744073709551615", name: "Intervals",
      mode: "erg", state: workoutState, ordinal: 0, totalIntervals: 2, activeMs: "1000", stepElapsedMs: "1000",
      interval: { name: "Work", ending: { kind: "time", milliseconds: "60000" }, target: { kind: "open" } }, overrideWatts: null },
  }));
  const button = label => [...container.querySelectorAll("button")].find(button => (button.ariaLabel ?? button.textContent) === label);

  await publish("recording", { kind: "running" });
  const workoutActions = container.querySelector(".phone-workout > div:last-child");
  assert.deepEqual([...workoutActions.querySelectorAll("button")].map(button => button.ariaLabel ?? button.textContent), ["Next interval", "Stop workout"]);
  assert.equal([...container.querySelectorAll("button")].filter(button => button.textContent === "Next interval").length, 1);
  assert.equal(button("Pause workout"), undefined);
  assert.equal(button("Resume workout"), undefined);
  await act(() => button("Next interval").click());
  assert.deepEqual(commands.splice(0), [
    { command: "workout_action", args: { command: { kind: "next", execution_id: "run", revision: "18446744073709551615" } } },
  ]);
  const stop = button("Stop workout");
  const dialog = () => document.querySelector('[role="alertdialog"]');
  const dialogButton = label => [...dialog().querySelectorAll("button")].find(button => button.textContent === label);
  await act(() => stop.click());
  assert.match(dialog().textContent, /Stop workout\?/);
  assert.ok(dialog().textContent.includes("The workout ends. Your ride keeps recording until you finish and save it."));
  await act(() => dialogButton("Cancel").click());
  assert.equal(dialog(), null);
  await act(() => stop.click());
  assert.deepEqual(commands, []);
  await act(() => dialogButton("Stop workout").click());
  assert.equal(dialog(), null);
  assert.deepEqual(commands.splice(0), [
    { command: "workout_action", args: { command: { kind: "stop" } } },
  ]);
  await act(() => button("Pause ride").click());
  assert.deepEqual(commands.splice(0), [{ command: "pause_recording", args: {} }]);

  await publish("paused", { kind: "paused", reason: "Resume the ride to continue the workout.", requiresResume: false });
  await act(() => button("Resume ride").click());
  assert.deepEqual(commands.splice(0), [{ command: "resume_recording", args: {} }]);

  await publish("recording", { kind: "paused", reason: "Paused by you.", requiresResume: true });
  assert.ok(button("Pause ride"));
  assert.equal(button("Next interval"), undefined);
  assert.match(container.querySelector(".phone-workout").textContent, /Paused by you/);
  await act(() => button("Resume workout").click());
  assert.deepEqual(commands.splice(0), [
    { command: "workout_action", args: { command: { kind: "resume", execution_id: "run", revision: "18446744073709551615" } } },
  ]);
});

test("phone power uses trainer state while History is open", async t => {
  let channel, phoneHandler;
  const applied = [], replies = [];
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "plugin:event|listen") {
      if (args.event === "phone-command") phoneHandler = args.handler;
      return args.handler;
    }
    if (command === "apply_phone_command") applied.push(args);
    if (command === "phone_result") replies.push(args);
    if (["athlete_settings", "strava_status", "plugin:updater|check"].includes(command)) return null;
    return [];
  });
  await mountTraining(t);
  const trainer = { generation: "1", editRevision: "3", ready: true, owned: true,
    powerRange: { minimumWatts: 50, maximumWatts: 600, incrementWatts: 1 },
    acknowledged: { kind: "power", watts: 155 }, nudgeBaseWatts: 155 };
  const publish = trainerControl => act(() => channel.onmessage({
    connection: "connected", sensors: [], trainerControl, workout: null,
    recording: { state: "idle", storage: "healthy", activeMs: "0", metrics: [], wheelSettings: [] },
  }));
  await publish(trainer);
  const history = container.querySelector('[role="tab"][title="History"]');
  await act(() => history.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true, button: 0 })));
  assert.equal(history.getAttribute("aria-selected"), "true");
  assert.equal(container.querySelector('[aria-label="Raise target by 5 W"]'), null);

  const send = id => act(() => window.__TAURI_INTERNALS__.runCallback(phoneHandler, {
    payload: { id, command: { kind: "power", delta: 5, seenTarget: 155 } },
  }));
  await send("1-1");
  await publish({ ...trainer, owned: false });
  await send("1-2");
  assert.deepEqual(applied, [{ id: "1-1", generation: "1", editRevision: "3" }]);
  assert.deepEqual(replies, [
    { id: "1-1", result: { kind: "ok" } },
    { id: "1-2", result: { kind: "refused", reason: "Power adjustment unavailable. Connect a controllable trainer and set an ERG target first." } },
  ]);
});

test("trainer ownership opens the rail until the rider chooses a section", async t => {
  let channel;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "athlete_settings") return null;
    return [];
  });
  await mountTraining(t);
  const snapshot = (state, owned) => act(() => channel.onmessage({ connection: "connected", sensors: [],
    trainerControl: { owned, generation: "1" }, workout: null,
    recording: { state, storage: "healthy", activeMs: "0", metrics: [], wheelSettings: [], suspendObservationAvailable: true } }));
  const trainer = () => container.querySelector("aside h2 button");
  await snapshot("idle", false);
  assert.equal(trainer().ariaExpanded, "false");
  await snapshot("idle", true);
  assert.equal(trainer().ariaExpanded, "true");
  await act(() => trainer().click());
  await snapshot("idle", true);
  assert.equal(trainer().ariaExpanded, "false");
  await snapshot("recording", true);
  assert.equal(trainer().ariaExpanded, "true");
});

test("Equipment stays open while connecting a trainer and a sensor", async t => {
  let channel;
  const connections = [];
  const trainer = { id: "trainer", name: "Test trainer", advertisedProtocols: ["ftms"] };
  const strap = { id: "strap", name: "Test strap", advertisedProtocols: ["heart_rate"] };
  t.after(() => localStorage.removeItem("remembered-equipment"));
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "athlete_settings") return null;
    if (command === "scan_devices") return [trainer, strap];
    if (command === "connect_device" || command === "connect_sensor") connections.push(args.deviceId);
    return [];
  });
  await mountTraining(t);
  const snapshot = (connection, owned = false, sensors = []) => act(() => channel.onmessage({
    connection, device: connection === "connected" ? trainer : null, sensors, workout: null,
    trainerControl: { owned, generation: "1" },
    recording: { state: "idle", storage: "healthy", activeMs: "0", metrics: [], wheelSettings: [] },
  }));
  const equipment = () => [...container.querySelectorAll("aside h2 button")].find(button => button.textContent.startsWith("Equipment"));
  const click = label => act(() => [...container.querySelectorAll("button")].find(button => button.textContent === label).click());
  await snapshot("disconnected");
  assert.equal(equipment().ariaExpanded, "true");
  await click("Scan Bluetooth");
  await click("Connect trainer");
  assert.deepEqual(connections, ["trainer"]);
  await snapshot("connected");
  assert.equal(equipment().ariaExpanded, "true", "Equipment stays open after the trainer connects");
  await snapshot("connected", true);
  assert.equal(equipment().ariaExpanded, "true", "Equipment stays open after control is acquired");
  await click("Connect sensor");
  assert.deepEqual(connections, ["trainer", "strap"]);
  await snapshot("connected", true, [{ deviceId: strap.id, device: strap, connected: true, protocols: ["heart_rate"] }]);
  assert.equal(equipment().ariaExpanded, "true", "Equipment stays open after the sensor connects");
});

test("an interrupted ride keeps Update hidden until its last changes are saved", async t => {
  let channel;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "plugin:updater|check") return { rid: 1, version: "0.2.0" };
    if (command === "athlete_settings" || command === "strava_status") return null;
    return [];
  });
  await mountTraining(t);
  const snapshot = (pendingEvents, workout = null) => act(() => channel.onmessage({
    sensors: [], connection: "disconnected", workout,
    recording: { state: "interrupted", activityId: "ride", activeMs: "0", wheelSettings: [], pendingEvents, metrics: [], storage: "failed" },
  }));
  await snapshot(1);
  assert.doesNotMatch(container.textContent, /0\.2\.0 is available/);
  for (const state of [{ kind: "running" }, { kind: "paused", reason: "user" }]) {
    await snapshot(0, { executionId: "workout", activityId: "ride", recordingStartActiveMs: "0",
      rampTest: false, canFinishRamp: false, plannedDurationMs: "60000", revision: "1", name: "Test ride", state, mode: "guidance",
      ordinal: null, totalIntervals: 1, activeMs: "0", stepElapsedMs: "0", distanceMm: "0",
      calculatedDistance: false, overrideWatts: null, interval: null });
    assert.doesNotMatch(container.textContent, /0\.2\.0 is available/);
  }
  await snapshot(0);
  assert.match(container.textContent, /0\.2\.0 is available/);
});

test("retrying Start ride keeps the updater blocked until the ride has been saved", async t => {
  const started = Promise.withResolvers();
  const locked = "Ride didn’t start. Close any other open copy of Spinbert, then try Start ride again.";
  let channel, activityId;
  let attempts = 0;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "start_recording") {
      if (++attempts === 1) throw Error(locked);
      activityId = args.activityId;
      return started.promise;
    }
    if (command === "plugin:updater|check") return { rid: 1, version: "0.2.0" };
    if (command === "athlete_settings" || command === "strava_status") return null;
    return [];
  });
  await mountTraining(t);
  const snapshot = (state, storage) => act(() => channel.onmessage({
    sensors: [], connection: "disconnected", workout: null,
    recording: { state, storage, activityId: state === "idle" ? null : activityId,
      activeMs: "0", elapsedMs: "0", persistedThroughMs: "0", wheelSettings: [], metrics: [],
      pendingFragments: 0, pendingEvents: 0, suspendObservationAvailable: true },
  }));
  const button = label => [...container.querySelectorAll("button")].find(node => node.textContent === label);
  await snapshot("idle", "unavailable");
  await act(() => button("Start ride").click());
  assert.ok([...container.querySelectorAll('[role="alert"]')].some(node => node.textContent === locked));
  await act(() => container.querySelector('[aria-label="Dismiss error"]').click());
  assert.ok(!container.textContent.includes(locked));
  await act(() => button("Start ride").click());
  assert.equal(button("Start ride").disabled, true);
  assert.equal(button("Update"), undefined);
  await act(() => started.resolve({ activityId }));
  assert.equal(button("Start ride").disabled, true);
  assert.equal(button("Update"), undefined);
  for (const [state, action] of [["recording", "Pause ride"], ["paused", "Resume ride"]]) {
    await snapshot(state, "healthy");
    assert.equal(button(action).disabled, false);
    assert.equal(button("Update"), undefined);
  }
  await snapshot("completed", "healthy");
  assert.equal(button("Start ride").disabled, false);
  assert.equal(button("Update").disabled, false);
  assert.equal(attempts, 2);
});

test("phone landscape uses one ride pill with a resume-first pause menu", async t => {
  let channel, remoteInput;
  let now = Date.now();
  t.mock.method(Date, "now", () => now);
  t.mock.method(document, "hasFocus", () => true);
  localStorage.setItem("remembered-remote", '["ble-0123456789abcdef","ble-fedcba9876543210"]');
  t.after(() => localStorage.removeItem("remembered-remote"));
  const commands = [];
  const paused = Promise.withResolvers();
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "connect_remote") remoteInput = args.onInput;
    if (command === "pause_recording") { commands.push(command); return paused.promise; }
    if (["resume_recording", "finish_recording", "discard_recording"].includes(command)) commands.push(command);
    if (command === "workout_action") commands.push(args.command);
    if (command === "athlete_settings" || command === "plugin:updater|check") return null;
    return [];
  });
  phoneLandscape = true;
  await mountTraining(t);
  const workout = { name: "Ramp test", rampTest: true, canFinishRamp: false, ordinal: 0, totalIntervals: 3,
    state: { kind: "running" }, activityId: "ride", executionId: "test", revision: "7",
    activeMs: "0", interval: null, overrideWatts: null };
  const snapshot = (state, workout = null, extra = {}) => act(() => channel.onmessage({
    connection: "disconnected", sensors: [], workout,
    recording: { state, storage: "healthy", activeMs: "0", metrics: [], wheelSettings: [],
      suspendObservationAvailable: true, ...extra },
  }));
  const rideButtons = () => [...container.querySelectorAll(".recording-actions button")];
  const menu = () => document.querySelector('[role="dialog"][aria-label="Ride actions"]');
  const menuButtons = () => [...menu().querySelectorAll("button")];
  const labels = buttons => buttons.map(button => button.textContent.trim());
  const click = button => act(() => button.click());
  const shortcut = button => act(() => remoteInput.onmessage({ kind: "button", button, receivedAtMs: String(++now) }));

  await snapshot("idle");
  assert.deepEqual(labels(rideButtons()), ["Start ride"]);
  await snapshot("recording", { ...workout, rampTest: false });
  assert.equal(rideButtons().length, 1);
  await click(container.querySelector('[aria-label="Edit start page"]'));
  assert.equal(rideButtons().length, 0);
  assert.equal(menu(), null);
  assert.deepEqual(commands, []);
  await click(container.querySelector('[aria-label="Done editing start page"]'));
  const [pill] = rideButtons();
  assert.ok(pill.closest(".ride-landscape-header"));
  assert.equal(pill.ariaLabel, "Pause ride");
  await click(pill);
  assert.deepEqual(commands, ["pause_recording"]);
  assert.deepEqual(labels(menuButtons()), ["Resume", "Finish & save"]);
  assert.equal(document.activeElement, menuButtons()[0]);
  assert.equal(menuButtons()[1].disabled, false);
  await click(menuButtons()[0]);
  assert.ok(menu());
  assert.deepEqual(commands, ["pause_recording"]);

  await snapshot("paused");
  assert.deepEqual(labels(rideButtons()), ["Paused"]);
  assert.equal(document.activeElement, menuButtons()[0]);
  assert.equal(menuButtons()[0].ariaDisabled, "true");
  await act(() => paused.resolve());
  await click(menuButtons()[0]);
  assert.equal(menu(), null);
  assert.deepEqual(commands, ["pause_recording", "resume_recording"]);

  await snapshot("recording", workout);
  assert.equal(rideButtons().length, 1);
  await snapshot("paused", { ...workout, ordinal: 1, canFinishRamp: true, state: { kind: "paused", reason: "user" } }, { pauseReason: "system_sleep" });
  await click(rideButtons()[0]);
  assert.deepEqual(labels(menuButtons()), ["Resume", "Finish & save"]);
  const finishRamp = [...container.querySelectorAll("button")].filter(button => button.textContent === "Finish ramp and cool down");
  assert.equal(finishRamp.length, 1);
  assert.ok(finishRamp[0].closest(".phone-workout"));
  const outside = () => document.body.dispatchEvent(new window.Event("pointerdown", { bubbles: true }));
  // Radix registers the outside pointer listener on the next tick.
  await act(() => setTimeout(0));
  await act(outside);
  assert.equal(menu(), null);
  assert.deepEqual(labels(rideButtons()), ["Paused"]);
  assert.deepEqual(commands, ["pause_recording", "resume_recording"]);
  await click(finishRamp[0]);
  assert.deepEqual(commands.at(-1), { kind: "next", execution_id: "test", revision: "7" });
  await click(rideButtons()[0]);
  await click(menuButtons()[1]);
  assert.equal(menu(), null);
  assert.equal(commands.at(-1), "finish_recording");

  await snapshot("paused", null, { activityId: "short-ride", confirmShortRide: true });
  await click(rideButtons()[0]);
  for (const element of [menu(), ...menuButtons()]) {
    element.getClientRects = () => [new window.DOMRect(0, 0, 100, 20)];
  }
  menuButtons()[1].focus();
  const beforeRemoteFinish = commands.slice();
  await shortcut("a");
  assert.ok(menu());
  assert.equal(document.querySelector('[role="dialog"][aria-label="Save this short ride?"]'), null);
  await act(() => remoteInput.onmessage({ kind: "side_input", side: "left" }));
  await shortcut("a");
  const shortRide = document.querySelector('[role="dialog"][aria-label="Save this short ride?"]');
  assert.ok(shortRide);
  assert.equal(menu(), null);
  assert.deepEqual(labels([...shortRide.querySelectorAll("button")]), ["Save ride", "Discard ride"]);
  assert.equal(document.activeElement?.textContent, "Save ride");
  assert.deepEqual(commands, beforeRemoteFinish);
  shortRide.getClientRects = () => [new window.DOMRect(0, 0, 100, 20)];
  await shortcut("b");
  assert.equal(shortRide.isConnected, false);
  assert.deepEqual(labels(rideButtons()), ["Paused"]);
  assert.deepEqual(commands, beforeRemoteFinish);

  await click(rideButtons()[0]);
  await click(menuButtons()[1]);
  const shortRideFromMenu = document.querySelector('[role="dialog"][aria-label="Save this short ride?"]');
  assert.ok(shortRideFromMenu);
  await act(() => setTimeout(0));
  await act(outside);
  assert.equal(shortRideFromMenu.isConnected, false);
  assert.deepEqual(labels(rideButtons()), ["Paused"]);
  assert.deepEqual(commands, beforeRemoteFinish);

  const recoveringWorkout = { ...workout, state: { kind: "paused", reason: "Paused by you.", requiresResume: true } };
  await snapshot("recording", recoveringWorkout);
  await click(container.querySelector('[aria-label="Edit start page"]'));
  await shortcut("y");
  assert.equal(commands.at(-1), "pause_recording");
  assert.equal(menu(), null);
  await snapshot("paused");
  await shortcut("y");
  assert.equal(commands.at(-1), "resume_recording");
  assert.equal(menu(), null);
  await click(container.querySelector('[aria-label="Done editing start page"]'));
  await snapshot("paused", workout);
  await shortcut("z");
  assert.deepEqual(commands.at(-1), { kind: "next", execution_id: "test", revision: "7" });
  assert.equal(menu(), null);

  await snapshot("finishing");
  assert.deepEqual(labels(rideButtons()), ["Retry save"]);
  await snapshot("interrupted", null, { pendingEvents: 1 });
  assert.deepEqual(labels(rideButtons()), ["Retry interrupted save"]);

  for (const portrait of [true, false]) {
    await act(() => {
      phoneLandscape = false;
      phonePortrait = portrait;
      mediaChanges.dispatchEvent(new window.Event("change"));
    });
    await snapshot("recording", workout);
    assert.equal(container.querySelector(".ride-landscape-header"), null);
    assert.deepEqual(rideButtons().map(button => button.ariaLabel), ["Pause ride", "Finish & save"]);
    const commandsBeforeEdit = commands.slice();
    await click(container.querySelector('[aria-label="Edit start page"]'));
    assert.equal(rideButtons().length, 0);
    await click(container.querySelector('[aria-label="Done editing start page"]'));
    assert.deepEqual(rideButtons().map(button => button.ariaLabel), ["Pause ride", "Finish & save"]);
    assert.deepEqual(commands, commandsBeforeEdit);
    await click(rideButtons()[1]);
    const confirmation = document.querySelector('[role="dialog"][aria-label="Finish and save this ride?"]');
    assert.ok(confirmation);
    assert.equal(document.activeElement?.textContent, "Keep riding");
    await click(confirmation.querySelector("button"));
    await snapshot("paused", workout);
    assert.deepEqual(rideButtons().map(button => button.ariaLabel), ["Resume ride", "Finish & save"]);
  }
});

test("finishing a short ride can save, discard, or dismiss the finish popover", async t => {
  let channel;
  const commands = [];
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "finish_recording" || command === "discard_recording") commands.push([command, args]);
    if (command === "athlete_settings" || command === "plugin:updater|check") return null;
    return [];
  });
  phonePortrait = true;
  await mountTraining(t);
  const snapshot = (activityId, activeMs, confirmShortRide) => act(() => channel.onmessage({
    connection: "disconnected", sensors: [], workout: null,
    recording: { activityId, state: "recording", storage: "healthy", activeMs, confirmShortRide,
      metrics: [], wheelSettings: [], suspendObservationAvailable: true },
  }));
  const click = button => act(() => button.click());
  const finish = () => click(container.querySelector('[aria-label="Finish & save"]'));
  const confirmation = () => document.querySelector('[role="dialog"][aria-label="Save this short ride?"]');
  const choose = label => click([...confirmation().querySelectorAll("button")].find(button => button.textContent === label));

  await snapshot("keep", "299999", true);
  await finish();
  assert.equal(confirmation().querySelector("p + p").textContent, "This ride is shorter than 5 minutes.");
  assert.deepEqual([...confirmation().querySelectorAll("button")].map(button => button.textContent), ["Save ride", "Discard ride"]);
  assert.equal(document.activeElement?.textContent, "Save ride");
  await act(() => setTimeout(0));
  await act(() => document.body.dispatchEvent(new window.Event("pointerdown", { bubbles: true })));
  assert.equal(confirmation(), null);
  assert.ok(container.querySelector('[aria-label="Pause ride"]'));
  assert.deepEqual(commands, []);

  await finish();
  assert.ok(confirmation());
  await act(() => document.activeElement.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
  assert.equal(confirmation(), null);
  assert.ok(container.querySelector('[aria-label="Pause ride"]'));
  assert.deepEqual(commands, []);

  await snapshot("discard", "299999", true);
  await finish();
  await snapshot("discard", "300000", false);
  await choose("Discard ride");
  assert.deepEqual(commands, [["discard_recording", { activityId: "discard" }]]);

  await snapshot("save", "299999", true);
  await finish();
  await choose("Save ride");
  assert.deepEqual(commands, [["discard_recording", { activityId: "discard" }], ["finish_recording", {}]]);

  await snapshot("long", "300000", false);
  await finish();
  assert.equal(confirmation(), null);
  assert.ok(document.querySelector('[role="dialog"][aria-label="Finish and save this ride?"]'));
  assert.equal(document.activeElement?.textContent, "Keep riding");
});

test("phone landscape remote navigation can enter and activate the header recording card", async t => {
  const { createRemoteNavigation } = await server.ssrLoadModule("/src/lib/remoteNavigation.ts");
  let channel;
  const starts = [];
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "start_recording") { starts.push(args.activityId); return { activityId: args.activityId }; }
    if (command === "athlete_settings") return null;
    return [];
  });
  phoneLandscape = true;
  await mountTraining(t);
  await act(() => channel.onmessage({ connection: "disconnected", sensors: [], workout: null,
    recording: { state: "idle", storage: "healthy", metrics: [], wheelSettings: [], suspendObservationAvailable: true } }));
  const recording = container.querySelector(".ride-landscape-header .recording-panel");
  const power = container.querySelector(".metric-hero");
  const start = recording.querySelector("button");
  // JSDOM supplies the DOM and focus behavior. Only layout geometry needs a fixture.
  const hidden = container.querySelector(".metric-tile");
  hidden.hidden = true;
  for (const [element, top] of [[power.closest('[role="tabpanel"]'), 100], [power, 100], [hidden, 90], [recording, 0], [start, 0]]) {
    const rect = new window.DOMRect(0, top, 100, 20);
    element.getClientRects = () => [rect];
    element.getBoundingClientRect = () => rect;
    element.scrollIntoView = () => {};
  }
  const nav = createRemoteNavigation(() => {}, () => {});
  nav.move("down");
  assert.ok(document.activeElement === power, "Expected focus on power");
  nav.move("up");
  assert.ok(document.activeElement === recording, "Expected focus on recording");
  nav.confirm();
  assert.ok(document.activeElement === start, "Expected focus on start");
  nav.move("right");
  assert.ok(document.activeElement === start, "Expected focus on start");
  assert.equal(starts.length, 0);
  await act(() => nav.confirm());
  assert.equal(starts.length, 1);
  nav.back();
  assert.ok(document.activeElement === recording, "Expected focus on recording");
  assert.equal(container.querySelector('[aria-label="Sections"]').getAttribute("aria-orientation"), "vertical");
  await act(() => container.querySelector('[role="tab"][title="Workouts"]').click());
  assert.ok(container.querySelector(".phone-ride-status .desktop-readout"));
  assert.ok(container.querySelector(".phone-ride-status .recording-timer"));
  assert.equal(container.querySelector(".ride-readout"), null);
  await act(() => container.querySelector('.desktop-readout[title="Return to Ride"]').click());
  assert.equal(container.querySelector(".split").dataset.view, "ride");
});

test("training owns the theme and system bars across a layout change after a failed save", async t => {
  localStorage.setItem("appearance-theme", "studio");
  t.mock.method(window.Storage.prototype, "setItem", () => { throw Error("Storage denied"); });
  window.spinbertSystemBars = { postMessage() {}, onmessage: null };
  mockIPC(() => null);
  phoneLandscape = true;
  let initialTheme;
  function App() {
    useLayoutEffect(() => { initialTheme = document.documentElement.dataset.theme; }, []);
    return createElement(TrainingScreen);
  }
  await mountTraining(t, App);
  t.after(() => {
    const listener = window.spinbertSystemBars.onmessage;
    delete window.spinbertSystemBars;
    localStorage.removeItem("appearance-theme");
    assert.equal(listener, null);
  });
  assert.equal(initialTheme, "studio");
  assert.equal(container.querySelector('[aria-label="Color theme"]'), null);
  assert.equal(typeof window.spinbertSystemBars.onmessage, "function");
  await act(() => container.querySelector('[role="tab"][title="Settings"]').click());
  await act(() => [...container.querySelectorAll(".settings-link")].find(link => link.textContent === "Appearance").click());
  await act(() => container.querySelector('[role="radio"][aria-label^="Coral"]').click());
  assert.equal(document.documentElement.dataset.theme, "coral");
  assert.match(container.textContent, /Local appearance storage is unavailable/);
  const listener = window.spinbertSystemBars.onmessage;

  await act(() => { phoneLandscape = false; mediaChanges.dispatchEvent(new window.Event("change")); });
  assert.equal(container.querySelector('[aria-label="Color theme"]'), null);
  assert.equal(document.documentElement.dataset.theme, "coral");
  assert.equal(window.spinbertSystemBars.onmessage, listener);
  listener({ data: "1px 2px 3px 4px" });
  assert.equal(document.documentElement.style.getPropertyValue("--safe-bottom"), "3px");
  await act(() => [...container.querySelectorAll('[role="tab"]')].find(tab => tab.textContent === "Appearance").focus());
  assert.match(container.querySelector('[role="radio"][aria-checked="true"]').ariaLabel, /^Coral/);
  assert.match(container.textContent, /Local appearance storage is unavailable/);
});

test("saved ride export defaults to FIT and sends the selected format", async t => {
  const { ActivityExportButton } = await server.ssrLoadModule("/src/components/activities/ActivityExportButton.tsx");
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); });
  const calls = [];
  mockIPC((command, args) => {
    assert.equal(command, "export_activity");
    calls.push(args);
    return args.format === "fit"
      ? { kind: "cancelled" }
      : { kind: "saved", filename: `activity.${args.format}`, warnings: [] };
  });
  await act(() => root.render(createElement(ActivityExportButton, { activityId: "ride" })));
  const select = container.querySelector("select");
  const button = container.querySelector("button");
  assert.equal(select.value, "fit");
  assert.equal(button.textContent, "Export as FIT");
  await act(() => button.click());
  assert.equal(container.querySelector('[role="status"]').textContent, "Export cancelled.");
  for (const format of ["tcx", "csv"]) {
    await act(() => {
      select.value = format;
      select.dispatchEvent(new window.Event("change", { bubbles: true }));
    });
    assert.equal(button.textContent, `Export as ${format.toUpperCase()}`);
    await act(() => button.click());
    assert.equal(container.querySelector('[role="status"]').textContent, `Saved activity.${format}`);
  }
  assert.deepEqual(calls, ["fit", "tcx", "csv"].map(format => ({ activityId: "ride", format })));
});
