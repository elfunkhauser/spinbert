import { createCipheriv, createDecipheriv, createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { BlockList, isIP, isIPv4, isIPv6 } from "node:net";
import { isId, StravaError } from "./client.ts";
import { stravaUploads } from "./uploads.mjs";

export function logStravaError(cause) {
  console.error("strava:", cause?.name, cause?.code ?? "");
}

const randomToken = () => randomBytes(32).toString("base64url");
const digest = value => createHash("sha256").update(value).digest();
const browserHeaders = { "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" };
const json = (data, status = 200, headers = {}) =>
  Response.json(data, { status, headers: { ...browserHeaders, ...headers } });
const error = (message, status) => json({ error: message }, status);
const refusedToken = cause => cause instanceof StravaError && [400, 401].includes(cause.status);
const writeScope = scope => scope.split(/[ ,]+/).includes("activity:write");
const callbackPath = "/strava/callback";
const registrationWindowMs = 60 * 60_000;
const globalRegistrationLimit = 100;
const athleteWindowMs = 15 * 60_000;
const dayMs = 24 * 60 * 60_000;
const maxConcurrentUploads = 4;
// [per 15 minutes, per day] for each athlete. The desktop polls a processing upload every 15 s, and Strava
// usually finishes within a minute, so one ride costs one upload and a few polls.
// Filling the app's 15-minute budget (80) takes 80 / (3 + 8) -> 8 athletes; filling its day (800) takes
// 800 / (15 + 45) -> 14 athletes, each with its own Strava account.
const athleteLimits = { POST: [3, 15], GET: [8, 45] };
// Each webhook confirmation is one Strava call per linked installation. Webhooks are unsigned, so a forged flood
// needs the path secret and 800 / 12 -> 67 linked athlete IDs to fill the app's day (80 / 6 -> 14 for 15 minutes).
const webhookLimits = [6, 12];
const tooManyRequests = retry =>
  json({ error: "Too many Strava requests. Try again later." }, 429, { "Retry-After": String(retry) });

// Counts a request in every [windows, key, duration, limit] window only when all of them have room,
// so a request refused by one window does not use up the others.
function retryAfter(timestamp, limits) {
  const counted = limits.map(([windows, key, duration, limit]) => {
    let window = windows.get(key);
    if (!window || window.expiresAt <= timestamp) {
      window = { count: 0, expiresAt: timestamp + duration };
      windows.set(key, window);
    }
    return [window, limit];
  });
  const full = counted.find(([window, limit]) => window.count >= limit)?.[0];
  if (full) return Math.ceil((full.expiresAt - timestamp) / 1000);
  for (const [window] of counted) window.count++;
  return 0;
}

// Comma-separated addresses or CIDRs. Forwarded headers require explicit proxy trust.
export function trustedProxies(value) {
  if (!value) return undefined;
  const list = new BlockList();
  for (const entry of value.split(",")) {
    const [address, prefix, extra] = entry.trim().split("/");
    const type = isIPv6(address) ? "ipv6" : isIPv4(address) ? "ipv4" : undefined;
    const max = type === "ipv6" ? 128 : 32;
    // Number("") is 0, so an empty prefix would otherwise trust every peer of that family.
    const bits = prefix === undefined ? max : /^\d+$/.test(prefix) ? Number(prefix) : NaN;
    if (!type || extra !== undefined || !(bits <= max)) {
      throw new Error(`Invalid SPINBERT_STRAVA_TRUSTED_PROXIES entry "${entry.trim()}".`);
    }
    list.addSubnet(address, bits, type);
  }
  return list;
}

function registrationKey(address) {
  if (!isIPv6(address)) return address;
  const ip = address.split("%", 1)[0];
  const normalized = new URL(`http://[${ip}]`).hostname.slice(1, -1);
  if (/^::ffff:[0-9a-f]+:[0-9a-f]+$/.test(normalized)) return normalized;
  const [left, right] = normalized.split("::");
  const hextets = left ? left.split(":") : [];
  if (right !== undefined) {
    const tail = right ? right.split(":") : [];
    hextets.push(...Array(8 - hextets.length - tail.length).fill("0"), ...tail);
  }
  return hextets.slice(0, 4).join(":");
}

function athleteKey(value) {
  if (!isId(value)) return null;
  const id = BigInt(value);
  return id <= 9223372036854775807n ? id : null;
}

function connectionPage(title, message, status) {
  return new Response(`<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="theme-color" content="#10172e">
  <title>${title} | Spinbert</title>
  <style>
    :root {
      color-scheme: dark;
      --background: #10172e;
      --text: #10172e;
      --muted: #493b28;
      --sun: #ffc93c;
      font-family: system-ui, sans-serif;
      background: var(--background);
    }
    body {
      display: grid;
      min-height: 100vh;
      min-height: 100svh;
      margin: 0;
      padding: 1rem;
      box-sizing: border-box;
      place-items: center;
      background: radial-gradient(ellipse at 50% 0%, #2b2238, transparent 65%);
    }
    .brand-panel {
      box-sizing: border-box;
      width: min(100%, 35rem);
      padding: clamp(1.5rem, 7vw, 3.75rem);
      border-radius: 1.5rem;
      background: var(--sun);
      color: var(--text);
      box-shadow: 0 24px 65px rgb(0 0 0 / .25);
    }
    .brand-mark {
      display: block;
      width: 3.5rem;
      height: auto;
      margin-bottom: 1.5rem;
    }
    .eyebrow {
      margin: 0;
      font-size: .8rem;
      font-weight: 750;
      letter-spacing: .15em;
      text-transform: uppercase;
    }
    h1 {
      margin: .45rem 0 1rem;
      font-size: clamp(2.15rem, 7vw, 3.5rem);
      line-height: 1.05;
      letter-spacing: -.045em;
    }
    .description {
      margin: 0;
      color: var(--muted);
      font-size: 1.05rem;
      line-height: 1.65;
    }
    strong { color: var(--text); }
  </style>
</head>
<body>
  <main class="brand-panel">
    <svg xmlns="http://www.w3.org/2000/svg" class="brand-mark" width="56" height="56" aria-hidden="true" viewBox="0 0 256 256">
      <rect width="256" height="256" rx="57" fill="#ffc93c"/>
      <g transform="translate(128 128) rotate(-10) scale(0.94) translate(-128 -128)">
        <circle cx="128" cy="128" r="106" fill="#ffffff"/>
        <circle cx="128" cy="128" r="84" fill="none" stroke="#2a2f3a" stroke-width="10"/>
        <circle cx="128" cy="128" r="84" fill="none" stroke="#ff7a59" stroke-width="4" stroke-dasharray="50 213.9" transform="rotate(20 128 128)"/>
        <circle cx="128" cy="128" r="91" fill="none" stroke="#d9b38c" stroke-width="3"/>
        <circle cx="128" cy="128" r="96" fill="none" stroke="#1d2b53" stroke-width="8"/>
        <circle cx="128" cy="128" r="76" fill="#ff7a59"/>
        <rect x="96" y="98" width="18" height="30" rx="9" fill="#1d2b53"/>
        <rect x="142" y="98" width="18" height="30" rx="9" fill="#1d2b53"/>
        <path d="M102 150 Q128 172 154 150" fill="none" stroke="#1d2b53" stroke-width="10" stroke-linecap="round"/>
      </g>
    </svg>
    <p class="eyebrow">Spinbert × Strava</p>
    <h1>${title}</h1>
    <p class="description">${message}</p>
  </main>
</body>
</html>`, {
    status,
    headers: {
      ...browserHeaders,
      "Content-Type": "text/html; charset=utf-8",
      "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
      "X-Content-Type-Options": "nosniff",
    },
  });
}

function oauthFlows(now) {
  const installations = new Map();
  const tokens = new Map();

  function drop(flow) {
    if (!flow || installations.get(flow.installationId) !== flow) return;
    installations.delete(flow.installationId);
    tokens.delete(flow.tokenHash);
  }

  return {
    exchanging: id => installations.get(id)?.stage === "exchanging",
    issue(installationId, details) {
      drop(installations.get(installationId));
      const token = randomToken();
      const tokenHash = digest(token).toString("hex");
      const flow = { ...details, installationId, tokenHash, expiresAt: now() + 5 * 60_000 };
      installations.set(installationId, flow);
      tokens.set(tokenHash, flow);
      return token;
    },
    active(token, stage) {
      const flow = tokens.get(digest(token).toString("hex"));
      if (flow?.stage === stage && flow.expiresAt > now()) return flow;
    },
    drop,
    dropInstallation: id => drop(installations.get(id)),
    dropMatching(predicate) {
      for (const flow of installations.values()) if (predicate(flow)) drop(flow);
    },
  };
}

export function stravaService({ db, client, publicOrigin, encryptionKey,
  webhookPath, webhookVerifyToken, subscriptionId, trustedProxies, now = Date.now }) {
  const origin = new URL(publicOrigin);
  if (origin.protocol !== "https:" || origin.href !== origin.origin + "/" ||
    encryptionKey?.length !== 32 ||
    !/^\/webhooks\/strava\/[A-Za-z0-9_-]{43,}$/.test(webhookPath ?? "") ||
    !/^[A-Za-z0-9_-]{43,}$/.test(webhookVerifyToken ?? "") ||
    (subscriptionId != null && !isId(subscriptionId))) throw new Error("Invalid Strava service configuration.");
  const callback = new URL(callbackPath, origin).href;
  let uploads;
  db.exec("BEGIN IMMEDIATE");
  try {
    db.exec(`CREATE TABLE IF NOT EXISTS strava_installation (
      id TEXT PRIMARY KEY,
      token_hash BLOB NOT NULL UNIQUE,
      created_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS strava_link (
      installation_id TEXT PRIMARY KEY REFERENCES strava_installation(id),
      athlete_id INTEGER NOT NULL,
      generation TEXT NOT NULL,
      linked_at INTEGER NOT NULL,
      automatic INTEGER NOT NULL CHECK (automatic IN (0, 1)),
      encrypted_tokens BLOB NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS strava_link_athlete ON strava_link(athlete_id);
    CREATE INDEX IF NOT EXISTS strava_installation_created_at ON strava_installation(created_at)`);
    if (!db.prepare("PRAGMA table_info(strava_installation)").all().some(column => column.name === "linked_once")) {
      db.exec(`ALTER TABLE strava_installation ADD COLUMN linked_once INTEGER NOT NULL DEFAULT 0;
        UPDATE strava_installation SET linked_once = 1 WHERE id IN (SELECT installation_id FROM strava_link)`);
    }
    db.exec(`CREATE TRIGGER IF NOT EXISTS strava_installation_linked AFTER INSERT ON strava_link
      BEGIN
        UPDATE strava_installation SET linked_once = 1 WHERE id = NEW.installation_id;
      END`);
    uploads = stravaUploads(db, client, now);
    db.exec("COMMIT");
  } catch (cause) {
    db.exec("ROLLBACK");
    throw cause;
  }
  const register = db.prepare("INSERT INTO strava_installation (id, token_hash, created_at) VALUES (?, ?, ?)");
  // Registrations outlive this window, so their timestamps also track the budget across restarts.
  const registrationBudgetUsed = db.prepare("SELECT 1 FROM strava_installation WHERE created_at > ? LIMIT 1 OFFSET ?");
  const expireRegistrations = db.prepare("DELETE FROM strava_installation WHERE created_at <= ? AND linked_once = 0 RETURNING id");
  const authenticate = db.prepare("SELECT id FROM strava_installation WHERE token_hash = ?");
  const read = db.prepare("SELECT CAST(athlete_id AS TEXT) AS athlete_id, generation, automatic, encrypted_tokens FROM strava_link WHERE installation_id = ?");
  const insert = db.prepare("INSERT INTO strava_link VALUES (?, ?, ?, ?, 1, ?)");
  const replace = db.prepare("UPDATE strava_link SET encrypted_tokens = ? WHERE installation_id = ? AND generation = ?");
  const setAutomatic = db.prepare("UPDATE strava_link SET automatic = ? WHERE installation_id = ? AND generation = ?");
  const remove = db.prepare("DELETE FROM strava_link WHERE installation_id = ?");
  const athleteLinks = db.prepare("SELECT installation_id FROM strava_link WHERE athlete_id = ? AND linked_at / 1000 <= ?");
  const registrations = new Map();
  // shortcut: per-process limit, move to the DB if the service ever runs more than one replica
  const athleteRequests = new Map();
  const appRequests = new Map();
  const uploading = new Set();
  const oauth = oauthFlows(now);
  const refreshes = new Map();
  const disconnecting = new Map();
  // Stays below Strava's default app read quota (100 per 15 minutes, 1,000 per day), which status polls count against.
  // Strava resets at each quarter hour and at midnight UTC, so these windows end there too.
  const appBudget = timestamp => [
    [appRequests, "window", athleteWindowMs - timestamp % athleteWindowMs, 80],
    [appRequests, "day", dayMs - timestamp % dayMs, 800],
  ];

  function seal(tokens) {
    const iv = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", encryptionKey, iv);
    const data = Buffer.concat([cipher.update(JSON.stringify(tokens)), cipher.final()]);
    return Buffer.concat([iv, cipher.getAuthTag(), data]);
  }
  function unseal(bytes) {
    const decipher = createDecipheriv("aes-256-gcm", encryptionKey, bytes.subarray(0, 12));
    decipher.setAuthTag(bytes.subarray(12, 28));
    return JSON.parse(Buffer.concat([decipher.update(bytes.subarray(28)), decipher.final()]));
  }
  function clear(installationIds) {
    db.exec("BEGIN IMMEDIATE");
    try {
      for (const installationId of installationIds) {
        uploads.clear(installationId);
        remove.run(installationId);
      }
      db.exec("COMMIT");
    } catch (cause) {
      db.exec("ROLLBACK");
      throw cause;
    }
  }
  // `confirm` refreshes even an unexpired token, so Strava itself says whether the athlete still authorizes Spinbert.
  async function access(installationId, link, confirm = false) {
    const tokens = unseal(link.encrypted_tokens);
    if (!confirm && tokens.expiresAt * 1000 > now() + 60_000) return tokens.accessToken;
    const refresh = refreshes.get(installationId);
    if (refresh?.generation === link.generation) return refresh.request;
    // A slow refresh must not write old tokens into a newer link.
    const request = client.refresh(tokens.refreshToken).then(result => {
      if (!replace.run(seal(result), installationId, link.generation).changes) return null;
      return result.accessToken;
    }, cause => {
      if (!refusedToken(cause)) throw cause;
      if (read.get(installationId)?.generation === link.generation) clear([installationId]);
      return null;
    });
    const current = { generation: link.generation, request };
    refreshes.set(installationId, current);
    void request.finally(() => {
      if (refreshes.get(installationId) === current) refreshes.delete(installationId);
    }).catch(() => {});
    return request;
  }

  function confirmationBudget(athleteId) {
    const timestamp = now();
    return !retryAfter(timestamp, [
      [athleteRequests, `webhook ${athleteId}`, athleteWindowMs, webhookLimits[0]],
      [athleteRequests, `webhook day ${athleteId}`, dayMs - timestamp % dayMs, webhookLimits[1]],
      ...appBudget(timestamp),
    ]);
  }

  // Strava does not sign webhooks, so each event only prompts a check with Strava before state is dropped.
  async function deauthorize(athleteId, eventTime) {
    const links = athleteLinks.all(athleteId, eventTime);
    for (const { installation_id } of links) {
      const link = read.get(installation_id);
      // A refused refresh clears exactly that link. One accepted refresh confirms the athlete, and refreshing the
      // others could rotate the refresh token Strava shares across installations and make theirs look refused.
      if (link && confirmationBudget(athleteId) && await access(installation_id, link, true)) break;
    }
    if (!links.length) return;
    if (athleteLinks.all(athleteId, eventTime).length) console.error("strava: ignored unconfirmed deauthorization");
    else oauth.dropMatching(flow => flow.athlete === athleteId);
  }

  async function forgetActivity(athleteId, eventTime, activityId) {
    const upload = uploads.uploadedActivity(athleteId, eventTime, activityId);
    const link = upload && read.get(upload.installation_id);
    if (!link || !confirmationBudget(athleteId)) return;
    const accessToken = await access(upload.installation_id, link);
    if (!accessToken) return;
    if (await uploads.activityExists(accessToken, upload.upload_id, activityId)) {
      console.error("strava: ignored unconfirmed activity deletion");
    } else {
      uploads.forgetActivity(athleteId, eventTime, activityId);
    }
  }

  // Strava wants a 2xx within 2 s and resends late events, so confirmations run after the response; a resend while one
  // is still running joins it instead of spending the Strava budget again.
  const confirmations = new Map();
  function confirmInBackground(key, task) {
    if (confirmations.has(key)) return;
    confirmations.set(key, task().catch(() => console.error("strava: webhook confirmation failed"))
      .finally(() => confirmations.delete(key)));
  }

  async function handle(request, remoteAddress) {
    const url = new URL(request.url);
    const { pathname } = url;
    const { method } = request;
    if (pathname === webhookPath) {
      if (method === "GET") {
        const token = url.searchParams.get("hub.verify_token") ?? "";
        const challenge = url.searchParams.get("hub.challenge");
        if (url.searchParams.get("hub.mode") !== "subscribe" || !challenge || challenge.length > 256 ||
          !timingSafeEqual(digest(token), digest(webhookVerifyToken))) return error("Webhook verification denied.", 403);
        return json({ "hub.challenge": challenge });
      }
      if (method === "POST" && subscriptionId) {
        const event = await readJson(request, 8192,
          (key, value, context) => ["owner_id", "object_id", "subscription_id"].includes(key) && typeof value === "number" ? context.source : value);
        const athleteId = athleteKey(event?.owner_id);
        if (athleteId && event.subscription_id === subscriptionId && Number.isSafeInteger(event.event_time)) {
          if (event.object_type === "athlete" && event.object_id === event.owner_id && event.aspect_type === "update" &&
            [false, "false"].includes(event.updates?.authorized)) {
            confirmInBackground(`${athleteId} athlete`, () => deauthorize(athleteId, event.event_time));
          }
          if (event.object_type === "activity" && event.aspect_type === "delete" && isId(event.object_id)) {
            confirmInBackground(`${athleteId} activity ${event.object_id}`,
              () => forgetActivity(athleteId, event.event_time, event.object_id));
          }
        }
        return json({ received: true });
      }
      return error("Webhook unavailable.", 404);
    }
    if (pathname === callbackPath && method === "GET") {
      const expiredConnection = () =>
        connectionPage("This link has expired", "Return to Spinbert and select <strong>Connect with Strava</strong> to try again.", 400);
      const connection = oauth.active(url.searchParams.get("state") ?? "", "pending");
      if (!connection) return expiredConnection();
      const { installationId } = connection;
      const code = url.searchParams.get("code");
      if (url.searchParams.has("error") || !code || code.length > 2048 || !writeScope(url.searchParams.get("scope") ?? "")) {
        oauth.drop(connection);
        return connectionPage("Upload permission missing", "Return to Spinbert to try again and allow Strava activity uploads.", 403);
      }
      connection.stage = "exchanging";
      try {
        const { scopes, athleteId, ...tokens } = await client.exchange(code);
        if (!oauth.exchanging(installationId)) return expiredConnection();
        const athlete = athleteKey(athleteId);
        if (!athlete || !scopes.includes("activity:write")) {
          await client.revoke(tokens.refreshToken);
          return connectionPage("Couldn’t connect to Strava", "Return to Spinbert and try again with Strava activity uploads allowed.", 403);
        }
        const confirm = oauth.issue(installationId, { stage: "confirming", athlete, tokens });
        const location = `${connection.returnUrl}?confirm=${confirm}`;
        return new Response(null, { status: 303, headers: { ...browserHeaders, Location: location } });
      } catch {
        return connectionPage("Couldn’t confirm the connection", "Return to Spinbert to check your Strava connection.", 502);
      } finally {
        oauth.drop(connection);
      }
    }
    if (pathname === "/strava/installations" && method === "POST") {
      await boundedBody(request, 0);
      // Only the last entry comes from the nearest proxy; earlier entries are client-supplied.
      const trusted = remoteAddress && trustedProxies?.check(remoteAddress, isIPv6(remoteAddress) ? "ipv6" : "ipv4");
      const forwarded = trusted ? request.headers.get("x-forwarded-for")?.split(",").at(-1).trim() ?? "" : "";
      const clientAddress = isIP(forwarded) && !forwarded.includes("%") ? forwarded : remoteAddress;
      const timestamp = now();
      if (registrationBudgetUsed.get(timestamp - registrationWindowMs, globalRegistrationLimit - 1) ||
        retryAfter(timestamp, [[registrations, registrationKey(clientAddress), registrationWindowMs, 20]])) {
        return error("Too many installation registrations.", 429);
      }
      const token = randomToken();
      register.run(randomUUID(), digest(token), timestamp);
      return json({ token }, 201);
    }
    const token = request.headers.get("authorization")?.match(/^Bearer ([A-Za-z0-9_-]{43,})$/)?.[1];
    const tokenHash = token && digest(token);
    const installationId = tokenHash && authenticate.get(tokenHash)?.id;
    if (!installationId) return error("Unauthorized.", 401);

    if (pathname === "/strava/connect" && method === "POST") {
      const body = await boundedBody(request, 64);
      if (!authenticate.get(tokenHash)) return error("Unauthorized.", 401);
      const destination = body.length ? JSON.parse(new TextDecoder().decode(body)) : {};
      if (!destination || typeof destination !== "object" || Array.isArray(destination)) return error("Invalid sign-in destination.", 400);
      const keys = Object.keys(destination);
      if (!keys.length) return error("Update Spinbert to connect Strava.", 426);
      if (keys.length !== 1) return error("Invalid sign-in destination.", 400);
      const { port, mobile } = destination;
      if (mobile !== true && (!Number.isInteger(port) || port < 1024 || port > 65535)) return error("Invalid sign-in destination.", 400);
      const returnUrl = mobile === true ? "spinbert://strava/complete" : `http://127.0.0.1:${port}/strava/complete`;
      if (read.get(installationId) || oauth.exchanging(installationId)) return error("Finish the current Strava connection first.", 409);
      const state = oauth.issue(installationId, { stage: "pending", returnUrl });
      return json({ authorizationUrl: client.authorizationUrl(callback, state).href });
    }
    if (pathname === "/strava/confirm" && method === "POST") {
      const confirm = (await readJson(request, 128))?.confirm;
      if (!authenticate.get(tokenHash)) return error("Unauthorized.", 401);
      if (typeof confirm !== "string") return error("Invalid confirmation.", 400);
      const flow = oauth.active(confirm, "confirming");
      if (!flow) return error("This confirmation has expired.", 410);
      if (flow.installationId !== installationId) return error("This confirmation belongs to another installation.", 403);
      insert.run(installationId, flow.athlete, randomToken(), now(), seal(flow.tokens));
      oauth.drop(flow);
      return json({ connected: true, automatic: true });
    }
    const link = read.get(installationId);
    if (pathname === "/strava" && method === "GET") {
      return json({ connected: !!link, automatic: link?.automatic === 1, uploadsAvailable: !!subscriptionId });
    }
    if (!link) return error("Connect Strava first.", 409);
    if (disconnecting.get(installationId) === link.generation) return error("Strava is disconnecting.", 409);
    if (pathname === "/strava" && method === "DELETE") {
      setAutomatic.run(0, installationId, link.generation);
      disconnecting.set(installationId, link.generation);
      try {
        const refresh = refreshes.get(installationId);
        const current = refresh?.generation === link.generation ? refresh.request : null;
        if (current) await current.catch(() => {});
        const latest = read.get(installationId);
        if (latest?.generation === link.generation) {
          await client.revoke(unseal(latest.encrypted_tokens).refreshToken).catch(cause => {
            if (!refusedToken(cause)) throw cause;
          });
          if (read.get(installationId)?.generation === link.generation) clear([installationId]);
        }
      } finally {
        if (disconnecting.get(installationId) === link.generation) disconnecting.delete(installationId);
      }
      const latest = read.get(installationId);
      return json({ connected: !!latest, automatic: latest?.automatic === 1 });
    }
    if (pathname === "/strava/automatic" && method === "PUT") {
      const settings = await readJson(request, 128);
      if (typeof settings?.enabled !== "boolean") return error("Invalid upload preference.", 400);
      if (settings.enabled && !subscriptionId) return error("Strava uploads are unavailable until the webhook is configured.", 409);
      if (disconnecting.get(installationId) === link.generation ||
        !setAutomatic.run(Number(settings.enabled), installationId, link.generation).changes) return error("Connect Strava first.", 409);
      return json({ automatic: settings.enabled });
    }
    const rideId = pathname.match(/^\/strava\/rides\/([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})$/)?.[1];
    if (!rideId || !["POST", "GET"].includes(method)) return error("Not found.", 404);
    if (method === "GET") {
      const status = uploads.status(installationId, rideId);
      if (status.kind !== "processing") return json(status);
    }
    if (method === "POST" && (!link.automatic || !subscriptionId)) return error("Automatic Strava uploads are off.", 409);
    if (method === "POST" && (uploading.has(installationId) || uploading.size >= maxConcurrentUploads)) return tooManyRequests(1);
    const timestamp = now();
    const [perWindow, perDay] = athleteLimits[method];
    const retry = retryAfter(timestamp, [
      [athleteRequests, `${method} ${link.athlete_id}`, athleteWindowMs, perWindow],
      [athleteRequests, `${method} day ${link.athlete_id}`, dayMs - timestamp % dayMs, perDay],
      ...appBudget(timestamp),
    ]);
    if (retry) return tooManyRequests(retry);
    if (method === "POST") uploading.add(installationId);
    try {
      return await transfer(request, method, installationId, rideId, link);
    } finally {
      if (method === "POST") uploading.delete(installationId);
    }
  }

  async function transfer(request, method, installationId, rideId, link) {
    const bytes = method === "POST" ? await boundedBody(request, 10 * 1024 * 1024) : null;
    if (bytes && (bytes.length < 14 || new TextDecoder().decode(bytes.subarray(8, 12)) !== ".FIT")) {
      return error("Expected a FIT Activity file.", 400);
    }
    const active = read.get(installationId);
    if (active?.generation !== link.generation) return error("Connect Strava first.", 409);
    const accessToken = await access(installationId, active);
    const latest = read.get(installationId);
    if (!accessToken || latest?.generation !== link.generation || disconnecting.get(installationId) === link.generation ||
      (bytes && !latest.automatic)) return error("Upload access changed.", 409);
    try {
      return json(bytes ? await uploads.submit({ installationId, rideId, accessToken, fit: new Blob([bytes]) })
        : await uploads.refresh({ installationId, rideId, accessToken }));
    } catch (cause) {
      if (cause instanceof StravaError && cause.status === 401) {
        const current = read.get(installationId);
        if (current?.generation === link.generation && unseal(current.encrypted_tokens).accessToken === accessToken) {
          clear([installationId]);
          return error("Connect Strava first.", 409);
        }
      }
      throw cause;
    }
  }

  return {
    expire() {
      uploads.expire();
      const timestamp = now();
      for (const { id } of expireRegistrations.iterate(timestamp - dayMs)) oauth.dropInstallation(id);
      for (const entries of [registrations, athleteRequests, appRequests]) {
        for (const [key, entry] of entries) if (entry.expiresAt <= timestamp) entries.delete(key);
      }
      // Revoking an expired confirmation would also disconnect other installations for that athlete.
      oauth.dropMatching(flow => flow.stage !== "exchanging" && flow.expiresAt <= timestamp);
    },
    // Resolves once the webhook confirmations running now have finished; tests use it instead of sleeping.
    settled: () => Promise.all(confirmations.values()),
    async handle(request, remoteAddress) {
      try { return await handle(request, remoteAddress); }
      catch (cause) {
        if (cause instanceof RangeError) return error("Request body is too large.", 413);
        if (cause instanceof SyntaxError) return error("Invalid request.", 400);
        if (cause?.name === "TimeoutError") return error("Request body took too long.", 408);
        if (cause instanceof StravaError && cause.status === 429) {
          return json({ error: "Strava rate limit reached." }, 429, cause.retryAfter ? { "Retry-After": cause.retryAfter } : {});
        }
        if (!(cause instanceof StravaError)) logStravaError(cause);
        return error("Strava operation could not be confirmed.", 502);
      }
    },
  };
}

async function readJson(request, limit, reviver) {
  return JSON.parse(new TextDecoder().decode(await boundedBody(request, limit)), reviver);
}

// A slow sender must not hold an upload slot: 10 MB in 15 s needs about 5.3 Mbit/s,
// and a long FIT ride (about 17 bytes per second of riding) stays far below that size.
async function boundedBody(request, limit) {
  if (Number(request.headers.get("content-length")) > limit) throw new RangeError();
  if (!request.body) return Buffer.alloc(0);
  const chunks = [];
  let bytes = 0;
  let expired = false;
  const reader = request.body.getReader();
  // Cancelling ends the pending read, which a stalled sender would otherwise never finish.
  const timer = setTimeout(() => {
    expired = true;
    reader.cancel().catch(() => {});
  }, 15_000);
  try {
    for (let chunk; !(chunk = await reader.read()).done;) {
      bytes += chunk.value.byteLength;
      if (bytes > limit) throw new RangeError();
      chunks.push(chunk.value);
    }
    if (expired) throw new DOMException("Request body timed out.", "TimeoutError");
  } catch (cause) {
    await reader.cancel().catch(() => {});
    throw cause;
  } finally {
    clearTimeout(timer);
    reader.releaseLock();
  }
  return Buffer.concat(chunks, bytes);
}
