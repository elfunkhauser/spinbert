import { after, test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "vite";
import { act, createElement, StrictMode } from "react";
import { JSDOM } from "jsdom";
import { mockIPC } from "@tauri-apps/api/mocks";
import { createRemoteNavigation } from "../src/lib/remoteNavigation.ts";

const server = await createServer({ server: { middlewareMode: true, hmr: false, ws: false }, appType: "custom" });
after(() => server.close());
const { readRememberedRemote, readRemoteSettings, remoteBinding, defaultRemoteBindings, rememberedRemoteKey, remoteStorageKey } =
  await server.ssrLoadModule("/src/lib/remotePreferences.ts");

async function mount(t, html = "<main></main>") {
  const { window } = new JSDOM(html, { url: "http://localhost" });
  Object.assign(globalThis, { window, document: window.document, localStorage: window.localStorage, IS_REACT_ACT_ENVIRONMENT: true });
  const { createRoot } = await import("react-dom/client");
  const container = document.querySelector("main");
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); window.close(); });
  return { window, container, root };
}

test("remote button handling", async t => {
  const { decideRemoteButton } = await server.ssrLoadModule("/src/hooks/useRemoteControls.ts");
  const state = {
    now: 2000, inputNotBefore: 1000, contextChangedAt: 1000, focused: true,
    modalVisible: () => false, shortcut: "power_up",
  };
  const decide = (changes = {}, receivedAtMs = "1900") =>
    decideRemoteButton(receivedAtMs, { ...state, ...changes });

  await t.test("ignores a press older than 500 ms", () => {
    assert.deepEqual(decide({}, "1499"), { kind: "ignore" });
    assert.deepEqual(decide({}, "1500"), { kind: "shortcut", shortcut: "power_up" });
  });
  await t.test("ignores a press from before a view or interval change", () => {
    assert.deepEqual(decide({ inputNotBefore: 1950 }), { kind: "ignore" });
    assert.deepEqual(decide({ contextChangedAt: 1950 }), { kind: "ignore" });
    assert.deepEqual(decide({ contextChangedAt: 1950, shortcut: undefined }), { kind: "navigate" });
  });
  await t.test("ignores a press while the window lacks focus", () => {
    assert.deepEqual(decide({ focused: false }), { kind: "ignore" });
  });
  await t.test("ignores a shortcut while a modal is visible", () => {
    assert.deepEqual(decide({ shortcut: "show_ride" }), { kind: "shortcut", shortcut: "show_ride" });
    assert.deepEqual(decide({ modalVisible: () => true }), { kind: "ignore" });
    assert.deepEqual(decide({ modalVisible: () => true, shortcut: undefined }), { kind: "navigate" });
  });
});

test("remote preferences accept only the supported version and actions", () => {
  const values = new Map();
  globalThis.localStorage = { getItem: key => values.get(key) ?? null };
  assert.deepEqual(readRemoteSettings(), { bindings: defaultRemoteBindings, persistenceError: false });
  values.set(remoteStorageKey, JSON.stringify({ version: 1, ...defaultRemoteBindings, y: "show_ride" }));
  assert.equal(readRemoteSettings().bindings.y, "show_ride");
  for (const value of ['{"version":2}', '{"version":1,"plus":"delete_activity"}', 'null', '{']) {
    values.set(remoteStorageKey, value);
    assert.deepEqual(readRemoteSettings(), { bindings: defaultRemoteBindings, persistenceError: true });
  }
  globalThis.localStorage = { getItem() { throw Error("Storage denied"); } };
  assert.equal(readRemoteSettings().persistenceError, true);
});

test("right-only shortcuts ignore paired preferences and suppress all navigation", () => {
  const custom = { ...defaultRemoteBindings, plus: "show_ride", y: "none" };
  for (const [button, action] of Object.entries({
    plus: "power_up", b: "power_down", y: "pause_resume", z: "next_interval",
    a: "none", minus: "none", left: "none", up: "none", right: "none", down: "none",
  })) assert.equal(remoteBinding(button, custom, false), action);
  assert.equal(remoteBinding("plus", custom, true), "show_ride");
  assert.equal(remoteBinding("b", custom, true), undefined);
});

test("remembered remote accepts a stable right ID with an optional distinct left ID", () => {
  let stored = null;
  globalThis.localStorage = { getItem: key => key === rememberedRemoteKey ? stored : null };
  assert.equal(readRememberedRemote(), undefined);
  for (const value of ["{", '["left"]', '["left","left"]', '["device-1","right"]', '["left",null]']) {
    stored = value;
    assert.equal(readRememberedRemote(), undefined);
  }
  stored = '[null,"ble-fedcba9876543210"]';
  assert.deepEqual(readRememberedRemote(), [null, "ble-fedcba9876543210"]);
  stored = '["ble-0123456789abcdef","ble-fedcba9876543210"]';
  assert.deepEqual(readRememberedRemote(), ["ble-0123456789abcdef", "ble-fedcba9876543210"]);
});

test("the remembered remote reconnects once when ready and manual disconnect forgets it", async t => {
  const { window, container, root } = await mount(t);
  const { useRemoteControls } = await server.ssrLoadModule("/src/hooks/useRemoteControls.ts");
  const { RemoteSettings } = await server.ssrLoadModule("/src/components/settings/RemoteSettings.tsx");
  const saved = ["ble-0123456789abcdef", "ble-fedcba9876543210"];
  const replacement = ["ble-0000000000000000", "ble-1111111111111111"];
  const attempts = [];
  let connectionError;
  let disconnectError;
  let sendInput;
  localStorage.setItem(rememberedRemoteKey, JSON.stringify(saved));
  mockIPC((command, args) => {
    if (command === "disconnect_remote" && disconnectError) throw new Error(disconnectError);
    if (command !== "connect_remote") return;
    attempts.push(args.deviceIds);
    if (connectionError) throw new Error(connectionError);
    let index = 0;
    sendInput = message => window.__TAURI_INTERNALS__.runCallback(args.onInput.id, { index: index++, message });
    sendInput({ kind: "side_connected", side: "right" });
    sendInput({ kind: "side_connected", side: "left" });
    sendInput({ kind: "ready", deviceIds: args.deviceIds ?? replacement });
  });

  function Controls({ session }) {
    return createElement(RemoteSettings, { remote: useRemoteControls(session, "ride", () => {}) });
  }
  const render = (session, key = "first") => act(() => root.render(createElement(StrictMode, null, createElement(Controls, { key, session }))));
  const ready = { ready: true, snapshot: {}, powerDisplay: { watts: null }, busy: null };
  const clickStatus = side => [...container.querySelectorAll('[role="status"] span[title]')]
    .find(element => element.firstChild.textContent === side).title;
  const press = label => act(() => [...container.querySelectorAll("button")].find(button => button.textContent === label).click());
  await render({ ...ready, ready: false });
  await render({ ...ready, snapshot: null });
  await render({ ...ready, busy: "Reconnecting equipment" });
  assert.deepEqual(attempts, []);
  await render(ready);
  await render({ ...ready, snapshot: { sequence: "2" } });
  assert.deepEqual(attempts, [saved]);
  assert.match(container.textContent, /Right controller only/);
  await act(() => sendInput({ kind: "side_input", side: "right" }));
  assert.equal(clickStatus("Left"), "Connected · Awaiting input");
  assert.match(clickStatus("Right"), /^Connected · Last input /);
  await act(() => sendInput({ kind: "side_input", side: "left" }));
  assert.match(container.textContent, /Ready\. Arrows/);
  await act(() => sendInput({ kind: "left_unavailable", disconnected: false }));
  assert.match(container.textContent, /Right controller only/);
  await act(() => sendInput({ kind: "side_input", side: "left" }));
  assert.match(container.textContent, /Ready\. Arrows/);
  await act(() => sendInput({ kind: "left_unavailable", disconnected: true }));
  assert.match(container.textContent, /Right controller only/);
  assert.equal(clickStatus("Left"), "Disconnected");
  await press("Disconnect remote");
  assert.equal(readRememberedRemote(), undefined);
  assert.deepEqual([clickStatus("Left"), clickStatus("Right")], ["Disconnected", "Disconnected"]);

  await press("Connect remote");
  assert.deepEqual(readRememberedRemote(), replacement);
  disconnectError = "Bluetooth unavailable";
  await press("Disconnect remote");
  await act(() => sendInput({ kind: "side_input", side: "left" }));
  assert.deepEqual([clickStatus("Left"), clickStatus("Right")], ["Disconnected", "Disconnected"]);
  disconnectError = undefined;
  connectionError = "Remembered controllers not found.";
  await render({ ...ready, ready: false }, "second");
  await render(ready, "second");
  await render({ ...ready, busy: "Scanning" }, "second");
  await render(ready, "second");
  assert.deepEqual(attempts, [saved, undefined, replacement]);
  assert.match(container.textContent, /Remembered controllers not found\./);
  assert.deepEqual(readRememberedRemote(), replacement);
});

class Element {
  constructor(name, x, y, parent = null, card = false) {
    this.name = name; this.textContent = name; this.parentElement = parent; this.isCard = card;
    this.rect = { left: x, top: y, width: 100, height: 40 }; this.children = [];
    this.dataset = {}; this.attributes = new Map(); this.isConnected = true; this.hidden = false; this.disabled = false; this.clicks = 0;
    if (parent) parent.children.push(this);
  }
  getClientRects() { return this.hidden || (this.parentElement && this.parentElement.getClientRects().length === 0) ? [] : [this.rect]; }
  getBoundingClientRect() { return this.rect; }
  matches(selector) {
    if (selector.includes(":disabled") && this.disabled) return true;
    return selector.includes("dialog") && this instanceof Dialog;
  }
  closest(selector) {
    if (selector === "dialog:modal") return this instanceof Dialog ? this : this.parentElement?.closest(selector) ?? null;
    if (selector !== ".card") return null;
    return this.isCard ? this : this.parentElement?.closest(selector) ?? null;
  }
  querySelectorAll(selector) {
    if (selector === ".card") return this.children.filter(child => child.isCard);
    return this.children.filter(child => !child.isCard);
  }
  querySelector() { return null; }
  getAttribute(name) { return name === "aria-label" ? this.name : this.attributes.get(name) ?? null; }
  hasAttribute(name) { return this.attributes.has(name); }
  removeAttribute(name) { this.attributes.delete(name); }
  focus() { document.activeElement = this; }
  scrollIntoView() {}
  click() { if (!this.disabled) ++this.clicks; }
  blur() { document.activeElement = null; }
  contains(element) { return element === this || this.children.some(child => child.contains(element)); }
}
class Select extends Element {}
class Input extends Element {}
class Textarea extends Element {}
class Dialog extends Element { close() { document.dialogs = []; this.hidden = true; } }
function fixture() {
  Object.assign(globalThis, { HTMLElement: Element, HTMLSelectElement: Select, HTMLInputElement: Input, HTMLTextAreaElement: Textarea, HTMLDialogElement: Dialog });
  const root = new Element("panel", 0, 0);
  globalThis.document = { activeElement: null, dialogs: [], querySelectorAll(selector) { return selector.includes("tabpanel") ? [root] : this.dialogs; }, querySelector() { return root; } };
  return root;
}

test("arrows browse cards, A enters before confirming, B leaves the controls", () => {
  const root = fixture();
  const left = new Element("Metrics", 0, 0, root, true);
  const right = new Element("Recording", 200, 0, root, true);
  const start = new Element("Start", 200, 0, right);
  const unavailable = new Element("Disabled", 200, 60, right); unavailable.disabled = true;
  const stop = new Element("Stop", 200, 120, right);
  const navigation = createRemoteNavigation(() => {}, () => {});
  navigation.move("right"); assert.equal(document.activeElement, left);
  navigation.move("right"); assert.equal(document.activeElement, right);
  navigation.confirm(); assert.equal(document.activeElement, start); assert.equal(start.clicks, 0);
  navigation.confirm(); assert.equal(start.clicks, 1);
  navigation.move("down"); assert.equal(document.activeElement, stop);
  navigation.confirm(); assert.equal(stop.clicks, 1); assert.equal(unavailable.clicks, 0);
  navigation.back(); assert.equal(document.activeElement, right); assert.equal(right.dataset.remoteCard, "selected");
  navigation.confirm(); assert.equal(document.activeElement, start); assert.equal(start.clicks, 1);
  navigation.clear(); assert.equal(right.dataset.remoteCard, undefined); assert.equal(start.dataset.remoteFocus, undefined);
});

test("hidden cards and disabled controls cannot receive confirmation", () => {
  const root = fixture();
  const hidden = new Element("Hidden", 0, 0, root, true); hidden.hidden = true;
  const card = new Element("Visible", 0, 60, root, true);
  const disabled = new Element("Disabled", 0, 60, card); disabled.disabled = true;
  const select = new Select("Choose", 0, 120, card);
  const choices = [];
  const navigation = createRemoteNavigation(() => {}, element => choices.push(element));
  navigation.move("down"); assert.equal(document.activeElement, card);
  navigation.confirm(); assert.equal(document.activeElement, select);
  navigation.confirm(); assert.deepEqual(choices, [select]); assert.equal(disabled.clicks, 0);
});

test("modal confirmation stays inside the modal and B closes it", () => {
  const root = fixture();
  const card = new Element("Ride", 0, 0, root, true);
  const background = new Element("Finish ride", 0, 0, card);
  const navigation = createRemoteNavigation(() => {}, () => {});
  navigation.move("down"); navigation.confirm();
  const dialog = new Dialog("Choice", 0, 0);
  const accept = new Element("Accept choice", 0, 0, dialog);
  document.dialogs = [dialog];
  navigation.confirm(); assert.equal(document.activeElement, accept); assert.equal(accept.clicks, 0);
  navigation.confirm(); assert.equal(accept.clicks, 1); assert.equal(background.clicks, 0);
  navigation.back(); assert.equal(document.dialogs.length, 0);
});

test("down moves within the focused modal even when its settings popover follows it in the DOM", () => {
  fixture();
  const choices = new Dialog("Right Plus shortcut", 0, 0);
  const plus = new Element("+5 W", 0, 0, choices);
  const minus = new Element("−5 W", 0, 60, choices);
  const settings = new Element("Remote settings", 0, 0);
  new Element("Disconnect remote", 0, 0, settings);
  document.dialogs = [choices, settings];
  plus.focus();
  createRemoteNavigation(() => {}, () => {}).move("down");
  assert.equal(document.activeElement, minus);
});

test("a hidden active subpanel cannot trap navigation away from the visible section", () => {
  const root = fixture();
  const hiddenPanel = new Element("Hidden trainer subpanel", 0, 0); hiddenPanel.hidden = true;
  const hiddenCard = new Element("Hidden card", 0, 0, hiddenPanel, true);
  new Element("Hidden action", 0, 0, hiddenCard);
  const settingsCard = new Element("Remote settings", 0, 0, root, true);
  document.querySelector = () => hiddenPanel;
  document.querySelectorAll = selector => selector.includes("tabpanel") ? [hiddenPanel, root] : [];
  const navigation = createRemoteNavigation(() => {}, () => {});
  navigation.move("down");
  assert.equal(document.activeElement, settingsCard);
});

test("phone dispatch bypasses focus and shares laptop refusals and actions", async t => {
  const { window, root } = await mount(t);
  const { useRemoteControls } = await server.ssrLoadModule("/src/hooks/useRemoteControls.ts");
  const { createSessionRunner } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const listeners = new Map(), replies = [];
  mockIPC((command, args) => {
    if (command === "plugin:event|listen") {
      assert.deepEqual(args.target, { kind: "AnyLabel", label: "main" });
      listeners.set(args.event, args.handler);
      return args.handler;
    }
    if (command === "phone_settings") return { enabled: false, connected: false, address: null, phone: null, qrSvg: null, error: null };
    if (command === "phone_result") replies.push(args);
  });
  const errors = [], calls = [];
  const run = createSessionRunner(() => {}, error => errors.push(error));
  const workout = { state: { kind: "running" }, executionId: "workout", revision: "3", ordinal: 2 };
  const trainerControl = { ready: true, owned: true, editRevision: "3", powerRange: {}, acknowledged: { kind: "power", watts: 155 } };
  const session = { ready: true, busy: null, powerDisplay: { watts: null }, snapshot: { recording: { state: "recording" }, workout, trainerControl },
    pause: async () => { calls.push("pause"); return { kind: "ok" }; },
    nudge: (delta, id) => run("Updating trainer", async () => { calls.push([delta, id]); throw Error("Trainer target changed."); }),
    workoutAction: async (command, id) => { calls.push([command, id]); return { kind: "ok" }; },
  };
  let controls;
  function Controls() { controls = useRemoteControls(session, "ride", () => {}); return null; }
  await act(() => root.render(createElement(Controls)));
  const phoneId = "1-1";
  const power = { kind: "power", delta: 5, seenTarget: 155 };
  document.hasFocus = () => false;
  const dialog = document.createElement("dialog");
  dialog.open = true;
  dialog.getClientRects = () => [{}];
  document.body.append(dialog);
  assert.equal((await controls.run(power, phoneId)).kind, "refused");
  assert.deepEqual(calls, []);
  dialog.remove();
  await act(async () => assert.deepEqual(await controls.run(power, phoneId), { kind: "refused", reason: "Trainer target changed." }));
  assert.deepEqual(calls, [[5, "1-1"]]);
  assert.equal(errors.at(-1), "Trainer target changed.");
  assert.ok(![...document.querySelectorAll("button")].some(button => button.textContent === "Next interval"));
  await act(async () => window.__TAURI_INTERNALS__.runCallback(listeners.get("phone-command"), {
    payload: { id: "1-2", command: { kind: "next_interval", seenInterval: { executionId: "workout", revision: "3", ordinal: 2 } } },
  }));
  assert.deepEqual(calls.at(-1), [{ kind: "next", execution_id: "workout", revision: "3" }, "1-2"]);
  assert.deepEqual(replies.shift(), { id: "1-2", result: { kind: "ok" } });
  session.busy = "Scanning";
  assert.equal((await controls.run({ kind: "pause" }, phoneId)).kind, "ok");
  assert.equal(calls.at(-1), "pause");
  await act(async () => window.__TAURI_INTERNALS__.runCallback(listeners.get("phone-command"), {
    payload: { id: "2-1", command: power },
  }));
  assert.equal(replies[0].id, "2-1");
  assert.equal(replies[0].result.kind, "refused");
});

test("phone status uses the selected sources and distinguishes workout and trainer targets", async () => {
  const { phoneStatus } = await server.ssrLoadModule("/src/hooks/usePhoneRemote.ts");
  const snapshot = { powerWatts: 400, recording: { activityId: "ride", state: "recording", activeMs: "1500",
    metrics: [{ metric: "power", value: 129 }, { metric: "heart_rate", value: 130 }] },
    trainerControl: { owned: true, nudgeBaseWatts: 155 },
    workout: { state: { kind: "running" }, executionId: "ride", revision: "2", ordinal: 1, totalIntervals: 4,
      name: "Ramp test", rampTest: true, canFinishRamp: true, stepElapsedMs: "30000",
      interval: { name: "Ramp", target: { kind: "power", setpoint_watts: 150 }, ending: { kind: "time", milliseconds: "60000" } } } };
  const status = phoneStatus(snapshot, 125.8, "Cool down", null, true);
  assert.equal(status.rideId, "ride");
  assert.equal(status.watts, 126);
  assert.equal(status.heartRate, 130);
  assert.equal(status.prescribedWatts, 150);
  assert.equal(status.trainerWatts, 155);
  assert.equal(phoneStatus(snapshot, 3, null, null, true).watts, 0);
  assert.deepEqual(status.workout, { name: "Ramp test", interval: "Ramp", seenInterval: { executionId: "ride", revision: "2", ordinal: 1 },
    totalIntervals: 4, nextInterval: "Cool down", remainingMs: 30000, remainingMm: null, progress: 50, finishRamp: true, canAdvance: true });
  for (const ordinal of [0, 3]) {
    const phase = phoneStatus({ ...snapshot, workout: { ...snapshot.workout, ordinal, canFinishRamp: false } }, 0, null, null, true);
    assert.equal(phase.workout.finishRamp, false);
  }
});

test("desktop remote settings expose the pairing state and controls in the shared panel", async t => {
  const { root } = await mount(t);
  const { RemoteSettings } = await server.ssrLoadModule("/src/components/settings/RemoteSettings.tsx");
  const changes = [];
  const settings = { enabled: true, connected: false, address: "192.0.2.10:41439", phone: null, qrSvg: "<svg></svg>" };
  const remote = { clicks: {}, bindings: defaultRemoteBindings, phone: { desktop: true, settings, configure: change => changes.push(change) } };
  const render = () => act(() => root.render(createElement(RemoteSettings, { remote })));
  await render();
  assert.match(document.body.textContent, /Waiting for phone/);
  assert.match(document.body.textContent, /192\.0\.2\.10:41439/);
  assert.match(document.body.textContent, /If your firewall asks/);
  assert.ok(document.querySelector('[role="img"] svg'));
  await act(() => document.querySelector('[role="switch"][aria-label="Phone remote"]').click());
  assert.deepEqual(changes, ["disable"]);
  Object.assign(settings, { connected: true, phone: "Test phone", qrSvg: null });
  await render();
  assert.equal(document.querySelector('[role="status"]').textContent, "Connected · Test phone");
  assert.doesNotMatch(document.body.textContent, /192\.0\.2\.10:41439|If your firewall asks/);
  const press = label => act(() => [...document.querySelectorAll("button")].find(button => button.textContent === label).click());
  await press("Pair another phone");
  settings.qrSvg = "<svg></svg>";
  await render();
  assert.match(document.body.textContent, /192\.0\.2\.10:41439/);
  assert.match(document.body.textContent, /If your firewall asks/);
  assert.ok(document.querySelector('[role="img"] svg'));
  await press("Forget phone");
  assert.deepEqual(changes, ["disable", "pair", "forget"]);
  Object.assign(settings, { connected: false, qrSvg: null });
  await render();
  assert.equal(document.querySelector('[role="status"]').textContent, "Not connected · Test phone");
  assert.doesNotMatch(document.body.textContent, /192\.0\.2\.10:41439|If your firewall asks/);
  Object.assign(settings, { qrExpired: true, phone: null });
  await render();
  assert.match(document.body.textContent, /Pairing code expired/);
  assert.equal(document.querySelector('[role="img"] svg'), null);
  await press("Create new code");
  assert.deepEqual(changes, ["disable", "pair", "forget", "pair"]);
  Object.assign(settings, { connected: false, address: null, phone: null, lockStateUnavailable: true });
  await render();
  assert.match(document.body.textContent, /Can't read the screen lock state on this computer, so the phone remote is paused\./);
  remote.phone.desktop = false;
  await render();
  assert.equal(document.querySelector('[role="switch"]'), null);
});

test("rapid phone power taps use each accepted target while status lags", async t => {
  const { root } = await mount(t);
  const { LaptopRemoteScreen } = await server.ssrLoadModule("/src/pages/LaptopRemoteScreen.tsx");
  const status = { ageMs: 0, activeMs: "0", trainerWatts: 150 };
  const state = { kind: "remote", laptop: "Training laptop", connected: true, status };
  const commands = [];
  let watts = 150;
  let finish;
  let hold = true;
  const stale = "Trainer target changed. Check the current watts and retry.";
  mockIPC(async (name, { command }) => {
    if (name !== "laptop_command") return;
    commands.push(command);
    if (hold) {
      hold = false;
      await new Promise(resolve => { finish = resolve; });
    }
    if (command.seenTarget !== watts) return { kind: "refused", reason: stale };
    watts += command.delta;
    return { kind: "ok" };
  });
  const click = label => act(() => document.querySelector(`button[aria-label="${label} W"]`).click());
  const render = changes => act(() => root.render(createElement(LaptopRemoteScreen, {
    state: { ...state, ...changes }, receivedAt: performance.now(),
  })));
  await render();
  await click("+5");
  await click("+5");
  await click("+5");
  assert.equal(commands.length, 1);
  await act(() => finish());
  assert.deepEqual(commands.map(({ delta, seenTarget }) => [delta, seenTarget]), [[5, 150], [5, 155], [5, 160]]);
  assert.equal(watts, 165);
  assert.equal(document.querySelector('[role="alert"]'), null);

  await click("-10");
  assert.equal(watts, 155);
  watts = 200; // Laptop changes the target before its next status reaches the phone.
  hold = true;
  await click("+10");
  await click("-5");
  const refused = commands.length;
  await act(() => finish());
  assert.equal(commands.length, refused);
  assert.equal(watts, 200);
  assert.equal(document.querySelector('[role="alert"]').textContent, stale);

  await render({ status: { ...status, trainerWatts: 200 } });
  hold = true;
  await click("+5");
  await click("+10");
  const sent = commands.length;
  await render({ connected: false });
  await render({ status: { ...status, trainerWatts: 205 } });
  await act(() => finish());
  assert.equal(commands.length, sent);
  assert.equal(watts, 205);
});

test("saved phone remote mode skips local startup and uses monotonic age for commands", async t => {
  const { window, root } = await mount(t);
  const { MobileApp } = await server.ssrLoadModule("/src/pages/MobileApp.tsx");
  const calls = [], commands = [];
  let handler, completeLoad, finishCommand;
  const seenInterval = { executionId: "ride", revision: "3", ordinal: 2 };
  let elapsed = 0;
  let wallTime = Date.now();
  t.mock.method(performance, "now", () => elapsed);
  t.mock.method(Date, "now", () => wallTime);
  const status = { ageMs: 1000, rideId: "current-ride", rideState: "recording", activeMs: "155000", watts: 148,
    trainerWatts: 155, prescribedWatts: 150, heartRate: 121, error: null,
    workout: { name: "Tempo", interval: "Threshold", seenInterval, totalIntervals: 4,
      remainingMs: 60000, remainingMm: null, nextInterval: "Recovery", progress: 30, finishRamp: false, canAdvance: true } };
  let state = { kind: "remote", laptop: "Training laptop", connected: true, status, error: null };
  mockIPC((name, args) => {
    calls.push(name);
    if (name === "plugin:event|listen") { handler = args.handler; return args.handler; }
    if (name === "laptop_state") return new Promise(resolve => { completeLoad = resolve; });
    if (name === "laptop_command") {
      commands.push(args.command);
      if (args.command.kind === "pause") return new Promise(resolve => { finishCommand = resolve; });
      return { kind: "ok" };
    }
  });
  window.localStorage.setItem("remembered-equipment", JSON.stringify({ trainer: "ble-2b3639e6188d1ab8", sensors: [] }));
  await act(() => root.render(createElement(MobileApp)));
  assert.deepEqual(calls, ["plugin:event|listen", "laptop_state"]);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  await act(() => completeLoad(state));
  assert.deepEqual(calls, ["plugin:event|listen", "laptop_state"]);
  const button = label => [...document.querySelectorAll("button")].find(b => (b.getAttribute("aria-label") ?? b.textContent) === label);
  const click = label => act(() => button(label).click());
  const publish = changes => act(() => {
    state = { ...state, ...changes };
    window.__TAURI_INTERNALS__.runCallback(handler, { payload: state });
  });
  assert.match(document.body.textContent, /Threshold · 150 W/);
  assert.match(document.body.textContent, /Target 155 W/);
  wallTime += 600_000;
  await click("Pause");
  await click("+5 W");
  assert.deepEqual(commands, [{ kind: "pause", seenRide: "current-ride" }]);
  await act(() => finishCommand({ kind: "refused", reason: "Save the current ride first." }));
  assert.equal(document.querySelector('[role="alert"]').textContent, "Save the current ride first.");
  for (const delta of [-10,-5,5,10]) await click(`${delta > 0 ? "+" : ""}${delta} W`);
  await click("Next interval");
  await publish({ status: { ...status, rideState: "paused", workout: { ...status.workout, finishRamp: true } } });
  await click("Resume");
  await click("Finish ramp");
  assert.deepEqual(commands.slice(1), [
    ...[[-10, 155], [-5, 145], [5, 140], [10, 145]].map(([delta, seenTarget]) => ({ kind: "power", delta, seenTarget })),
    { kind: "next_interval", seenInterval }, { kind: "resume", seenRide: "current-ride" }, { kind: "next_interval", seenInterval },
  ]);
  wallTime -= 1_200_000;
  elapsed = 2001;
  await act(() => t.mock.timers.tick(2001));
  assert.equal(button("Resume").disabled, true);
  assert.equal(button("+5 W").disabled, true);
  assert.ok(button("Scan again"));
  assert.match(document.querySelector('[role="status"]').textContent, /Values are out of date\./);
  assert.ok(document.querySelector('[aria-label="Laptop ride"]').classList.contains("opacity-50"));
  await publish({ connected: false, error: "Laptop not found. Scan the code again." });
  assert.ok(button("Scan again"));
  assert.ok(!calls.some(call => ["watch_session", "scan_devices", "connect_device", "recover_equipment", "connect_remote"].includes(call)));
});

test("Android asks for local network access only on a remote action and handles denial", async t => {
  const { window, container, root } = await mount(t);
  const { useRemoteControls } = await server.ssrLoadModule("/src/hooks/useRemoteControls.ts");
  const { RemoteSettings } = await server.ssrLoadModule("/src/components/settings/RemoteSettings.tsx");
  const { LaptopRemoteScreen } = await server.ssrLoadModule("/src/pages/LaptopRemoteScreen.tsx");
  const requests = [];
  const calls = [];
  window.spinbertMobile = true;
  const bridge = window.spinbertLocalNetwork = { postMessage: message => requests.push(message), onmessage: null };
  mockIPC((command, args) => calls.push({ command, args }));
  const click = label => act(() => [...container.querySelectorAll("button")]
    .find(button => (button.getAttribute("aria-label") ?? button.textContent) === label).click());
  const reply = data => act(() => bridge.onmessage({ data }));

  function Settings() {
    const remote = useRemoteControls({ ready: true, snapshot: {}, powerDisplay: { watts: null }, busy: null }, "ride", () => {});
    return createElement(RemoteSettings, { remote });
  }
  await act(() => root.render(createElement(Settings)));
  assert.deepEqual(requests, []);
  await click("Control a laptop");
  await reply("denied");
  assert.match(container.textContent, /Allow local network access/);
  assert.deepEqual(calls, []);
  assert.equal([...container.querySelectorAll("button")].find(button => button.textContent === "Connect remote").disabled, false);
  await click("Control a laptop");
  await reply("granted");
  assert.deepEqual(calls, [{ command: "laptop_mode", args: { mode: "enter" } }]);

  const render = state => act(() => root.render(createElement(LaptopRemoteScreen, { state, receivedAt: 0 })));
  await render({ kind: "pairing" });
  assert.equal(requests.length, 2);
  await click("Scan code");
  await reply("denied");
  assert.match(container.querySelector('[role="alert"]').textContent, /Allow local network access/);
  assert.equal(calls.length, 1);

  await render({ kind: "remote", laptop: "Laptop", connected: false, status: null, error: null });
  assert.equal(requests.length, 3);
  await click("Reconnect");
  await reply("denied");
  assert.match(container.querySelector('[role="alert"]').textContent, /Allow local network access/);
  await click("Reconnect");
  await reply("granted");
  assert.equal(container.querySelector('[role="alert"]'), null);
  await click("Back to ride");
  assert.deepEqual(calls.at(-1), { command: "laptop_mode", args: { mode: "leave" } });
  assert.deepEqual(requests, Array(5).fill("request"));
});

test("a stalled scan can be cancelled or closed on unmount, while a failed scan shows an error", async t => {
  const { root } = await mount(t);
  const { LaptopRemoteScreen } = await server.ssrLoadModule("/src/pages/LaptopRemoteScreen.tsx");
  let attempts = 0;
  let cancellations = 0;
  let cancelPending;
  const paired = [];
  mockIPC((command, args) => {
    switch (command) {
      case "plugin:barcode-scanner|check_permissions": return { camera: "granted" };
      case "plugin:barcode-scanner|scan":
        if (++attempts === 1 || attempts === 4) return new Promise((_, reject) => { cancelPending = reject; });
        if (attempts === 2) throw { message: "No camera available on this device (e.g., iOS Simulator)" };
        return { content: "laptop-code" };
      case "plugin:barcode-scanner|cancel": cancellations++; cancelPending({ message: "cancelled" }); return;
      case "pair_laptop": paired.push(args.code); return;
      default: assert.fail(`Unexpected command ${command}`);
    }
  });
  t.mock.timers.enable({ apis: ["setTimeout"] });
  await act(() => root.render(createElement(LaptopRemoteScreen, { state: { kind: "pairing" }, receivedAt: 0 })));
  const click = text => act(() => [...document.querySelectorAll("button")].find(button => button.textContent === text).click());
  await click("Scan code");
  await act(() => t.mock.timers.tick(19_999));
  assert.equal(document.querySelector('[role="alert"]'), null);
  await act(() => t.mock.timers.tick(1));
  assert.equal(document.querySelector('[role="alert"]').textContent, "No code found yet.");
  await click("Cancel scan");
  assert.equal(cancellations, 1);
  assert.equal(document.querySelector('[role="alert"]')?.textContent ?? null, null);
  assert.deepEqual(paired, []);
  await click("Scan code");
  assert.equal(document.querySelector('[role="alert"]').textContent, "Camera unavailable. Try scanning again.");
  assert.deepEqual(paired, []);
  await click("Scan code");
  assert.deepEqual(paired, ["laptop-code"]);
  await act(() => t.mock.timers.tick(20_000));
  assert.equal(document.querySelector('[role="alert"]'), null);
  await click("Scan code");
  await act(() => root.render(null));
  assert.equal(cancellations, 2);
  assert.deepEqual(paired, ["laptop-code"]);
});
