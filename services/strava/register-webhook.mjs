import { pathToFileURL } from "node:url";

const subscriptions = "https://www.strava.com/api/v3/push_subscriptions";

// Returns only the ID. The callback path and Strava credentials stay in private configuration.
export async function registerWebhook(env, request = fetch) {
  const { STRAVA_PUBLIC_ORIGIN, STRAVA_CLIENT_ID, STRAVA_CLIENT_SECRET,
    STRAVA_WEBHOOK_PATH_SECRET, STRAVA_WEBHOOK_VERIFY_TOKEN } = env;
  const origin = new URL(STRAVA_PUBLIC_ORIGIN);
  if (origin.protocol !== "https:" || origin.href !== origin.origin + "/" ||
    !/^\d+$/.test(STRAVA_CLIENT_ID ?? "") || !STRAVA_CLIENT_SECRET ||
    !/^[A-Za-z0-9_-]{43,}$/.test(STRAVA_WEBHOOK_PATH_SECRET ?? "") ||
    !/^[A-Za-z0-9_-]{43,}$/.test(STRAVA_WEBHOOK_VERIFY_TOKEN ?? "")) throw new Error("Invalid webhook configuration.");
  const callback = new URL("/webhooks/strava/" + STRAVA_WEBHOOK_PATH_SECRET, origin);
  if (callback.href.length > 255) throw new Error("Webhook callback URL exceeds Strava's length limit.");
  const credentials = { client_id: STRAVA_CLIENT_ID, client_secret: STRAVA_CLIENT_SECRET };

  async function send(url, options) {
    let response;
    try { response = await request(url, { ...options, redirect: "error", signal: AbortSignal.timeout(12_000) }); }
    catch { throw new Error("Webhook request failed. Check the network and HTTPS endpoint."); }
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw new Error(`Webhook request returned HTTP ${response.status}.`);
    }
    try { return await response.json(); }
    catch { throw new Error("Webhook request returned invalid JSON."); }
  }

  const lookup = new URL(subscriptions);
  lookup.search = new URLSearchParams(credentials).toString();
  const existing = await send(lookup);
  if (!Array.isArray(existing) || existing.length > 1) throw new Error("Unexpected Strava subscription list.");
  if (existing.length && existing[0]?.callback_url !== callback.href) {
    throw new Error("This Strava app already has a different webhook. Its configuration was left intact.");
  }

  const probe = new URL(callback);
  probe.search = new URLSearchParams({
    "hub.mode": "subscribe", "hub.verify_token": STRAVA_WEBHOOK_VERIFY_TOKEN, "hub.challenge": "spinbert-preflight",
  }).toString();
  if ((await send(probe))?.["hub.challenge"] !== "spinbert-preflight") {
    throw new Error("The public endpoint did not echo the webhook challenge.");
  }

  const subscription = existing[0] ?? await send(subscriptions, {
    method: "POST",
    body: new URLSearchParams({ ...credentials, callback_url: callback.href, verify_token: STRAVA_WEBHOOK_VERIFY_TOKEN }),
  });
  if (!Number.isSafeInteger(subscription?.id) || subscription.id <= 0) throw new Error("Invalid Strava subscription ID.");
  return String(subscription.id);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { console.log(await registerWebhook(process.env)); }
  catch (error) {
    // Do not log a URL, response body, or stack trace containing private configuration.
    console.error(error instanceof TypeError ? "Invalid webhook configuration." : error.message);
    process.exitCode = 1;
  }
}
