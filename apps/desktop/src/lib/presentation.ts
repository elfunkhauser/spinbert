import type { BandDocument, WorkoutPreview, SettingsDocument, StepDocument, DistanceMethod, MeasurementProtocol, MetricSource, RecordingStatus, RideSeries, SensorStatus, TrainerCommand } from "../generated/bindings";

export const rideMetrics = {
  power: { key: "power", metric: "power", label: "Power", unit: "W", color: "var(--accent-text)" },
  heart_rate: { key: "heartRate", metric: "heart_rate", label: "Heart rate", unit: "bpm", color: "var(--heart)" },
  cadence: { key: "cadence", metric: "cadence", label: "Cadence", unit: "rpm", color: "var(--cadence)" },
  speed: { key: "speed", metric: "speed", label: "Speed", unit: "km/h", color: "var(--speed)" },
} as const satisfies Record<string, { key: keyof Pick<RideSeries, "power" | "heartRate" | "cadence" | "speed">; metric: string; label: string; unit: string; color: string }>;

export type TracePoint = { x: number; y: string };

type TimeWindow = { startMs: number; durationMs: number };
const freeRideWindowMs = 20 * 60_000;

export function liveTimeWindow(activeMs: number, workout: TimeWindow | null) {
  if (workout && activeMs <= workout.startMs + workout.durationMs) {
    return { ...workout, labelStartMs: 0 };
  }
  const startMs = Math.max(0, activeMs - freeRideWindowMs);
  return { startMs, durationMs: freeRideWindowMs, labelStartMs: startMs };
}

export function traceSegment(points: [TracePoint, ...TracePoint[]], baseline: number) {
  const first = points[0];
  const last = points.at(-1) ?? first;
  const line = `M${points.map(({ x, y }) => `${x},${y}`).join("L")}`;
  return { line, area: `${line}L${last.x},${baseline}L${first.x},${baseline}Z` };
}

export const distanceMetric = { metric: "distance", label: "Distance", unit: "km", color: "var(--text)" } as const;

export const recordingLabels: Record<string, string> = { idle: "Ready to record", recording: "Recording", paused: "Paused", finishing: "Unsaved · finishing", completed: "Saved locally", interrupted: "Interrupted", unavailable: "Storage starting / unavailable" };

export function connectionDot(status?: Pick<SensorStatus, "connected" | "connecting">) {
  return status?.connected ? "live" : status?.connecting ? "warn" : "";
}

export function isAdditionalSensorForProtocol(sensor: SensorStatus, protocol: MeasurementProtocol, trainerId: string | undefined) {
  return sensor.deviceId !== trainerId
    && (sensor.protocols.includes(protocol) || sensor.device?.advertisedProtocols.includes(protocol));
}

export function recordingAvailability(recording: RecordingStatus | null) {
  const state = recording?.state ?? "unavailable";
  const pending = (recording?.pendingFragments ?? 0) + (recording?.pendingEvents ?? 0);
  const inProgress = ["recording", "paused", "finishing"].includes(state);
  const unsaved = inProgress || pending > 0;
  const canStart = !unsaved && ["idle", "completed", "interrupted"].includes(state);
  return { state, pending, inProgress, unsaved, canStart };
}

// Display conversions only. Selection, freshness, accumulation and clocks come from Rust.
export function formatTime(milliseconds: string | number, precise = false) {
  const total = BigInt(milliseconds);
  const seconds = total / 1000n;
  const formatted = [seconds / 3600n, seconds / 60n % 60n, seconds % 60n]
    .map(value => value.toString().padStart(2, "0")).join(":");
  return precise ? `${formatted}.${(total % 1000n).toString().padStart(3, "0")}` : formatted;
}
export function formatDuration(ms: number) {
  return formatTime(ms).replace(/^00:/, "").replace(/^0(?=\d:)/, "");
}

export function parseDuration(input: string): number | null {
  const text = input.trim();
  const units = /^(?:(\d+(?:\.\d+)?)h\s*)?(?:(\d+(?:\.\d+)?)m\s*)?(?:(\d+(?:\.\d+)?)s)?$/i.exec(text);
  let seconds: number;
  if (/^\d+(?::[0-5]\d){1,2}$/.test(text)) seconds = text.split(":").reduce((total, part) => total * 60 + Number(part), 0);
  else if (text && units) seconds = Number(units[1] ?? 0) * 3600 + Number(units[2] ?? 0) * 60 + Number(units[3] ?? 0);
  else if (/^\d+(?:\.\d+)?$/.test(text)) seconds = Number(text) * 60;
  else return null;
  const ms = Math.round(seconds * 1000);
  return Number.isSafeInteger(ms) ? ms : null;
}

export function formatMetric(metric: string, value: number | null) {
  if (value === null) return "—";
  const converted = metric === "speed" ? value * 3.6 : metric === "distance" ? value / 1000 : value;
  return converted.toLocaleString("en-GB", { maximumFractionDigits: metric === "distance" ? 2 : metric === "speed" ? 1 : 0 });
}
export function livePowerWatts(watts: number | null) {
  // Hide idle trainer noise in the live readout.
  return watts === null ? null : watts < 5 ? 0 : Math.round(watts);
}
export function formatLivePower(watts: number | null) {
  return formatMetric("power", livePowerWatts(watts));
}
export function formatMetricWithUnit(metric: string, value: number | null, unit: string) {
  const formatted = formatMetric(metric, value);
  return value === null ? formatted : `${formatted} ${unit}`;
}
export function confirmedErgWatts(target?: TrainerCommand | null) {
  return target?.kind === "power" ? target.watts : null;
}
export function formatWorkoutDistance(millimetres: string) {
  return (Number(millimetres) / 1_000_000).toLocaleString("en-GB", { maximumFractionDigits: 6 });
}
export function sourceKey(source: MetricSource | null) {
  return source ? JSON.stringify([source.deviceId, source.protocol]) : "";
}

const distanceLabels: Record<DistanceMethod, string> = {
  device: "Device/counter distance",
  speed_time: "Calculated from speed and active time",
  mixed: "Partly calculated from speed and active time",
  virtual_speed: "Calculated from virtual speed and active time",
  mixed_virtual: "Partly calculated from virtual speed and active time",
};
export function distanceDescription(method: DistanceMethod | null | undefined) {
  return method ? distanceLabels[method] : "Estimated indoor distance · origin unavailable";
}

export const rideListDateOptions = { weekday: "short", hour: "2-digit", minute: "2-digit" } as const;

export function formatTimestamp(
  milliseconds: string,
  format?: Intl.DateTimeFormatOptions | "iso",
  fallback = "Timestamp unavailable",
) {
  const date = new Date(Number(milliseconds));
  if (!Number.isFinite(date.getTime())) return fallback;
  return format === "iso" ? date.toISOString() : date.toLocaleString(undefined, format);
}

export function stepAndClamp(input: HTMLInputElement, delta: -1 | 1) {
  input.stepUp(delta);
  input.valueAsNumber = Math.min(Number(input.max), Math.max(Number(input.min), input.valueAsNumber));
}

export function lastWeekStarts(weeks: number, now = new Date()): string[] {
  const daysSinceMonday = (now.getDay() + 6) % 7;
  return Array.from({ length: weeks + 1 }, (_, index) => {
    const monday = new Date(now);
    monday.setDate(now.getDate() - daysSinceMonday + (index - weeks + 1) * 7);
    monday.setHours(0, 0, 0, 0);
    return String(monday.getTime());
  });
}

type ProfilePower = { unit: "W" | "% FTP"; from: number; to: number };

function bandPower(band: BandDocument, unit: ProfilePower["unit"]): ProfilePower {
  const midpoint = (band.lower + band.upper) / 2 / (unit === "W" ? 1 : 100);
  return { unit, from: midpoint, to: midpoint };
}

function bandText({ lower, upper }: BandDocument, scale: number, unit: string) {
  return (lower === upper ? lower / scale : `${lower / scale}–${upper / scale}`) + unit;
}

export function describeStep({ prescription }: Pick<StepDocument, "prescription">, profile: SettingsDocument | null) {
  if ("timed_power_ramp" in prescription) {
    const { durationMs, endpoints } = prescription.timed_power_ramp;
    const watts = "watts" in endpoints;
    const { from, to } = watts ? endpoints.watts : endpoints.ftp_basis_points;
    const scale = watts ? 1 : 100;
    const power: ProfilePower = { unit: watts ? "W" : "% FTP", from: from / scale, to: to / scale };
    return { ms: durationMs, ending: formatDuration(durationMs), target: `${from / scale}→${to / scale}${watts ? " W" : "% FTP"} ramp`,
      power, zone: null };
  }
  const { end, target } = prescription.constant;
  const ms = end !== "manual" && "time_ms" in end ? end.time_ms : null;
  const ending = end === "manual" ? "Manual" : "time_ms" in end ? formatDuration(end.time_ms) : `${formatWorkoutDistance(String(end.distance_mm))} km`;
  let label = "Open";
  let power: ProfilePower | null = null;
  let zone: number | null = null;
  if (target !== "open") {
    const isPower = "power" in target;
    const band = isPower ? target.power : target.heart_rate;
    if ("zone" in band) {
      const zones = isPower ? profile?.powerZones : profile?.heartRateZones;
      const index = zones?.findIndex(zone => zone.id === band.zone) ?? -1;
      label = index < 0 ? "Unknown zone" : `Z${index + 1}`;
      const bounds = zones?.[index]?.band;
      if (isPower && bounds) {
        power = bandPower(bounds, bounds.kind === "absolute" ? "W" : "% FTP");
        zone = index + 1;
      }
    } else if ("watts" in band) {
      label = bandText(band.watts, 1, " W");
      power = bandPower(band.watts, "W");
    } else if ("ftp_basis_points" in band) {
      label = bandText(band.ftp_basis_points, 100, "% FTP");
      power = bandPower(band.ftp_basis_points, "% FTP");
    } else label = "bpm" in band ? bandText(band.bpm, 1, " bpm") : bandText(band.max_hr_basis_points, 100, "% max HR");
  }
  return { ms, ending, target: label, power, zone };
}

export type WorkoutBlock = ReturnType<typeof describeStep> & { id: string; name: string };
export function workoutBlocks({ intervals, sequence }: Pick<WorkoutPreview, "intervals" | "sequence">, profile: SettingsDocument | null): WorkoutBlock[] {
  const blocks = intervals.map(interval => ({
    ...describeStep(interval, profile), id: interval.id, name: interval.label || "Interval",
  }));
  return sequence.map(index => blocks[index]!);
}

export function powerScale(from: ProfilePower["unit"], to: ProfilePower["unit"], ftp: number | null) {
  if (from === to) return 1;
  return ftp ? (from === "W" ? 100 / ftp : ftp / 100) : null;
}

export function profileZone({ power, zone }: WorkoutBlock, profile: SettingsDocument | null) {
  if (!power || zone !== null) return zone;
  const midpoint = (power.from + power.to) / 2;
  const zones = profile?.powerZones;
  if (zones?.length) {
    const absolute = zones[0].band.kind === "absolute";
    const scale = powerScale(power.unit, absolute ? "W" : "% FTP", profile?.ftpWatts ?? null);
    if (scale === null) return null;
    const value = midpoint * scale * (absolute ? 1 : 100);
    const index = zones.findIndex(({ band }) => value >= band.lower && value <= band.upper);
    return index === -1 ? null : index + 1;
  }
  const scale = powerScale(power.unit, "% FTP", profile?.ftpWatts ?? null);
  if (scale === null) return null;
  const percent = midpoint * scale;
  if (percent < 55) return 1;
  return 2 + [75, 90, 105, 120, 150].filter(limit => percent > limit).length;
}

export function workoutNeedsFtp(blocks: WorkoutBlock[]) {
  return blocks.some(block => block.power?.unit === "% FTP");
}

export function estimatedWorkoutLoad(blocks: WorkoutBlock[] | null, ftp: number | null) {
  let duration = 0;
  let weightedSquares = 0;
  for (const { ms, power } of blocks ?? []) {
    if (!ms || !power) return null;
    const scale = powerScale(power.unit, "% FTP", ftp);
    if (scale === null) return null;
    const from = power.from * scale / 100;
    const to = power.to * scale / 100;
    // Time average of squared intensity along a linear ramp. Constant steps have equal endpoints.
    weightedSquares += ms * (from * from + from * to + to * to) / 3;
    duration += ms;
  }
  return duration ? { intensityFactor: Math.sqrt(weightedSquares / duration), tss: weightedSquares / 3600000 * 100 } : null;
}

export function confirmedTrainerSetting(control: import("../generated/bindings").TrainerControl | null | undefined) {
  return control?.acknowledged?.kind === "simulation"
    ? `Simulated grade ${control.acknowledged.grade_hundredths_percent / 100} %`
    : control?.acknowledgedSetting;
}

export function trainerControlMessage(control: import("../generated/bindings").TrainerControl) {
  return control.stopNotice && control.stopNotice !== control.message ? `${control.stopNotice} ${control.message}` : control.message;
}

export function trainerCapability(control: import("../generated/bindings").TrainerControl | null | undefined) {
  if (control?.controlFailed && (!control.ready || !control.owned)) return "Control unavailable/rejected";
  if (control?.ready && (control.powerRange || control.resistanceControl?.kind === "available" ||
    control.slopeControl?.kind === "inclination" || control.simulationControl?.kind === "simulation")) {
    return control.owned ? "Trainer control ready" : "Requesting control";
  }
  return "Data only";
}
