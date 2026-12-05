import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { stravaClient } from "./client.ts";
import { stravaService, trustedProxies } from "./service.mjs";

const origin = "https://spinbert.example";
const webhookPath = "/webhooks/strava/" + "b".repeat(43);
const webhookVerifyToken = "c".repeat(43);
const loopbackPort = 49152;
const connectBody = JSON.stringify({ port: loopbackPort });
const ride = "/strava/rides/11111111-1111-4111-8111-111111111111";
const fit = new Uint8Array(14);
fit.set(new TextEncoder().encode(".FIT"), 8);

async function fixture(t, { upstream, ...options } = {}) {
  const db = new DatabaseSync(":memory:");
  t.after(() => db.close());
  const calls = [];
  const client = stravaClient({ clientId: "123", clientSecret: "fixture-app-secret" }, async (url, init) => {
    const req = new Request(url, init);
    const path = new URL(url).pathname;
    const body = req.method === "POST" ? Object.fromEntries(await req.formData()) : null;
    calls.push({ path, body, auth: req.headers.get("authorization") });
    const override = await upstream?.(path, req, body);
    if (override) return override;
    if (path === "/oauth/token") {
      const athleteId = body.code ?? body.refresh_token.replace("secret-refresh-", "");
      return new Response(`{"access_token":"secret-access-${athleteId}","refresh_token":"secret-refresh-${athleteId}",
        "expires_at":1900000000,"scope":"activity:write","athlete":{"id":${athleteId}}}`);
    }
    if (path === "/oauth/revoke") return new Response(null);
    if (path === "/api/v3/uploads") return Response.json({ id_str: "8", error: null, activity_id: null }, { status: 201 });
    assert.equal(path, "/api/v3/uploads/8");
    return Response.json({ id_str: "8", error: null, activity_id: 99 });
  });
  const config = { db, client, publicOrigin: origin,
    encryptionKey: Buffer.alloc(32, 8), webhookPath, webhookVerifyToken, subscriptionId: "7",
    now: () => 1_800_000_000_000, ...options };
  let service = stravaService(config);
  const send = (path, { method = "GET", headers, body, remoteAddress } = {}) =>
    service.handle(new Request(origin + path, { method, headers, body, duplex: "half" }), remoteAddress);
  const register = (remoteAddress, forwarded) => send("/strava/installations", {
    method: "POST", remoteAddress, headers: forwarded ? { "X-Forwarded-For": forwarded } : {},
  });
  async function install() {
    const registration = await register();
    assert.equal(registration.status, 201);
    const { token } = await registration.json();
    const request = (path, method = "GET", body) =>
      send(path, { method, body, headers: { Authorization: `Bearer ${token}` } });
    async function begin(code = "42", scope = "activity:write", body = connectBody) {
      const response = await request("/strava/connect", "POST", body);
      assert.equal(response.status, 200);
      const url = new URL((await response.json()).authorizationUrl);
      return "/strava/callback?" + new URLSearchParams({ state: url.searchParams.get("state"), code, scope });
    }
    async function connect(athleteId) {
      const path = await begin(athleteId);
      const response = await send(path);
      assert.equal((await request("/strava/confirm", "POST", confirmationBody(response))).status, 200);
      return path;
    }
    return { request, begin, connect, token };
  }
  return { db, send, calls, register, install, expire: () => service.expire(), settled: () => service.settled(),
    restart: () => { service = stravaService(config); }, ...await install() };
}

function confirmationBody(response) {
  assert.equal(response.status, 303);
  assert.equal(response.headers.get("Referrer-Policy"), "no-referrer");
  const location = new URL(response.headers.get("Location"), origin);
  assert.equal(location.origin, `http://127.0.0.1:${loopbackPort}`);
  assert.equal(location.pathname, "/strava/complete");
  const confirm = location.searchParams.get("confirm");
  assert.match(confirm, /^[A-Za-z0-9_-]{43}$/);
  return JSON.stringify({ confirm });
}

test("registration issues a bearer token and stores only its hash", async t => {
  const { db, request, send, token } = await fixture(t);
  assert.match(token, /^[A-Za-z0-9_-]{43}$/);
  const { id, token_hash, created_at } = db.prepare("SELECT * FROM strava_installation").get();
  assert.match(id, /^[0-9a-f-]{36}$/);
  assert.deepEqual(Buffer.from(token_hash), createHash("sha256").update(token).digest());
  assert.equal(created_at, 1_800_000_000_000);
  assert.deepEqual(await (await request("/strava")).json(), { connected: false, automatic: false, uploadsAvailable: true });
  assert.equal((await send("/strava", { headers: { Authorization: `Bearer ${"z".repeat(43)}` } })).status, 401);
  assert.equal((await send("/strava/installations", { method: "POST", body: "x" })).status, 413);
});

test("an unexpected service error logs only its name and code", async t => {
  const { db, register } = await fixture(t);
  db.exec(`CREATE TRIGGER fail_registration BEFORE INSERT ON strava_installation
    BEGIN SELECT RAISE(FAIL, 'synthetic access token in error message'); END`);
  const log = t.mock.method(console, "error", () => {});
  assert.equal((await register()).status, 502);
  assert.deepEqual(log.mock.calls.map(call => call.arguments), [["strava:", "Error", "ERR_SQLITE_ERROR"]]);
});

test("limits registrations per client address and resets the window after one hour", async t => {
  let now = 1_800_000_000_000;
  const { register } = await fixture(t, { now: () => now, trustedProxies: trustedProxies("172.18.0.3,10.0.0.4,::1") });
  const statuses = await Promise.all(Array.from({ length: 21 }, () => register("172.18.0.3", "192.0.2.9, 192.0.2.1")));
  assert.equal(statuses.filter(response => response.status === 201).length, 20);
  assert.equal(statuses.filter(response => response.status === 429).length, 1);
  assert.equal((await register("192.0.2.1")).status, 429);
  assert.equal((await register("::ffff:10.0.0.4", "192.0.2.4, 192.0.2.1")).status, 429);
  assert.equal((await register("::1", "192.0.2.2")).status, 201);
  now += 60 * 60_000;
  assert.equal((await register("192.0.2.1")).status, 201);
});

test("without configured proxies, every peer uses its socket address", async t => {
  const { register } = await fixture(t);
  for (const peer of ["203.0.113.5", "192.168.1.2", "fd00::2", "::1"]) {
    for (let i = 0; i < 20; i++) assert.equal((await register(peer, `198.51.100.${i}`)).status, 201);
    assert.equal((await register(peer, "198.51.100.99")).status, 429);
  }
});

test("uses the forwarded client address only from a configured proxy", async t => {
  const { register } = await fixture(t, { trustedProxies: trustedProxies("10.0.0.0/8") });
  for (let i = 0; i < 20; i++) assert.equal((await register("192.0.2.7", `192.0.2.${i + 10}`)).status, 201);
  assert.equal((await register("192.0.2.7", "192.0.2.99")).status, 429);
  assert.equal((await register("10.0.0.2", "192.0.2.7")).status, 429);
  assert.equal((await register("10.0.0.2", "192.0.2.8")).status, 201);
});

test("falls back to the proxy peer address when the last forwarded entry is invalid", async t => {
  const peer = "10.0.0.2";
  const { register } = await fixture(t, { trustedProxies: trustedProxies(peer) });
  for (let i = 0; i < 20; i++) assert.equal((await register(peer)).status, 201);
  for (const last of ["", "unknown", "192.0.2.8:1234", "[2001:db8::1]", "fe80::1%eth0"]) {
    assert.equal((await register(peer, `192.0.2.8, ${last}`)).status, 429);
  }
  assert.equal((await register(peer, "unknown, 2001:db8::1")).status, 201);
});

test("caps registrations across addresses for one hour, including across restart", async t => {
  let now = 1_800_000_000_000;
  const { db, register, restart } = await fixture(t, { now: () => now });
  now += 30 * 60_000;
  const responses = await Promise.all(Array.from({ length: 100 }, (_, i) => register(`192.0.2.${i + 1}`)));
  assert.equal(responses.filter(response => response.status === 201).length, 99);
  const refused = responses.find(response => response.status === 429);
  assert.deepEqual(await refused.json(), { error: "Too many installation registrations." });
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_installation").get().count, 100);
  restart();
  now += 30 * 60_000 - 1;
  assert.equal((await register("198.51.100.1")).status, 429);
  now += 1;
  assert.equal((await register("198.51.100.1")).status, 201);
  assert.equal((await register("198.51.100.2")).status, 429);
});

test("expires only never-linked registrations after 24 hours", async t => {
  let now = 1_800_000_000_000;
  const { db, request, connect, install, send, expire, restart } = await fixture(t, { now: () => now });
  await connect();
  const disconnected = await install();
  await disconnected.connect("43");
  assert.equal((await disconnected.request("/strava", "DELETE")).status, 200);
  const unlinked = await install();
  now += 24 * 60 * 60_000 - 1;
  const recent = await install();
  expire();
  assert.equal((await unlinked.request("/strava")).status, 200);
  restart();
  const pending = await unlinked.begin();
  now += 1;
  expire();
  assert.equal((await unlinked.request("/strava")).status, 401);
  assert.equal((await send(pending)).status, 400);
  assert.equal((await recent.request("/strava")).status, 200);
  assert.equal((await disconnected.request("/strava")).status, 200);
  assert.equal((await (await request("/strava")).json()).connected, true);
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_installation").get().count, 3);
});

test("shares the registration window within an IPv6 /64 and keeps mapped IPv4 addresses separate", async t => {
  const { register } = await fixture(t);
  for (let i = 0; i < 20; i++) {
    assert.equal((await register("2001:DB8::1")).status, 201);
    assert.equal((await register("::ffff:192.0.2.1")).status, 201);
  }
  assert.equal((await register("2001:0db8:0:0:0001::2")).status, 429);
  assert.equal((await register("2001:db8:0:1::1")).status, 201);
  assert.equal((await register("::ffff:c000:201")).status, 429);
  assert.equal((await register("::ffff:192.0.2.2")).status, 201);
});

test("requires a valid loopback port in a bounded connect request", async t => {
  const { request } = await fixture(t);
  for (const body of [undefined, "{}"]) {
    const response = await request("/strava/connect", "POST", body);
    assert.equal(response.status, 426);
    assert.deepEqual(await response.json(), { error: "Update Spinbert to connect Strava." });
  }
  for (const body of ["{", '{"port":null}', '{"port":"49152"}', '{"port":49152.5}',
    '{"port":1023}', '{"port":65536}']) {
    assert.equal((await request("/strava/connect", "POST", body)).status, 400);
  }
  assert.equal((await request("/strava/connect", "POST", connectBody.padEnd(65))).status, 413);
  for (const port of [1024, 65535]) {
    assert.equal((await request("/strava/connect", "POST", JSON.stringify({ port }))).status, 200);
  }
});

test("rejects a chunked connect body over the limit and releases its reader even if cancellation fails", async t => {
  const { request } = await fixture(t);
  let cancelled = false;
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(new Uint8Array(64));
      controller.enqueue(new Uint8Array(1));
    },
    cancel() {
      cancelled = true;
      throw new Error("cancel failed");
    },
  });
  const response = await request("/strava/connect", "POST", body);
  assert.equal(response.status, 413);
  assert.deepEqual(await response.json(), { error: "Request body is too large." });
  assert.equal(cancelled, true);
  assert.equal(body.locked, false);
});

test("mobile sign-in returns to Spinbert and requires the initiating installation", async t => {
  const app = await fixture(t);
  for (const body of [null, [], false, { mobile: false }, { mobile: 1 }, { mobile: true, port: 49152 },
    { mobile: true, redirect: "https://example.org" }, { port: 49152, extra: 1 }]) {
    assert.equal((await app.request("/strava/connect", "POST", JSON.stringify(body))).status, 400);
  }
  const response = await app.send(await app.begin("42", "activity:write", JSON.stringify({ mobile: true })));
  assert.equal(response.status, 303);
  const match = /^spinbert:\/\/strava\/complete\?confirm=([A-Za-z0-9_-]{43})$/.exec(response.headers.get("Location"));
  assert.ok(match);
  const body = JSON.stringify({ confirm: match[1] });
  assert.equal((await (await app.install()).request("/strava/confirm", "POST", body)).status, 403);
  assert.equal((await app.request("/strava/confirm", "POST", body)).status, 200);
  assert.equal((await app.request("/strava/confirm", "POST", body)).status, 410);
});

test("only the initiating installation can confirm its latest OAuth connection", async t => {
  const first = await fixture(t);
  const second = await first.install();
  const stale = await first.begin();
  const other = await second.begin("43");
  const current = await first.begin();
  assert.equal((await first.send(stale)).status, 400);
  const body = confirmationBody(await first.send(current));
  assert.equal((await (await first.request("/strava")).json()).connected, false);
  assert.equal((await (await second.request("/strava")).json()).connected, false);
  assert.equal((await first.send("/strava/confirm", { method: "POST", body })).status, 401);
  assert.equal((await second.request("/strava/confirm", "POST", body)).status, 403);
  assert.equal((await first.request("/strava/confirm", "POST", body)).status, 200);
  assert.equal((await first.request("/strava/confirm", "POST", body)).status, 410);
  assert.equal((await (await first.request("/strava")).json()).connected, true);
  const otherBody = confirmationBody(await first.send(other));
  assert.equal((await second.request("/strava/confirm", "POST", otherBody)).status, 200);
  assert.equal((await (await second.request("/strava")).json()).connected, true);
});

test("a pending exchange survives expiry and blocks a second sign-in", async t => {
  let now = 1_800_000_000_000;
  const started = Promise.withResolvers();
  const release = Promise.withResolvers();
  const app = await fixture(t, {
    now: () => now,
    upstream(path) {
      if (path !== "/oauth/token") return;
      started.resolve();
      return release.promise;
    },
  });
  const path = await app.begin();
  const exchange = app.send(path);
  await started.promise;
  now += 5 * 60_000;
  app.expire();
  assert.equal((await app.send(path)).status, 400);
  assert.equal((await app.request("/strava/connect", "POST", connectBody)).status, 409);
  release.resolve();
  const body = confirmationBody(await exchange);
  assert.equal((await app.request("/strava/confirm", "POST", body)).status, 200);
});

test("confirmation can be retried after SQLite rejects the link", async t => {
  const { begin, send, request, db } = await fixture(t);
  const body = confirmationBody(await send(await begin()));
  db.exec("CREATE TRIGGER fail_link BEFORE INSERT ON strava_link BEGIN SELECT RAISE(FAIL, 'retry'); END");
  t.mock.method(console, "error", () => {});
  assert.equal((await request("/strava/confirm", "POST", body)).status, 502);
  assert.equal((await (await request("/strava")).json()).connected, false);
  db.exec("DROP TRIGGER fail_link");
  assert.equal((await request("/strava/confirm", "POST", body)).status, 200);
  assert.equal((await request("/strava/confirm", "POST", body)).status, 410);
});

test("restarting sign-in drops the previous confirmation", async t => {
  const { request, send, begin } = await fixture(t);
  const stale = confirmationBody(await send(await begin()));
  const next = await begin();
  assert.equal((await request("/strava/confirm", "POST", stale)).status, 410);
  assert.equal((await (await request("/strava")).json()).connected, false);
  const current = confirmationBody(await send(next));
  assert.equal((await request("/strava/confirm", "POST", current)).status, 200);
});

test("discards expired confirmations without revoking the athlete's shared tokens", async t => {
  let now = 1_800_000_000_000;
  const { calls, request, send, begin, install, expire } = await fixture(t, { now: () => now });
  const linked = await install();
  await linked.connect();
  const body = confirmationBody(await send(await begin()));
  now += 5 * 60_000;
  assert.equal((await request("/strava/confirm", "POST", body)).status, 410);
  expire();
  assert.equal((await request("/strava/confirm", "POST", body)).status, 410);
  assert.equal((await (await request("/strava")).json()).connected, false);
  assert.equal((await (await linked.request("/strava")).json()).connected, true);
  assert.equal(calls.filter(call => call.path === "/oauth/revoke").length, 0);
  await begin();
});

test("installations can upload the same ride ID and disconnect independently", async t => {
  const first = await fixture(t);
  const second = await first.install();
  await first.connect();
  await second.connect("43");
  assert.deepEqual(await (await first.request(ride, "POST", fit)).json(), { kind: "processing" });
  assert.deepEqual(await (await second.request(ride)).json(), { kind: "not_uploaded" });
  assert.deepEqual(await (await second.request(ride, "POST", fit)).json(), { kind: "processing" });
  assert.deepEqual(first.calls.filter(call => call.path === "/api/v3/uploads").map(call => call.auth),
    ["Bearer secret-access-42", "Bearer secret-access-43"]);
  assert.deepEqual(await (await first.request("/strava", "DELETE")).json(), { connected: false, automatic: false });
  assert.deepEqual(await (await second.request("/strava")).json(), { connected: true, automatic: true, uploadsAvailable: true });
  assert.deepEqual(await (await second.request(ride)).json(), { kind: "uploaded", activityId: "99" });
  assert.equal((await first.request(ride)).status, 409);
});

const processing = path => path === "/api/v3/uploads/8"
  ? Response.json({ id_str: "8", error: null, activity_id: null }) : undefined;
const rideNumber = n => `/strava/rides/11111111-1111-4111-8111-${String(n).padStart(12, "0")}`;
const stravaCalls = calls => calls.filter(call => call.path.startsWith("/api/v3/uploads")).length;

// Tries more uploads and polls than an athlete may use in one 15-minute window.
async function hammer(app, polled, first) {
  for (let i = 0; i < 5; i++) await app.request(rideNumber(first + i), "POST", fit);
  for (let i = 0; i < 20; i++) await app.request(rideNumber(i % 2 ? polled : first));
}

test("limits uploads and processing polls per athlete across installations", async t => {
  let now = 1_800_000_000_000;
  const first = await fixture(t, { now: () => now, upstream: processing });
  const sameAthlete = await first.install();
  const other = await first.install();
  await first.connect("9007199254740992");
  await sameAthlete.connect("9007199254740992");
  await other.connect("9007199254740993");
  for (let i = 0; i < 3; i++) {
    assert.deepEqual(await (await first.request(rideNumber(i), "POST", fit)).json(), { kind: "processing" });
  }
  for (let i = 0; i < 8; i++) assert.deepEqual(await (await sameAthlete.request(ride, "GET")).json(), { kind: "not_uploaded" });
  for (let i = 0; i < 8; i++) assert.deepEqual(await (await first.request(rideNumber(0))).json(), { kind: "processing" });
  assert.equal((await first.request(rideNumber(0))).status, 429);
  const limited = await sameAthlete.request(ride, "POST", fit);
  assert.equal(limited.status, 429);
  assert.equal(limited.headers.get("Retry-After"), "900");
  assert.deepEqual(await limited.json(), { error: "Too many Strava requests. Try again later." });
  assert.deepEqual(await (await other.request(ride, "POST", fit)).json(), { kind: "processing" });
  now += 15 * 60_000;
  assert.deepEqual(await (await sameAthlete.request(ride, "POST", fit)).json(), { kind: "processing" });
});

test("one athlete uses only a small fraction of the app's daily Strava budget", async t => {
  let now = 1_800_000_000_000 - 1_800_000_000_000 % (24 * 60 * 60_000);
  const app = await fixture(t, { now: () => now, upstream: processing });
  await app.connect();
  for (let window = 0; window < 96; window++, now += 15 * 60_000) await hammer(app, 0, window * 5);
  assert.equal(stravaCalls(app.calls), 15 + 45);
  assert.ok(stravaCalls(app.calls) <= 800 / 10);
});

test("a normal upload and its polls until processed stay within the limits", async t => {
  let now = 1_800_000_000_000;
  let polls = 0;
  const app = await fixture(t, {
    now: () => now,
    upstream: path => path === "/api/v3/uploads/8" && ++polls < 4
      ? Response.json({ id_str: "8", error: null, activity_id: null }) : undefined,
  });
  await app.connect();
  for (let ridden = 0; ridden < 5; ridden++, polls = 0, now += 15 * 60_000) {
    const path = rideNumber(ridden);
    assert.deepEqual(await (await app.request(path, "POST", fit)).json(), { kind: "processing" });
    for (let kind = "processing"; kind === "processing"; now += 15_000) {
      const response = await app.request(path);
      assert.equal(response.status, 200);
      kind = (await response.json()).kind;
    }
  }
  assert.equal(polls, 0);
});

test("caps Strava requests across all athletes per 15 minutes and per day", async t => {
  let now = 1_800_000_300_000; // 08:05 UTC, so both app windows end before a full period
  const first = await fixture(t, { now: () => now, upstream: processing });
  const athletes = [first];
  for (let i = 1; i < 15; i++) athletes.push(await first.install());
  for (const [index, athlete] of athletes.entries()) await athlete.connect(String(index + 1));
  const late = await first.install();
  await late.connect("99");
  for (let window = 0; window < 10; window++) {
    for (const [index, athlete] of athletes.entries()) await hammer(athlete, index * 50, index * 50 + window * 5);
    assert.equal(stravaCalls(first.calls), (window + 1) * 80);
    const limited = await late.request(ride, "POST", fit);
    assert.equal(limited.status, 429);
    assert.equal(limited.headers.get("Retry-After"), "600");
    now += 15 * 60_000;
  }
  assert.equal((await late.request(ride, "POST", fit)).headers.get("Retry-After"), String((24 - 10) * 3600 - 35 * 60));
  now = 1_800_000_300_000 + 24 * 60 * 60_000;
  assert.deepEqual(await (await late.request(ride, "POST", fit)).json(), { kind: "processing" });
});

test("refuses a rate-limited upload before reading its body", async t => {
  const { request, connect } = await fixture(t, {
    upstream: path => path === "/api/v3/uploads/8"
      ? Response.json({ id_str: "8", error: null, activity_id: null }) : undefined,
  });
  await connect();
  let pulled = false;
  const tracked = () => new ReadableStream({
    pull(controller) { pulled = true; controller.enqueue(fit); controller.close(); },
  }, { highWaterMark: 0 });
  assert.deepEqual(await (await request(ride, "POST", tracked())).json(), { kind: "processing" });
  assert.equal(pulled, true);
  for (let i = 1; i < 3; i++) await request(rideNumber(i), "POST", fit);
  pulled = false;
  const limited = await request(rideNumber(3), "POST", tracked());
  assert.equal(limited.status, 429);
  assert.equal(pulled, false);
});

test("allows one upload in flight per installation and a few across the service", { timeout: 5000 }, async t => {
  let finish;
  const started = [];
  const service = await fixture(t, {
    upstream: path => path === "/api/v3/uploads" ? new Promise(resolve => {
      started.push(resolve);
      finish = () => started.forEach(done => done(Response.json({ id_str: "8", error: null, activity_id: null }, { status: 201 })));
    }) : undefined,
  });
  await service.connect("1");
  const first = service.request(ride, "POST", fit);
  const second = ride.replace(/1$/, "2");
  const busy = await service.request(second, "POST", fit);
  assert.equal(busy.status, 429);
  assert.equal(busy.headers.get("Retry-After"), "1");
  const others = [];
  for (let athlete = 2; athlete <= 5; athlete++) {
    const other = await service.install();
    await other.connect(String(athlete));
    others.push(other);
  }
  const pending = others.slice(0, 3).map(other => other.request(ride, "POST", fit));
  assert.equal((await others[3].request(ride, "POST", fit)).status, 429);
  while (started.length < 4) await new Promise(resolve => setImmediate(resolve));
  finish();
  for (const response of [first, ...pending]) assert.deepEqual(await (await response).json(), { kind: "processing" });
  const retried = service.request(second, "POST", fit);
  while (started.length < 5) await new Promise(resolve => setImmediate(resolve));
  finish();
  assert.deepEqual(await (await retried).json(), { kind: "processing" });
});

test("a stalled upload body times out and frees its upload slot", async t => {
  const { request, connect } = await fixture(t);
  await connect();
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let cancelled = false;
  const stalled = request(ride, "POST", new ReadableStream({
    start(controller) { controller.enqueue(fit.subarray(0, 4)); },
    cancel() { cancelled = true; },
  }));
  await new Promise(resolve => setImmediate(resolve));
  t.mock.timers.tick(15_000);
  const response = await stalled;
  assert.equal(response.status, 408);
  assert.equal(cancelled, true);
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
});

test("refuses an upload body over 10 MB", async t => {
  const { request, connect } = await fixture(t);
  await connect();
  const large = new Uint8Array(10 * 1024 * 1024 + 1);
  large.set(fit);
  assert.equal((await request(ride, "POST", large)).status, 413);
});

test("links an athlete with uploads on, honors opt-out, sends each saved ride once and disconnects", async t => {
  const { db, request, send, calls, connect } = await fixture(t);
  assert.equal((await send("/strava/connect", { method: "POST" })).status, 401);
  const callback = await connect();
  assert.equal((await send(callback)).status, 400);
  assert.deepEqual(await (await request("/strava")).json(), { connected: true, automatic: true, uploadsAvailable: true });
  assert.equal(Buffer.from(db.prepare("SELECT encrypted_tokens FROM strava_link").get().encrypted_tokens).includes("secret-refresh"), false);
  assert.equal((await request("/strava/automatic", "PUT", '{"enabled":false}')).status, 200);
  assert.equal((await request(ride, "POST", fit)).status, 409);
  assert.equal((await request("/strava/automatic", "PUT", '{"enabled":true}')).status, 200);
  assert.equal((await request(ride, "POST", "invalid file")).status, 400);
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  const upload = calls.filter(call => call.path === "/api/v3/uploads");
  assert.equal(upload.length, 1);
  assert.equal(upload[0].body.description, "Recorded with Spinbert");
  assert.equal(upload[0].body.name, undefined);
  assert.deepEqual(new Uint8Array(await upload[0].body.file.arrayBuffer()), fit);
  assert.deepEqual(await (await request(ride)).json(), { kind: "uploaded", activityId: "99" });
  assert.deepEqual(await (await request("/strava", "DELETE")).json(), { connected: false, automatic: false });
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_upload").get().count, 0);
  assert.equal(calls.at(-1).body.token, "secret-refresh-42");
});

test("wrong state and declined write scope never exchange a code", async t => {
  const { send, calls, begin } = await fixture(t);
  const denied = await begin("fixture-code", "read");
  const bad = "/strava/callback?code=fixture-code&scope=activity%3Awrite&state=wrong";
  assert.equal((await send(bad)).status, 400);
  const refusal = await send(denied);
  assert.equal(refusal.status, 403);
  assert.match(await refusal.text(), /<h1>Upload permission missing<\/h1>/);
  assert.deepEqual(calls, []);
});

test("webhook validates the challenge and clears every linked installation once Strava confirms the event", async t => {
  let deauthorized = false;
  let deleted = false;
  let statusGate, statusReached;
  const { request, send, connect, install, db, calls, settled } = await fixture(t, {
    async upstream(path, req, body) {
      if (path === "/api/v3/uploads/8") {
        statusReached?.();
        await statusGate;
      }
      if (path === "/oauth/token" && deauthorized && body.refresh_token === "secret-refresh-42") return new Response(null, { status: 400 });
      if (path === "/api/v3/uploads/8" && deleted) return new Response(null, { status: 404 });
    },
  });
  const second = await install();
  const sameAthlete = await install();
  const waiting = await install();
  const otherWaiting = await install();
  const waitingBody = confirmationBody(await send(await waiting.begin()));
  const otherBody = confirmationBody(await send(await otherWaiting.begin("43")));
  await connect();
  await second.connect("9223372036854775807");
  await sameAthlete.connect();
  for (const upload of [request, second.request, sameAthlete.request]) {
    assert.deepEqual(await (await upload(ride, "POST", fit)).json(), { kind: "processing" });
    assert.deepEqual(await (await upload(ride)).json(), { kind: "uploaded", activityId: "99" });
  }
  const validation = webhookPath + "?" + new URLSearchParams({
    "hub.mode": "subscribe", "hub.verify_token": webhookVerifyToken, "hub.challenge": "fixture",
  });
  assert.deepEqual(await (await send(validation)).json(), { "hub.challenge": "fixture" });
  const payload = { object_type: "athlete", aspect_type: "update", object_id: 42, owner_id: 42,
    subscription_id: 7, event_time: 1_800_000_000, updates: { authorized: false } };
  const post = event => send(webhookPath, { method: "POST", body: JSON.stringify(event) });
  const deliver = async event => {
    const response = await post(event);
    await settled();
    return response;
  };
  const log = t.mock.method(console, "error", () => {});
  const activityDeleted = { ...payload, object_type: "activity", aspect_type: "delete", object_id: 99 };
  const statusChecks = () => calls.filter(call => call.path === "/api/v3/uploads/8").length;
  const checked = statusChecks();
  let release;
  statusGate = new Promise(resolve => release = resolve);
  const reached = new Promise(resolve => statusReached = resolve);
  // The response must not wait for Strava, and a resend while the check runs must not call Strava again.
  assert.equal((await post(activityDeleted)).status, 200);
  await reached;
  assert.equal((await post(activityDeleted)).status, 200);
  assert.equal(statusChecks(), checked + 1);
  release();
  await settled();
  statusGate = statusReached = undefined;
  assert.equal(statusChecks(), checked + 1);
  assert.deepEqual(await (await request(ride)).json(), { kind: "uploaded", activityId: "99" });
  deleted = true;
  assert.equal((await deliver(activityDeleted)).status, 200);
  assert.deepEqual(await (await request(ride)).json(), { kind: "uncertain" });
  assert.deepEqual(await (await sameAthlete.request(ride)).json(), { kind: "uncertain" });
  assert.deepEqual(await (await second.request(ride)).json(), { kind: "uploaded", activityId: "99" });
  await deliver({ ...payload, subscription_id: 8 });
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_link").get().count, 3);
  const refreshes = () => calls.filter(call => call.body?.grant_type === "refresh_token").length;
  assert.equal((await deliver(payload)).status, 200);
  assert.equal(refreshes(), 1);
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_link").get().count, 3);
  assert.deepEqual(log.mock.calls.map(call => call.arguments),
    [["strava: ignored unconfirmed activity deletion"], ["strava: ignored unconfirmed deauthorization"]]);
  deauthorized = true;
  await deliver(payload);
  assert.equal((await (await request("/strava")).json()).connected, false);
  assert.equal((await (await sameAthlete.request("/strava")).json()).connected, false);
  assert.equal((await (await second.request("/strava")).json()).connected, true);
  assert.equal(db.prepare("SELECT COUNT(*) AS count FROM strava_upload").get().count, 1);
  assert.equal((await waiting.request("/strava/confirm", "POST", waitingBody)).status, 410);
  assert.equal((await otherWaiting.request("/strava/confirm", "POST", otherBody)).status, 200);
});

test("trusted proxy parsing rejects entries that would widen the trusted range", () => {
  const list = trustedProxies(" 10.1.0.0/16, ::1 ,192.168.0.7");
  assert.equal(list.check("10.1.2.3", "ipv4"), true);
  assert.equal(list.check("10.2.0.1", "ipv4"), false);
  assert.equal(list.check("192.168.0.8", "ipv4"), false);
  assert.equal(list.check("::1", "ipv6"), true);
  for (const entry of ["10.0.0.0/", "10.0.0.0/x", "10.0.0.0/33", "::/129", "10.0.0.0/8/1", "10.0.0.0/+8", "proxy", ""]) {
    assert.throws(() => trustedProxies(`127.0.0.1,${entry}`), { message: `Invalid SPINBERT_STRAVA_TRUSTED_PROXIES entry "${entry}".` });
  }
});

test("automatic upload cannot be enabled before webhook configuration", async t => {
  const { request, connect } = await fixture(t, { subscriptionId: undefined });
  await connect();
  assert.equal((await request("/strava/automatic", "PUT", '{"enabled":true}')).status, 409);
});

test("a rejected access token disconnects and clears the upload journal even without a webhook", async t => {
  const { request, connect, calls, install } = await fixture(t, {
    upstream: (path, req) => path === "/api/v3/uploads/8" && req.headers.get("authorization") === "Bearer secret-access-42"
      ? new Response(null, { status: 401 }) : undefined,
  });
  await connect();
  const second = await install();
  await second.connect("43");
  assert.deepEqual(await (await second.request(ride, "POST", fit)).json(), { kind: "processing" });
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  assert.equal((await request(ride)).status, 409);
  assert.deepEqual(await (await request("/strava")).json(), { connected: false, automatic: false, uploadsAvailable: true });
  assert.equal((await request(ride, "POST", fit)).status, 409);
  assert.equal(calls.filter(call => call.path === "/api/v3/uploads").length, 2);
  assert.deepEqual(await (await second.request(ride)).json(), { kind: "uploaded", activityId: "99" });
  await connect();
  assert.deepEqual(await (await request(ride)).json(), { kind: "not_uploaded" });
});

test("a refused refresh token clears the link and permits reconnecting", async t => {
  let now = 1_899_999_900_000;
  let refuseRefresh = false;
  const { request, connect } = await fixture(t, {
    now: () => now,
    upstream: path => path === "/oauth/token" && refuseRefresh
      ? new Response(null, { status: 400 }) : undefined,
  });
  await connect();
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  now = 1_900_000_000_000;
  refuseRefresh = true;
  const response = await request(ride);
  assert.equal(response.status, 409);
  assert.deepEqual(await response.json(), { error: "Upload access changed." });
  refuseRefresh = false;
  await connect();
  assert.deepEqual(await (await request(ride)).json(), { kind: "not_uploaded" });
});

test("disconnect clears the link when Strava refuses to revoke its token", async t => {
  const { request, connect } = await fixture(t, {
    upstream: path => path === "/oauth/revoke" ? new Response(null, { status: 401 }) : undefined,
  });
  await connect();
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  const response = await request("/strava", "DELETE");
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), { connected: false, automatic: false });
  await connect();
  assert.deepEqual(await (await request(ride)).json(), { kind: "not_uploaded" });
});

test("a delayed rejection from an old connection leaves a new connection intact", async t => {
  const started = Promise.withResolvers();
  const result = Promise.withResolvers();
  const { request, connect } = await fixture(t, {
    upstream: path => {
      if (path !== "/api/v3/uploads/8") return;
      started.resolve();
      return result.promise;
    },
  });
  await connect();
  assert.deepEqual(await (await request(ride, "POST", fit)).json(), { kind: "processing" });
  const check = request(ride);
  await started.promise;
  assert.equal((await request("/strava", "DELETE")).status, 200);
  await connect();
  result.resolve(new Response(null, { status: 401 }));
  assert.equal((await check).status, 502);
  assert.deepEqual(await (await request("/strava")).json(), { connected: true, automatic: true, uploadsAvailable: true });
});
