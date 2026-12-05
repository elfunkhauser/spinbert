import type { SettingsDocument, ZoneBandDocument, ZoneDocument } from "../generated/bindings";

export type ZoneForm = { basis: ZoneBandDocument["kind"]; rows: { id: string; lower: string; upper: string }[] };
export type SettingsForm = { ftp: string; bodyWeight: string; maximumHeartRate: string; power: ZoneForm; heartRate: ZoneForm };

export const athleteValueFields = {
  ftp: { key: "ftpWatts", label: "FTP · W" },
  bodyWeight: { key: "bodyWeightKg", label: "Body weight · kg" },
  maximumHeartRate: { key: "maximumHeartRateBpm", label: "Maximum heart rate · bpm" },
} as const;
export type AthleteValue = keyof typeof athleteValueFields;

export function formFromSettings(settings: SettingsDocument | null): SettingsForm {
  const zones = (values: ZoneDocument[]): ZoneForm => ({
    basis: values[0]?.band.kind ?? "relative_basis_points",
    rows: values.map(zone => {
      const scale = zone.band.kind === "absolute" ? 1 : 100;
      return { id: zone.id, lower: String(zone.band.lower / scale), upper: String(zone.band.upper / scale) };
    }),
  });
  return { ftp: settings?.ftpWatts?.toString() ?? "", maximumHeartRate: settings?.maximumHeartRateBpm?.toString() ?? "",
    bodyWeight: settings?.bodyWeightKg?.toString() ?? "",
    power: zones(settings?.powerZones ?? []), heartRate: zones(settings?.heartRateZones ?? []) };
}

export function settingsDocument(form: SettingsForm, identity: { revision: string; effectiveUtcMs: string }): SettingsDocument {
  const number = (value: string) => value.trim() === "" ? Number.NaN : Number(value);
  const optional = (value: string) => value.trim() === "" ? null : number(value);
  const zones = (family: ZoneForm): ZoneDocument[] => family.rows.map(row => {
    // Absolute values pass through unrounded; relative percentages become basis points.
    const value = (text: string) => family.basis === "absolute" ? number(text) : Math.round(number(text) * 100);
    return { id: row.id, band: { kind: family.basis, lower: value(row.lower), upper: value(row.upper) } };
  });
  return { version: 1, ...identity, ftpWatts: optional(form.ftp), maximumHeartRateBpm: optional(form.maximumHeartRate),
    bodyWeightKg: optional(form.bodyWeight),
    powerZones: zones(form.power), heartRateZones: zones(form.heartRate) };
}
