import test from "node:test";
import assert from "node:assert/strict";
import { registerWebhook } from "./register-webhook.mjs";

const env = { STRAVA_PUBLIC_ORIGIN: "https://spinbert.example", STRAVA_CLIENT_ID: "123",
  STRAVA_CLIENT_SECRET: "fixture", STRAVA_WEBHOOK_PATH_SECRET: "p".repeat(43), STRAVA_WEBHOOK_VERIFY_TOKEN: "v".repeat(43) };
const callback = env.STRAVA_PUBLIC_ORIGIN + "/webhooks/strava/" + env.STRAVA_WEBHOOK_PATH_SECRET;

test("checks the public challenge before creating a subscription and reuses it on retry", async () => {
  let existing = [];
  let creates = 0;
  const provider = async (url, init) => {
    const target = new URL(url);
    if (target.hostname === "spinbert.example") {
      assert.equal(target.searchParams.get("hub.verify_token"), env.STRAVA_WEBHOOK_VERIFY_TOKEN);
      return Response.json({ "hub.challenge": target.searchParams.get("hub.challenge") });
    }
    if (init.method !== "POST") return Response.json(existing);
    ++creates;
    const callbackUrl = init.body.get("callback_url");
    assert.equal(callbackUrl, callback);
    existing = [{ id: 42, callback_url: callbackUrl }];
    return Response.json({ id: 42 }, { status: 201 });
  };
  assert.equal(await registerWebhook(env, provider), "42");
  assert.equal(await registerWebhook(env, provider), "42");
  assert.equal(creates, 1);
});

test("leaves a different existing webhook intact", async () => {
  let requests = 0;
  await assert.rejects(registerWebhook(env, async () => {
    ++requests;
    return Response.json([{ id: 9, callback_url: "https://another.example/callback" }]);
  }), /different webhook/);
  assert.equal(requests, 1);
});
