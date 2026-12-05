import { formatDuration, powerScale, profileZone, workoutNeedsFtp, type WorkoutBlock } from "../../lib/presentation";
import type { SettingsDocument } from "../../generated/bindings";

export function WorkoutProfile({ blocks, profile, expand, compact = false, untilExhaustion = false }: {
  blocks: WorkoutBlock[] | null; profile: SettingsDocument | null; expand?: (id: string) => void; compact?: boolean; untilExhaustion?: boolean;
}) {
  if (!blocks) return <span className="note">Check workout fields to display the workout profile.</span>;
  const ftp = profile?.ftpWatts ?? null;
  const unit = !ftp && workoutNeedsFtp(blocks) ? "% FTP" : "W";
  const segments = blocks.map(block => {
    const scale = block.power && powerScale(block.power.unit, unit, ftp);
    return { block, zone: profileZone(block, profile), from: (block.power?.from ?? 0) * (scale ?? 0), to: (block.power?.to ?? 0) * (scale ?? 0) };
  });
  const peak = Math.max(1, ...segments.map(({ from, to }) => Math.max(from, to)));
  const total = blocks.reduce((sum, block) => sum + (block.ms ?? 0), 0);
  const chart = <span aria-hidden={compact || undefined} className={`flex min-w-0 items-end overflow-hidden border-b border-line ${compact ? "mini-profile" : expand ? "workout-profile-editor h-12" : "h-36"}`}>
    {segments.map(({ block, zone, from, to }, index) => {
      const label = `${index + 1}. ${block.name} · ${block.ending} · ${block.target}${zone ? ` · Z${zone}` : ""}`;
      const top = Math.max(from, to);
      const style = { flex: block.ms === null ? "0 1 12px" : `${block.ms} 1 0%`, height: `${top ? 100 * top / peak : 5}%`,
        backgroundColor: zone ? `var(--power-zone-${(zone - 1) % 7 + 1})` : "var(--muted)",
        clipPath: from === to ? undefined : `polygon(0 ${100 * (1 - from / top)}%, 100% ${100 * (1 - to / top)}%, 100% 100%, 0 100%)` };
      return expand ? <button key={index} type="button" title={label} aria-label={label} onClick={() => expand(block.id)} className="h-full min-h-0 min-w-0 items-end rounded-none border-0 bg-transparent p-0 focus-visible:-outline-offset-2" style={{ flex: style.flex }}>
          <span className="block w-full" style={{ height: style.height, backgroundColor: style.backgroundColor, clipPath: style.clipPath }} />
        </button>
        : <span key={index} title={label} style={style} />;
    })}
  </span>;
  const duration = <>{formatDuration(total)}{blocks.some(block => block.ms === null) && " + untimed"}</>;
  if (compact) return <>{chart}<span className="row-duration">{untilExhaustion ? "Until exhaustion" : duration}</span></>;
  return <div className="flex min-w-0 items-end gap-3" aria-label={expand ? "Workout profile" : "Workout power profile"} role="group">
    <div className="grid min-w-0 flex-1 gap-2">
      {!expand && segments.some(({ block }) => block.power) && <span className="text-xs text-muted">{Math.round(peak)} {unit}</span>}
      {chart}
      {!expand && total > 0 && <div className="flex justify-between text-sm tabular-nums text-muted" aria-label="Timed portion">
        <span>{formatDuration(0)}</span><span>{formatDuration(Math.floor(total / 2))}</span><span>{formatDuration(total)}</span>
      </div>}
    </div>
    {expand && <span className="whitespace-nowrap text-sm tabular-nums">Total {duration}</span>}
  </div>;
}
