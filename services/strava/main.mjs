import { createServer } from "node:http";
import { Readable } from "node:stream";
import { DatabaseSync } from "node:sqlite";
import { stravaClient } from "./client.ts";
import { logStravaError, stravaService, trustedProxies } from "./service.mjs";

function required(name) {
  const value = process.env[name];
  if (!value) throw new Error(`Missing ${name}.`);
  return value;
}

const publicOrigin = required("STRAVA_PUBLIC_ORIGIN");
const host = process.env.SPINBERT_STRAVA_HOST ?? "127.0.0.1";
const port = Number(process.env.SPINBERT_STRAVA_PORT ?? process.env.PORT ?? 8787);
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid Spinbert Strava port.");
process.umask(0o077);
const db = new DatabaseSync(required("SPINBERT_STRAVA_DATABASE"));
db.exec("PRAGMA secure_delete = ON");
const service = stravaService({
  db, publicOrigin,
  client: stravaClient({ clientId: required("STRAVA_CLIENT_ID"), clientSecret: required("STRAVA_CLIENT_SECRET") }),
  encryptionKey: Buffer.from(required("SPINBERT_STRAVA_ENCRYPTION_KEY"), "base64url"),
  webhookPath: `/webhooks/strava/${required("STRAVA_WEBHOOK_PATH_SECRET")}`,
  webhookVerifyToken: required("STRAVA_WEBHOOK_VERIFY_TOKEN"),
  subscriptionId: process.env.STRAVA_WEBHOOK_SUBSCRIPTION_ID || undefined,
  trustedProxies: trustedProxies(process.env.SPINBERT_STRAVA_TRUSTED_PROXIES),
});

service.expire();
setInterval(service.expire, 5 * 60_000).unref();
createServer({ requestTimeout: 60_000, headersTimeout: 10_000 }, async (req, res) => {
  try {
    const target = new URL(req.url, publicOrigin);
    if (!req.url.startsWith("/") || target.origin !== publicOrigin.replace(/\/$/, "")) {
      res.writeHead(400).end();
      return;
    }
    const body = ["GET", "HEAD"].includes(req.method) ? undefined : Readable.toWeb(req);
    const request = new Request(target, { method: req.method, headers: req.headers, body, duplex: "half" });
    const response = await service.handle(request, req.socket.remoteAddress);
    res.writeHead(response.status, Object.fromEntries(response.headers));
    res.end(Buffer.from(await response.arrayBuffer()));
  } catch (cause) {
    logStravaError(cause);
    if (!res.headersSent) res.writeHead(500, { "Cache-Control": "no-store" });
    res.end();
  }
}).listen(port, host, () => console.log("Spinbert Strava service is listening."));
