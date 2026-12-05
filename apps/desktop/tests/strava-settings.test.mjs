import assert from "node:assert/strict";
import { test } from "node:test";
import { act, createElement } from "react";
import { createServer } from "vite";
import { JSDOM } from "jsdom";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";

test("Strava settings clears the queue count when a background upload finishes", async t => {
  const { window } = new JSDOM("<main></main>", { url: "http://localhost" });
  Object.assign(globalThis, { window, document: window.document, IS_REACT_ACT_ENVIRONMENT: true });
  const server = await createServer({ appType: "custom", server: { middlewareMode: true, hmr: false, ws: false } });
  const { createRoot } = await import("react-dom/client");
  const { StravaSettings } = await server.ssrLoadModule("/src/components/settings/StravaSettings.tsx");
  const container = document.querySelector("main");
  const root = createRoot(container);
  t.after(async () => {
    await act(() => root.unmount());
    clearMocks();
    await server.close();
    window.close();
  });

  t.mock.timers.enable({ apis: ["setTimeout"] });
  let pending = 1;
  let statusChecks = 0;
  mockIPC(command => {
    assert.equal(command, "strava_status");
    statusChecks++;
    return {
      configured: true, reachable: true, connected: true, automatic: true,
      uploadsAvailable: true, pending, message: pending ? null : "Ride uploaded to Strava.",
    };
  });

  await act(() => root.render(createElement(StravaSettings)));
  assert.match(container.textContent, /Queued rides: 1/);

  pending = 0;
  await act(async () => t.mock.timers.tick(15_000));
  assert.doesNotMatch(container.textContent, /Queued rides/);
  assert.match(container.textContent, /Ride uploaded to Strava/);

  await act(async () => t.mock.timers.tick(15_000));
  assert.equal(statusChecks, 2);
});
