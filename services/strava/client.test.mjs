import test from "node:test";
import assert from "node:assert/strict";
import { stravaClient } from "./client.ts";

const credentials = { clientId: "123", clientSecret: "fixture-secret" };
const expiry = 1_900_000_000;

test("OAuth requests only upload scope and refreshes or revokes server-side", async () => {
  const expected = [
    { path: "/oauth/token", form: { client_id: "123", client_secret: "fixture-secret", grant_type: "authorization_code", code: "fixture-code" },
      response: () => Response.json({ access_token: "access", refresh_token: "refresh", expires_at: expiry, scope: "activity:write", athlete: { id: 42 } }) },
    { path: "/oauth/token", form: { client_id: "123", client_secret: "fixture-secret", grant_type: "refresh_token", refresh_token: "refresh" },
      response: () => Response.json({ access_token: "new-access", refresh_token: "new-refresh", expires_at: expiry + 3600 }) },
    { path: "/oauth/revoke", form: { token: "new-refresh", token_type_hint: "refresh_token" },
      auth: "Basic " + btoa("123:fixture-secret"), response: () => new Response(null) },
  ];
  const observed = [];
  const client = stravaClient(credentials, async (url, init) => {
    const req = new Request(url, init);
    observed.push({
      path: new URL(req.url).pathname,
      method: req.method,
      redirect: req.redirect,
      auth: req.headers.get("authorization"),
      form: Object.fromEntries(await req.formData()),
    });
    return expected[observed.length - 1].response();
  });
  const callback = "https://spinbert.example/strava/callback";
  const authorize = client.authorizationUrl(callback, "fixture-state");
  assert.equal(authorize.origin + authorize.pathname, "https://www.strava.com/oauth/authorize");
  assert.deepEqual(Object.fromEntries(authorize.searchParams), {
    client_id: "123", response_type: "code", redirect_uri: callback, scope: "activity:write", state: "fixture-state",
  });
  assert.deepEqual(await client.exchange("fixture-code"), {
    accessToken: "access", refreshToken: "refresh", expiresAt: expiry, scopes: ["activity:write"], athleteId: "42",
  });
  assert.deepEqual(await client.refresh("refresh"), {
    accessToken: "new-access", refreshToken: "new-refresh", expiresAt: expiry + 3600,
  });
  await client.revoke("new-refresh");
  assert.deepEqual(observed, expected.map(({ path, form, auth }) => ({
    path, form, auth: auth ?? null, method: "POST", redirect: "error",
  })));
});

test("OAuth prefers a valid athlete id_str and falls back to the exact numeric id", async () => {
  const cases = [
    ['{"id":9007199254740993,"id_str":"9007199254740993"}', "9007199254740993"],
    ['{"id":9007199254740992,"id_str":"9007199254740993"}', "9007199254740993"],
    ['{"id":9007199254740993}', "9007199254740993"],
    ['{"id":9007199254740993,"id_str":"invalid"}', "9007199254740993"],
  ];
  for (const [athlete, athleteId] of cases) {
    const client = stravaClient(credentials, async () => new Response(
      `{"access_token":"access","refresh_token":"refresh","expires_at":${expiry},"athlete":${athlete}}`,
    ));
    assert.equal((await client.exchange("fixture-code")).athleteId, athleteId, athlete);
  }
});

test("sends the exact selected FIT as a virtual trainer ride and checks the same upload ID", async () => {
  const fitBytes = Uint8Array.of(0, 1, 127, 255);
  const requests = [];
  const client = stravaClient(credentials, async (url, init) => {
    requests.push(new Request(url, init));
    return requests.length === 1
      ? Response.json({ id_str: "123456", activity_id: null, error: null }, { status: 201 })
      : new Response('{"id":123456,"activity_id":9223372036854775807,"error":null}');
  });
  assert.deepEqual(await client.submit("token", "spinbert-fixture", new Blob([fitBytes])), { kind: "processing", uploadId: "123456" });
  assert.deepEqual(await client.status("token", "123456"), {
    kind: "uploaded", uploadId: "123456", activityId: "9223372036854775807",
  });
  const [post, status] = requests;
  assert.equal(post.method, "POST");
  assert.equal(post.url, "https://www.strava.com/api/v3/uploads");
  assert.equal(post.headers.get("authorization"), "Bearer token");
  const form = await post.formData();
  assert.deepEqual([...form.keys()], ["data_type", "trainer", "sport_type", "description", "external_id", "file"]);
  assert.equal(form.get("data_type"), "fit");
  assert.equal(form.get("trainer"), "1");
  assert.equal(form.get("sport_type"), "VirtualRide");
  assert.equal(form.get("description"), "Recorded with Spinbert");
  assert.equal(form.get("external_id"), "spinbert-fixture");
  assert.equal(form.get("file").name, "activity.fit");
  assert.deepEqual(new Uint8Array(await form.get("file").arrayBuffer()), fitBytes);
  assert.equal(status.method, "GET");
  assert.equal(status.url, "https://www.strava.com/api/v3/uploads/123456");
});

test("separates rejection, rate limiting and an ambiguous submission without replay", async () => {
  const fit = new Blob(["fixture"]);
  let attempts = 0;
  const client = stravaClient(credentials, async () => {
    ++attempts;
    if (attempts === 1) return Response.json({ id_str: "123", error: "<b>duplicate</b>", activity_id: null });
    if (attempts === 2) return new Response("sensitive provider detail", { status: 429, headers: { "retry-after": "60" } });
    if (attempts === 3) throw new Error("sensitive transport detail");
    return Response.json({ id_str: "456", error: null, activity_id: null });
  });
  assert.deepEqual(await client.submit("token", "stable", fit), { kind: "rejected", uploadId: "123" });
  await assert.rejects(client.submit("token", "stable", fit), {
    kind: "http", status: 429, retryAfter: "60", message: "Strava responded with HTTP 429.",
  });
  await assert.rejects(client.submit("token", "stable", fit), { kind: "unknown_response", message: "Strava's response could not be verified." });
  assert.equal(attempts, 3);
  await assert.rejects(client.status("token", "123"), { kind: "unknown_response" });
  await assert.rejects(client.status("token", "123/456"), TypeError);
  assert.equal(attempts, 4);
});
