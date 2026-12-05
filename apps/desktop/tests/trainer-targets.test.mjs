import { test } from "node:test";
import assert from "node:assert/strict";
import { act, createElement } from "react";
import { JSDOM } from "jsdom";
import { createServer } from "vite";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";

test("trainer target edits and recording pause are independent", async t => {
  const { window } = new JSDOM("<main></main>", { url: "http://localhost", pretendToBeVisual: true });
  Object.assign(globalThis, { window, document: window.document, localStorage: window.localStorage,
    IS_REACT_ACT_ENVIRONMENT: true, HTMLElement: window.HTMLElement, CustomEvent: window.CustomEvent,
    requestAnimationFrame: window.requestAnimationFrame.bind(window), cancelAnimationFrame: window.cancelAnimationFrame.bind(window),
    getComputedStyle: window.getComputedStyle.bind(window) });
  const server = await createServer({ server: { middlewareMode: true, hmr: false, ws: false }, appType: "custom" });
  const { createRoot } = await import("react-dom/client");
  const { useTrainingSession } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  const { TrainerSettings } = await server.ssrLoadModule("/src/components/settings/TrainerSettings.tsx");
  const root = createRoot(document.querySelector("main"));
  t.after(async () => { await act(async () => root.unmount()); clearMocks(); await server.close(); window.close(); });
  const writes = [];
  let control = { generation: "1", editRevision: "3", ready: true, owned: true, ergStopRequired: true,
    acknowledged: { kind: "power", watts: 300 }, resistanceControl: { kind: "available",
    minimum_level: 10, maximum_level: 20, increment_level: 10 }, slopeControl: { kind: "unavailable" },
    powerRange: { minimumWatts: 50, maximumWatts: 600, incrementWatts: 1 } };
  let channel, index = 0;
  function publish(update, recordingState = "recording", workoutState = null) {
    control = { ...control, ...update };
    window.__TAURI_INTERNALS__.runCallback(channel, { index: index++,
      message: { connection: "connected", trainerControl: control, sensors: [], recording: { state: recordingState },
        workout: workoutState && { mode: "erg", state: { kind: workoutState } } } });
  }
  mockIPC((name, args) => {
    if (name === "watch_session") { channel = args.onSnapshot.id; publish({}); }
    if (name === "control_trainer") writes.push(args.command);
    if (name === "pause_recording") writes.push("pause");
  });
  function Ride() {
    const session = useTrainingSession();
    return createElement("div", null,
      createElement(TrainerSettings, { connected: true, busy: false, control: session.snapshot?.trainerControl,
        ergWorkout: session.snapshot?.workout?.state,
        cleanupRequested: session.cleanupRequested, send: session.control, nudgePower: session.nudge, cancelEdit: session.cancelEdit }),
      createElement("button", { id: "pause", onClick: () => session.pause() }, "Pause ride"));
  }
  await act(async () => root.render(createElement(Ride)));
  const byText = (selector, text) => [...document.querySelectorAll(selector)].find(el => el.textContent === text);
  const tab = text => act(async () => byText('[role="tab"]', text)
    .dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true, button: 0 })));
  const type = (input, value) => act(async () => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value").set.call(input, value);
    input.dispatchEvent(new window.Event("input", { bubbles: true }));
  });
  const power = document.querySelector('input[max="600"]');
  const level = document.querySelector('input[max="20"]');
  const step = () => act(async () => document.querySelector('[aria-label="Raise resistance"]').click());
  t.mock.timers.enable({ apis: ["setTimeout"] });
  assert.equal(power.value, "300");
  await act(async () => publish({ editRevision: null, acknowledged: { kind: "power", watts: 250 } }));
  assert.equal(power.disabled, true);
  assert.equal(power.value, "250");
  await act(async () => publish({ editRevision: "3" }));
  await type(power, "100");
  await act(async () => t.mock.timers.tick(999));
  assert.deepEqual(writes, []);
  await act(async () => t.mock.timers.tick(1));
  assert.deepEqual(writes.splice(0), [{ kind: "power", watts: 100 }]);
  await act(async () => publish({ acknowledged: { kind: "power", watts: 100 }, ergStopRequired: true }));
  await tab("Resistance");
  assert.deepEqual(writes, []);
  assert.equal(level.value, "10");
  await step();
  assert.deepEqual(writes.splice(0), [{ kind: "stop" }]);
  assert.equal(level.disabled, true);
  await type(level, "20");
  // Coalesced snapshots may skip the pending Stop entirely.
  await act(async () => publish({ editRevision: "4", acknowledged: null, ergStopRequired: false }));
  await act(async () => t.mock.timers.tick(1000));
  assert.deepEqual(writes, []);
  assert.equal(level.disabled, false);
  assert.equal(level.value, "10");
  await step();
  assert.deepEqual(writes.splice(0), [{ kind: "resistance", tenths_level: 200 }]);
  await act(async () => publish({ resistanceControl: { kind: "available", minimum_level: 0, maximum_level: 10, increment_level: 0.1 },
    acknowledged: { kind: "resistance", tenths_level: 20 } }));
  const fine = document.querySelector('input[max="10"]');
  await type(fine, "9.5");
  await act(async () => document.querySelector("#pause").click());
  await act(async () => publish({}, "paused"));
  assert.equal(fine.disabled, false);
  assert.equal(fine.value, "9.5");
  await act(async () => t.mock.timers.tick(1000));
  assert.deepEqual(writes.splice(0), ["pause", { kind: "resistance", tenths_level: 95 }]);
  // After reacquiring, the current setting is unknown but the previous ERG load still needs Stop.
  await act(async () => publish({ editRevision: "5", acknowledged: null, ergStopRequired: true }));
  await type(fine, "9.5");
  await act(async () => t.mock.timers.tick(1000));
  assert.deepEqual(writes.splice(0), [{ kind: "stop" }]);
  assert.equal(fine.disabled, true);
  await act(async () => publish({ editRevision: "6", acknowledged: null, ergStopRequired: false }));
  await step();
  assert.deepEqual(writes.splice(0), [{ kind: "resistance", tenths_level: 1 }]);
  await type(fine, "5");
  await act(async () => t.mock.timers.tick(900));
  await type(fine, "6");
  await act(async () => t.mock.timers.tick(999));
  assert.deepEqual(writes, []);
  await act(async () => t.mock.timers.tick(1));
  assert.deepEqual(writes.splice(0), [{ kind: "resistance", tenths_level: 60 }]);

  await tab("ERG");
  for (const [active, ended] of [["running", "completed"], ["paused", "stopped"]]) {
    await act(async () => publish({ acknowledged: { kind: "power", watts: 140 }, acknowledgedSetting: "ERG 140 W" }, "recording", active));
    await type(power, "180");
    assert.equal(power.value, "180");
    await act(async () => publish({}, "recording", ended));
    assert.equal(power.value, "140");
    assert.equal(byText("span", "Confirmed: ERG 140 W").textContent, "Confirmed: ERG 140 W");
    await act(async () => t.mock.timers.tick(1000));
    assert.deepEqual(writes, []);
  }
});
