import { BandFields } from "./WorkoutFields";
import type { SettingsDocument, TargetDocument } from "../../generated/bindings";

type Props = { target: TargetDocument; profile: SettingsDocument | null; change: (target: TargetDocument) => void };
function selected(target: TargetDocument): string {
  if (target === "open") return "open";
  if ("power" in target) {
    if ("watts" in target.power) return "watts";
    if ("ftp_basis_points" in target.power) return "ftp";
    return "power_zone";
  }
  if ("bpm" in target.heart_rate) return "bpm";
  if ("max_hr_basis_points" in target.heart_rate) return "hr_percent";
  return "hr_zone";
}
export function WorkoutTarget({ target, profile, change }: Props) {
  const power = target !== "open" && "power" in target ? target.power : null;
  const heartRate = target !== "open" && "heart_rate" in target ? target.heart_rate : null;
  const zone = power && "zone" in power ? { id: power.zone, family: "Power", zones: profile?.powerZones ?? [], update: (id: string) => change({ power: { zone: id } }) }
    : heartRate && "zone" in heartRate ? { id: heartRate.zone, family: "Heart-rate", zones: profile?.heartRateZones ?? [], update: (id: string) => change({ heart_rate: { zone: id } }) } : null;
  function choose(value: string) {
    switch (value) {
      case "watts": change({ power: { watts: { lower: 150, upper: 150 } } }); break;
      case "ftp": change({ power: { ftp_basis_points: { lower: 7500, upper: 7500 } } }); break;
      case "power_zone": change({ power: { zone: profile?.powerZones[0]?.id ?? "" } }); break;
      case "bpm": change({ heart_rate: { bpm: { lower: 130, upper: 150 } } }); break;
      case "hr_percent": change({ heart_rate: { max_hr_basis_points: { lower: 7000, upper: 8000 } } }); break;
      case "hr_zone": change({ heart_rate: { zone: profile?.heartRateZones[0]?.id ?? "" } }); break;
      default: change("open");
    }
  }
  return <>
    <label>Target<select value={selected(target)} onChange={event => choose(event.currentTarget.value)}>
      <option value="open">Open / recovery</option><option value="watts">Power · W</option><option value="ftp">Power · % FTP</option>
      <option value="power_zone">Power zone</option><option value="bpm">Heart rate · bpm</option><option value="hr_percent">Heart rate · % max HR</option><option value="hr_zone">Heart-rate zone</option>
    </select></label>
    {power && "watts" in power && <BandFields label="Power" unit="W" band={power.watts} change={band => change({ power: { watts: band } })} />}
    {power && "ftp_basis_points" in power && <BandFields label="Power" unit="% FTP" scale={100} band={power.ftp_basis_points} change={band => change({ power: { ftp_basis_points: band } })} />}
    {heartRate && "bpm" in heartRate && <BandFields label="Heart rate" unit="bpm" band={heartRate.bpm} change={band => change({ heart_rate: { bpm: band } })} />}
    {heartRate && "max_hr_basis_points" in heartRate && <BandFields label="Heart rate" unit="% max HR" scale={100} band={heartRate.max_hr_basis_points} change={band => change({ heart_rate: { max_hr_basis_points: band } })} />}
    {zone && <label>{zone.family} zone<select required value={zone.id} onChange={event => zone.update(event.currentTarget.value)}>
      <option value="">Choose a zone</option>{zone.zones.map((item, index) => <option key={item.id} value={item.id}>Zone {index + 1}</option>)}
      {zone.id && !zone.zones.some(item => item.id === zone.id) && <option value={zone.id}>Previously selected zone · check athlete settings</option>}
    </select>{zone.zones.length === 0 && <span>Add zones in Athlete settings, then reload workouts.</span>}</label>}
  </>;
}
