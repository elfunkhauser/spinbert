import { createHash, randomUUID } from "node:crypto";
import { StravaError } from "./client.ts";

const retentionMs = 24 * 60 * 60 * 1000;
const rateLimitWindowMs = 15 * 60 * 1000;

// The service must use the same database across restarts.
export function stravaUploads(db, client, now = Date.now) {
  db.exec(`CREATE TABLE IF NOT EXISTS strava_upload (
    installation_id TEXT NOT NULL REFERENCES strava_installation(id),
    ride_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    upload_id TEXT,
    activity_id TEXT,
    kind TEXT NOT NULL,
    expires_at INTEGER,
    PRIMARY KEY (installation_id, ride_id)
  ) STRICT;
  CREATE TABLE IF NOT EXISTS strava_rate_limit (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    retry_at INTEGER NOT NULL
  ) STRICT`);
  const find = db.prepare("SELECT * FROM strava_upload WHERE installation_id = ? AND ride_id = ?");
  const reserve = db.prepare("INSERT OR IGNORE INTO strava_upload VALUES (?, ?, ?, NULL, NULL, 'uncertain', NULL)");
  const save = db.prepare(`UPDATE strava_upload SET kind = ?, upload_id = ?, activity_id = ?, expires_at = ?
    WHERE installation_id = ? AND ride_id = ? AND attempt_id = ? AND kind = ?`);
  const forgetIds = `UPDATE strava_upload SET kind = 'uncertain',
    upload_id = NULL, activity_id = NULL, expires_at = NULL`;
  const expire = db.prepare(`${forgetIds} WHERE expires_at <= ?`);
  const expireRide = db.prepare(`${forgetIds} WHERE installation_id = ? AND ride_id = ? AND expires_at <= ?`);
  const release = db.prepare(`DELETE FROM strava_upload
    WHERE installation_id = ? AND ride_id = ? AND attempt_id = ? AND kind = 'uncertain'`);
  const forgetActivity = db.prepare(`${forgetIds} FROM strava_link
    WHERE strava_upload.installation_id = strava_link.installation_id
    AND strava_link.athlete_id = ? AND strava_link.linked_at / 1000 <= ? AND strava_upload.activity_id = ?`);
  const uploadedActivity = db.prepare(`SELECT strava_upload.installation_id, upload_id FROM strava_upload
    JOIN strava_link USING (installation_id) WHERE athlete_id = ? AND linked_at / 1000 <= ? AND activity_id = ? LIMIT 1`);
  const clear = db.prepare("DELETE FROM strava_upload WHERE installation_id = ?");
  const retryAt = db.prepare("SELECT retry_at FROM strava_rate_limit WHERE id = 1");
  const defer = db.prepare(`INSERT INTO strava_rate_limit VALUES (1, ?) ON CONFLICT(id)
    DO UPDATE SET retry_at = MAX(retry_at, excluded.retry_at)`);

  function checkRateLimit() {
    const retry = retryAt.get()?.retry_at - now();
    if (retry > 0) throw new StravaError("http", 429, String(Math.ceil(retry / 1000)));
  }

  function deferRateLimit(error) {
    if (!(error instanceof StravaError) || error.status !== 429) return;
    const timestamp = now();
    const header = error.retryAfter ?? "";
    const limit = /^\d{1,9}$/.test(header) ? timestamp + Number(header) * 1000 : Date.parse(header);
    defer.run(Number.isSafeInteger(limit) && limit > timestamp ? limit : timestamp + rateLimitWindowMs);
  }

  function current(installationId, rideId) {
    expireRide.run(installationId, rideId, now());
    return find.get(installationId, rideId);
  }

  function status(row) {
    if (!row) return { kind: "not_uploaded" };
    if (row.kind === "uploaded") return { kind: "uploaded", activityId: row.activity_id };
    return { kind: row.kind };
  }

  function record(installationId, rideId, attemptId, previous, result) {
    save.run(result.kind, result.uploadId, result.kind === "uploaded" ? result.activityId : null,
      now() + retentionMs, installationId, rideId, attemptId, previous);
    return status(current(installationId, rideId));
  }

  return {
    status: (installationId, rideId) => status(current(installationId, rideId)),
    expire: () => expire.run(now()),
    forgetActivity: (athleteId, eventTime, activityId) => forgetActivity.run(athleteId, eventTime, activityId),
    uploadedActivity: (athleteId, eventTime, activityId) => uploadedActivity.get(athleteId, eventTime, activityId),
    // The service asks only for activity:write, so the upload status is the one way to see the activity still exists.
    async activityExists(accessToken, uploadId, activityId) {
      checkRateLimit();
      try {
        const result = await client.status(accessToken, uploadId);
        return result.kind === "uploaded" && result.activityId === activityId;
      } catch (error) {
        deferRateLimit(error);
        if (error instanceof StravaError && error.status === 404) return false;
        throw error;
      }
    },
    clear: installationId => clear.run(installationId),
    async submit({ installationId, rideId, accessToken, fit }) {
      const existing = current(installationId, rideId);
      if (existing) return status(existing);
      checkRateLimit();
      const attemptId = randomUUID();
      if (!reserve.run(installationId, rideId, attemptId).changes) return status(current(installationId, rideId));
      try {
        const externalId = createHash("sha256").update(rideId).digest("hex");
        const result = await client.submit(accessToken, externalId, fit);
        return record(installationId, rideId, attemptId, "uncertain", result);
      } catch (error) {
        // A definitive rate limit or auth failure means Strava did not accept this request.
        // Every other failure keeps the reservation until the operator reconciles it.
        deferRateLimit(error);
        if (error instanceof StravaError && (error.status === 401 || error.status === 429)) {
          release.run(installationId, rideId, attemptId);
        }
        throw error;
      }
    },
    async refresh({ installationId, rideId, accessToken }) {
      const row = current(installationId, rideId);
      if (row?.kind !== "processing") return status(row);
      checkRateLimit();
      try {
        const result = await client.status(accessToken, row.upload_id);
        return record(installationId, rideId, row.attempt_id, "processing", result);
      } catch (error) {
        deferRateLimit(error);
        throw error;
      }
    },
  };
}
