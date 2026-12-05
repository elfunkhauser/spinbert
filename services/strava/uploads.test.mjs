import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { DatabaseSync } from "node:sqlite";
import { StravaError } from "./client.ts";
import { stravaUploads } from "./uploads.mjs";

const ride = { installationId: "first", rideId: "test-ride", accessToken: "fixture", fit: new Blob(["fixture"]) };

function seedInstallations(db) {
  db.exec(`CREATE TABLE strava_installation (id TEXT PRIMARY KEY) STRICT;
    CREATE TABLE strava_link (installation_id TEXT PRIMARY KEY, athlete_id INTEGER, linked_at INTEGER) STRICT;
    INSERT INTO strava_installation VALUES ('first'), ('second')`);
}

test("durably reserves a ride before POST and polls the same upload after restart", async t => {
  const dir = mkdtempSync(join(tmpdir(), "spinbert-strava-"));
  t.after(() => rmSync(dir, { recursive: true }));
  const path = join(dir, "uploads.sqlite");
  let now = 1000;
  let finishPost;
  let posts = 0;
  const client = {
    submit() { ++posts; return new Promise(resolve => { finishPost = resolve; }); },
    status: async (_token, uploadId) => ({ kind: "uploaded", uploadId, activityId: "42" }),
  };
  const db = new DatabaseSync(path);
  seedInstallations(db);
  const first = stravaUploads(db, client, () => now);
  const pending = first.submit(ride);
  assert.deepEqual(await first.submit(ride), { kind: "uncertain" });
  finishPost({ kind: "processing", uploadId: "17" });
  assert.deepEqual(await pending, { kind: "processing" });
  db.close();
  const reopened = new DatabaseSync(path);
  try {
    const second = stravaUploads(reopened, client, () => now);
    assert.deepEqual(await second.submit(ride), { kind: "processing" });
    assert.deepEqual(await second.refresh(ride), { kind: "uploaded", activityId: "42" });
    assert.deepEqual(await second.submit(ride), { kind: "uploaded", activityId: "42" });
    now += 7 * 24 * 60 * 60 * 1000;
    assert.deepEqual(second.status(ride.installationId, ride.rideId), { kind: "uncertain" });
    assert.deepEqual(reopened.prepare("SELECT upload_id, activity_id FROM strava_upload").get().activity_id, null);
    assert.deepEqual(await second.submit(ride), { kind: "uncertain" });
    assert.equal(posts, 1);
  } finally { reopened.close(); }
});

test("allows an explicit retry after rate limiting but not an ambiguous POST", async () => {
  const db = new DatabaseSync(":memory:");
  try {
    seedInstallations(db);
    let posts = 0;
    let now = 1000;
    const externalIds = [];
    const uploads = stravaUploads(db, { submit: async (_token, externalId) => {
      externalIds.push(externalId);
      if (++posts === 1) throw new StravaError("http", 429, "60");
      throw new StravaError("unknown_response");
    } }, () => now);
    await assert.rejects(uploads.submit(ride), { status: 429 });
    assert.deepEqual(uploads.status(ride.installationId, ride.rideId), { kind: "not_uploaded" });
    await assert.rejects(uploads.submit({ ...ride, installationId: "second" }), { status: 429, retryAfter: "60" });
    now += 60_000;
    await assert.rejects(uploads.submit(ride), { kind: "unknown_response" });
    assert.deepEqual(await uploads.submit(ride), { kind: "uncertain" });
    assert.equal(posts, 2);
    assert.equal(externalIds[0], externalIds[1]);
  } finally { db.close(); }
});

test("revocation removes integration state and late responses cannot restore it", async () => {
  const db = new DatabaseSync(":memory:");
  try {
    seedInstallations(db);
    let finishPost;
    const uploads = stravaUploads(db, { submit: () => new Promise(resolve => { finishPost = resolve; }) });
    const pending = uploads.submit(ride);
    uploads.clear(ride.installationId);
    finishPost({ kind: "uploaded", uploadId: "17", activityId: "42" });
    assert.deepEqual(await pending, { kind: "not_uploaded" });
    assert.deepEqual(uploads.status(ride.installationId, ride.rideId), { kind: "not_uploaded" });
  } finally { db.close(); }
});
