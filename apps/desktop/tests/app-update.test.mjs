import assert from "node:assert/strict";
import { after, test } from "node:test";
import { act, createElement, StrictMode } from "react";
import { createServer } from "vite";
import { JSDOM } from "jsdom";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";

const { window } = new JSDOM("<main></main>", { url: "http://localhost" });
Object.assign(globalThis, { window, document: window.document, IS_REACT_ACT_ENVIRONMENT: true });
const { createRoot } = await import("react-dom/client");
const updaterServer = (target, debug = "") => createServer({ appType: "custom", server: { middlewareMode: true, hmr: false, ws: false },
  define: {
    "import.meta.env.TAURI_ENV_TARGET_TRIPLE": JSON.stringify(target),
    "import.meta.env.TAURI_ENV_DEBUG": JSON.stringify(debug),
  } });
const server = await updaterServer("aarch64-apple-darwin");
after(async () => {
  await server.close();
  window.close();
});

const { useAppUpdate } = await server.ssrLoadModule("/src/hooks/useAppUpdate.ts");
const { UpdateToast } = await server.ssrLoadModule("/src/components/base/UpdateToast.tsx");
const container = document.querySelector("main");
const toast = () => container.querySelector('[role="status"]');
const checkCommand = "plugin:updater|check";
const downloadCommand = "plugin:updater|download";
const installCommand = "plugin:updater|install";
const closeCommand = "plugin:resources|close";
const restartCommand = "restart_after_update";
const shutdownCommand = "set_update_installing";
const update = { rid: 1, currentVersion: "0.1.0", version: "0.1.1" };

function mount(t, invoke, useUpdate = useAppUpdate) {
  function App({ blocked }) { return createElement(UpdateToast, useUpdate(blocked)); }
  mockIPC(invoke);
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
  });
  return (blocked = false) => act(() => root.render(blocked === null ? null : createElement(StrictMode, null, createElement(App, { blocked }))));
}

test("checks once at startup and Later hides the available update", async t => {
  const commands = [];
  const render = mount(t, command => {
    commands.push(command);
    return update;
  });
  await render();
  assert.match(toast().textContent, /Spinbert 0\.1\.1 is available/);
  await act(() => toast().querySelector("button.ghost").click());
  await render(true);
  await render();
  assert.equal(toast(), null);
  assert.deepEqual(commands, [checkCommand, closeCommand]);
});

test("two clicks download once, and both install and restart wait for idle training", async t => {
  const commands = [];
  const finished = Promise.withResolvers();
  const installed = Promise.withResolvers();
  let report;
  const render = mount(t, (command, args) => {
    commands.push(command);
    if (command === checkCommand) return update;
    if (command === installCommand) return installed.promise;
    if (command === downloadCommand) {
      assert.equal(args.rid, 1);
      report = args.onEvent.onmessage;
      return finished.promise;
    }
  });
  await render();
  await act(() => { const button = toast().querySelector("button.primary"); button.click(); button.click(); });
  assert.equal(toast().textContent, "Downloading…");
  assert.deepEqual(commands, [checkCommand, downloadCommand]);
  await act(() => {
    report({ event: "Started", data: { contentLength: 100 } });
    report({ event: "Progress", data: { chunkLength: 25 } });
  });
  assert.equal(toast().textContent, "Downloading… 25%");
  await render(true);
  await act(() => finished.resolve(2));
  assert.equal(toast(), null);
  assert.deepEqual(commands, [checkCommand, downloadCommand]);
  await render();
  assert.deepEqual(commands, [checkCommand, downloadCommand, installCommand]);
  await render(true);
  await act(() => installed.resolve());
  assert.deepEqual(commands, [checkCommand, downloadCommand, installCommand]);
  await render();
  assert.deepEqual(commands, [checkCommand, downloadCommand, installCommand, restartCommand]);
});

test("a failed release update check shows a dismissible notice when training is idle", async t => {
  const calls = [];
  const render = mount(t, command => {
    calls.push(command);
    throw new Error("Offline");
  });
  await render(true);
  assert.equal(toast(), null);
  await render();
  assert.match(toast()?.textContent ?? "", /couldn’t check for updates/);
  await act(() => toast().querySelector("button").click());
  assert.equal(toast(), null);
  assert.deepEqual(calls, [checkCommand]);
});

test("debug builds skip the startup check, including when launched with the simulator", async t => {
  const server = await updaterServer("x86_64-pc-windows-msvc", "true");
  t.after(() => server.close());
  const { useAppUpdate } = await server.ssrLoadModule("/src/hooks/useAppUpdate.ts");
  const calls = [];
  const render = mount(t, command => {
    calls.push(command);
    throw new Error("Offline");
  }, useAppUpdate);
  await render();
  assert.deepEqual(calls, []);
  assert.equal(toast(), null);
});

test("a successful check with no update stays quiet", async t => {
  const render = mount(t, () => null);
  await render();
  assert.equal(toast(), null);
});

test("Windows waits for idle training and successful native shutdown before installing", async t => {
  const server = await updaterServer("x86_64-pc-windows-msvc");
  t.after(() => server.close());
  const { useAppUpdate } = await server.ssrLoadModule("/src/hooks/useAppUpdate.ts");
  for (const failure of [null, "shutdown", "install"]) {
    await t.test(failure ? `${failure} fails` : "install succeeds", async t => {
      const calls = [];
      const downloaded = Promise.withResolvers();
      const shutdown = Promise.withResolvers();
      const render = mount(t, (command, args) => {
        calls.push(command === shutdownCommand ? [command, args.installing] : command);
        if (command === checkCommand) return update;
        if (command === downloadCommand) return downloaded.promise;
        if (command === shutdownCommand && args.installing) return shutdown.promise;
        if (command === installCommand && failure === "install") throw new Error("Installer failed to launch");
      }, useAppUpdate);
      await render();
      assert.match(toast().textContent, /Spinbert 0\.1\.1 is available/);
      assert.equal(toast().querySelector("button.ghost").textContent, "Later");
      await act(() => toast().querySelector("button.primary").click());
      await render(true);
      await act(() => downloaded.resolve(2));
      assert.deepEqual(calls, [checkCommand, downloadCommand]);
      await render();
      assert.deepEqual(calls, [checkCommand, downloadCommand, [shutdownCommand, true]]);
      if (failure === "shutdown") {
        await act(() => shutdown.reject(new Error("Shutdown failed")));
      } else {
        await act(() => shutdown.resolve());
      }
      assert.deepEqual(calls, [checkCommand, downloadCommand, [shutdownCommand, true],
        ...(failure === "shutdown" ? [] : [installCommand]),
        ...(failure === "install" ? [[shutdownCommand, false]] : [])]);
      assert.equal(toast().textContent, failure ? "Spinbert couldn’t install the update.Dismiss" : "Installing…");
    });
  }
});

test("targets without published updates never contact the updater", async t => {
  for (const target of ["x86_64-unknown-linux-gnu", "aarch64-apple-ios", "aarch64-linux-android", ""]) {
    await t.test(target || "browser", async t => {
      const server = await updaterServer(target);
      t.after(() => server.close());
      const { useAppUpdate } = await server.ssrLoadModule("/src/hooks/useAppUpdate.ts");
      const calls = [];
      const render = mount(t, command => { calls.push(command); return update; }, useAppUpdate);
      await render();
      assert.deepEqual(calls, []);
      assert.equal(toast(), null);
    });
  }
});

test("an install error can be dismissed without restarting", async t => {
  const commands = [];
  const render = mount(t, command => {
    commands.push(command);
    if (command === checkCommand) return update;
    if (command === downloadCommand) return 2;
    if (command === installCommand) throw new Error("Install failed");
  });
  await render();
  await act(() => toast().querySelector("button.primary").click());
  assert.match(toast().textContent, /install the update/);
  await act(() => toast().querySelector("button").click());
  assert.equal(toast(), null);
  assert.deepEqual(commands, [checkCommand, downloadCommand, installCommand, closeCommand, closeCommand]);
});

test("unmount releases an update returned by a late startup check", async t => {
  const checked = Promise.withResolvers();
  const commands = [];
  const render = mount(t, command => {
    commands.push(command);
    if (command === checkCommand) return checked.promise;
  });
  await render();
  await render(null);
  await act(() => checked.resolve(update));
  assert.deepEqual(commands, [checkCommand, closeCommand]);
});

test("ride and workout starts stay busy until the subscription confirms the activity", async t => {
  const { useTrainingSession } = await server.ssrLoadModule("/src/hooks/useTrainingSession.ts");
  let session, channel, activityId;
  mockIPC((command, args) => {
    if (command === "watch_session") channel = args.onSnapshot;
    if (command === "start_recording") return { activityId: activityId = args.activityId };
    if (command === "start_workout") return { activityId: "next" };
  });
  function Session() { session = useTrainingSession(); return null; }
  const root = createRoot(container);
  t.after(async () => { await act(() => root.unmount()); clearMocks(); });
  const snapshot = id => act(() => channel.onmessage({ recording: { activityId: id }, sensors: [] }));
  await act(() => root.render(createElement(Session)));
  await act(() => session.start());
  await snapshot(null);
  assert.ok(session.busy);
  await snapshot(activityId);
  assert.equal(session.busy, null);
  await act(() => session.startWorkout("workout", false));
  await snapshot(activityId);
  assert.ok(session.busy);
  await snapshot("next");
  assert.equal(session.busy, null);
});
