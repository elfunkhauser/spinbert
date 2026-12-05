import assert from "node:assert/strict";
import { test } from "node:test";
import { trainerCapability, estimatedWorkoutLoad, profileZone, workoutBlocks, workoutNeedsFtp, formatDuration, lastWeekStarts, parseDuration } from "../src/lib/presentation.ts";

process.env.TZ = "Europe/Vienna";
import { distanceDescription } from "../src/lib/presentation.ts";

test("saved history labels virtual and mixed virtual distance explicitly", () => {
  assert.equal(distanceDescription("virtual_speed"), "Calculated from virtual speed and active time");
  assert.equal(distanceDescription("mixed_virtual"), "Partly calculated from virtual speed and active time");
  assert.equal(distanceDescription("speed_time"), "Calculated from speed and active time");
});

test("lastWeekStarts returns local Monday midnights across the spring DST change", () => {
  const now = new Date(2026, 2, 30, 17, 45);
  const starts = lastWeekStarts(2, now);
  assert.deepEqual(starts, [
    String(Date.parse("2026-03-22T23:00:00Z")),
    String(Date.parse("2026-03-29T22:00:00Z")),
    String(Date.parse("2026-04-05T22:00:00Z")),
  ]);
  for (const start of starts) {
    const local = new Date(Number(start));
    assert.equal(local.getDay(), 1);
    assert.equal(local.getHours(), 0);
  }
  assert.equal(Number(starts[1]) - Number(starts[0]), 167 * 3_600_000);
  assert.equal(now.getHours(), 17);
});

test("workout durations accept clocks, units and bare minutes", () => {
  for (const [text, ms] of [["1:05:20", 3920000], ["4:00", 240000], ["1h 30m", 5400000],
    ["10m", 600000], ["90s", 90000], ["1h5m20s", 3920000], ["2.5m", 150000], ["5", 300000], ["0s", 0]]) {
    assert.equal(parseDuration(text), ms, text);
  }
  for (const text of ["", "-1", "1:60", "1:60:00", "2h xyz", "1m2m"]) assert.equal(parseDuration(text), null, text);
  assert.equal(formatDuration(240000), "4:00");
  assert.equal(formatDuration(3600000), "1:00:00");
});

const timedPower = (power, ms) => ({ prescription: { constant: { target: { power }, end: { time_ms: ms } } } });
const percent = value => ({ ftp_basis_points: { lower: value * 100, upper: value * 100 } });
const blocksFor = (intervals, profile = null) => workoutBlocks({ intervals, sequence: intervals.map((_, index) => index) }, profile);

test("planned load weights the preview sequence, band midpoints and linear ramps by time", () => {
  const ramp = { prescription: { timed_power_ramp: { durationMs: 1800000, endpoints: { ftp_basis_points: { from: 5000, to: 10000 } } } } };
  const steady = timedPower({ ftp_basis_points: { lower: 9000, upper: 11000 } }, 450000);
  const blocks = workoutBlocks({ intervals: [ramp, steady], sequence: [0, 1, 1, 1, 1] }, null);
  const { intensityFactor, tss } = estimatedWorkoutLoad(blocks, null);
  assert.ok(Math.abs(intensityFactor - Math.sqrt(19 / 24)) < 1e-10);
  assert.ok(Math.abs(tss - 100 * 19 / 24) < 1e-10);
  const watts = blocksFor([timedPower({ watts: { lower: 190, upper: 210 } }, 3600000)]);
  assert.equal(estimatedWorkoutLoad(watts, null), null);
  assert.equal(estimatedWorkoutLoad(watts, 250).intensityFactor, 0.8);
  assert.equal(Math.round(estimatedWorkoutLoad(watts, 250).tss), 64);
  assert.equal(estimatedWorkoutLoad(blocksFor([{ prescription: { constant: { target: "open", end: "manual" } } }]), 250), null);
});

test("profile zones use the rider's bands or the seven standard FTP zones", () => {
  for (const [value, zone] of [[54.99, 1], [55, 2], [75, 2], [76, 3], [90, 3], [91, 4], [105, 4], [106, 5], [120, 5], [121, 6], [150, 6], [151, 7]]) {
    const [block] = blocksFor([timedPower(percent(value), 1000)]);
    assert.equal(profileZone(block, null), zone);
  }
  const profile = { ftpWatts: 200, powerZones: [{ id: "easy", band: { kind: "absolute", lower: 100, upper: 160 } }] };
  const [block] = blocksFor([timedPower(percent(75), 1000)], profile);
  assert.equal(profileZone(block, profile), 1);
  assert.equal(profileZone(block, { ...profile, ftpWatts: null }), null);
});

test("FTP is required for relative targets, ramps and referenced relative zones", () => {
  const fixed = timedPower({ watts: { lower: 0, upper: 0 } }, 1000);
  const zone = timedPower({ zone: "easy" }, 1000);
  const ramp = endpoints => ({ prescription: { timed_power_ramp: { durationMs: 1000, endpoints } } });
  const needs = (intervals, profile) => workoutNeedsFtp(blocksFor(intervals, profile));
  assert.equal(needs([fixed, ramp({ watts: { from: 100, to: 120 } })]), false);
  assert.equal(needs([fixed, timedPower(percent(50), 1000)]), true);
  assert.equal(needs([ramp({ ftp_basis_points: { from: 4000, to: 7000 } })]), true);
  for (const kind of ["relative_basis_points", "absolute"]) {
    assert.equal(needs([zone], { powerZones: [{ id: "easy", band: { kind, lower: 100, upper: 150 } }] }), kind === "relative_basis_points");
  }
});

test("connected trainer explains telemetry, ownership and acquisition failure", () => {
  assert.equal(trainerCapability(null), "Data only");
  const control = { ready: true, owned: false, powerRange: { maximumWatts: 400 } };
  assert.equal(trainerCapability(control), "Requesting control");
  assert.equal(trainerCapability({ ...control, owned: true }), "Trainer control ready");
  assert.equal(trainerCapability({ ...control, owned: true, controlFailed: true }), "Trainer control ready");
  assert.equal(trainerCapability({ ...control, controlFailed: true }), "Control unavailable/rejected");
});
