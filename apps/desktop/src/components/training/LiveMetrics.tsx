import { useEffect, useId, useRef, type ReactNode } from "react";
import { DropdownMenu } from "radix-ui";
import { Popover } from "../base/ui";
import { ArrowLeft, ArrowRight, Clock, Gauge, Heart, Route, SlidersHorizontal, RotateCw, Zap, Percent, Plus, X } from "lucide-react";
import type { DashboardMetric, LiveMetric, MetricSource, RideTotals, SensorRole, WorkoutTargetStatus } from "../../generated/bindings";
import { distanceDescription, distanceMetric, formatLivePower, formatMetric, formatMetricWithUnit, formatTime, liveTimeWindow, rideMetrics, sourceKey, traceSegment, type TracePoint } from "../../lib/presentation";
import { liveBucketMs, type LivePowerTrace, type PowerBucket } from "../../lib/livePowerTrace";

type TileData = { activeMs: string | null; power: number | null; ftpWatts: number | null; rideTotals: RideTotals | null };
type Tile = { label: string; Icon: typeof Heart; unit?: string; color?: string }
  & ({ metric: SensorRole } | { format: (data: TileData) => string });
const tiles = new Map<DashboardMetric, Tile>([
  ["heart_rate", { ...rideMetrics.heart_rate, Icon: Heart }],
  ["distance", { ...distanceMetric, Icon: Route }],
  ["cadence", { ...rideMetrics.cadence, Icon: RotateCw }],
  ["speed", { ...rideMetrics.speed, Icon: Gauge }],
  ["ride_time", { label: "Ride time", Icon: Clock, format: ({ activeMs }) =>
    activeMs === null ? "—" : formatTime(activeMs).replace(/^0(?=\d:)/, "") }],
  ["percent_ftp", { label: "% FTP", Icon: Percent, unit: "%", format: ({ power, ftpWatts }) =>
    formatMetric("percent_ftp", power === null || !ftpWatts ? null : 100 * power / ftpWatts) }],
  ["avg_power", { label: "Avg power", Icon: Zap, unit: rideMetrics.power.unit, color: rideMetrics.power.color,
    format: ({ rideTotals }) => formatMetric("power", rideTotals?.avgPower ?? null) }],
  ["avg_heart_rate", { label: "Avg heart rate", Icon: Heart, unit: rideMetrics.heart_rate.unit, color: rideMetrics.heart_rate.color,
    format: ({ rideTotals }) => formatMetric("heart_rate", rideTotals?.avgHeartRate ?? null) }],
  ["avg_cadence", { label: "Avg cadence", Icon: RotateCw, unit: rideMetrics.cadence.unit, color: rideMetrics.cadence.color,
    format: ({ rideTotals }) => formatMetric("cadence", rideTotals?.avgCadence ?? null) }],
  ["work_kj", { label: "Work", Icon: Zap, unit: "kJ", color: rideMetrics.power.color,
    format: ({ rideTotals }) => formatMetric("work_kj", rideTotals?.workKj ?? null) }],
]);

type TileEdit = { metric: DashboardMetric } & (
  { kind: "add" } | { kind: "remove" } | { kind: "move"; direction: -1 | 1 }
);

export function editDashboardTiles(selected: DashboardMetric[], edit: TileEdit): DashboardMetric[] {
  const { metric } = edit;
  if (edit.kind === "add") return tiles.has(metric) && !selected.includes(metric) ? [...selected, metric] : selected;
  const visible = selected.filter(id => tiles.has(id));
  const index = visible.indexOf(metric);
  if (index < 0) return selected;
  if (edit.kind === "remove") return visible.length > 1 ? selected.filter(id => id !== metric) : selected;
  const neighbor = visible[index + edit.direction];
  return neighbor ? selected.map(id => id === metric ? neighbor : id === neighbor ? metric : id) : selected;
}

export function LiveMetrics({ metrics, displayWatts, selectedTiles, activeMs, trace, children, ftpWatts, rideTotals, saveTiles, targetBand, targetWatts = null, ...picker }: Omit<TileData, "power"> & SourcePickerProps & {
  displayWatts: number | null;
  metrics: LiveMetric[];
  selectedTiles: DashboardMetric[];
  trace: LivePowerTrace | null;
  saveTiles?: (tiles: DashboardMetric[]) => Promise<void>;
  targetWatts?: number | null;
  targetBand?: Extract<WorkoutTargetStatus, { kind: "power" }>;
  children?: ReactNode;
}) {
  const find = (role: SensorRole) => metrics.find(item => item.metric === role);
  const power = find("power");
  const sample = power?.value ?? null;
  const shown = selectedTiles.flatMap(id => {
    const tile = tiles.get(id);
    return tile ? [{ id, ...tile }] : [];
  });
  const available = saveTiles ? [...tiles].filter(([id]) => !selectedTiles.includes(id)) : [];
  const removeLimit = shown.length === 1 ? "Keep at least one tile" : undefined;
  const section = useRef<HTMLElement>(null);
  const focusAfterEdit = useRef<{ labels: string[]; menuClosing: boolean } | null>(null);
  const restoreEditFocus = () => {
    const pending = focusAfterEdit.current;
    if (!pending || pending.menuClosing) return false;
    const control = pending.labels.map(label => section.current?.querySelector<HTMLElement>(`[aria-label="${label}"]:not(:disabled)`))
      .find(Boolean);
    if (!control) return false;
    focusAfterEdit.current = null;
    control.focus();
    return true;
  };
  useEffect(() => {
    restoreEditFocus();
  }, [selectedTiles]);
  const editTile = (edit: TileEdit, ...focus: string[]) => {
    const next = editDashboardTiles(selectedTiles, edit);
    if (next === selectedTiles || !saveTiles) return;
    focusAfterEdit.current = { labels: focus, menuClosing: edit.kind === "add" };
    void saveTiles(next);
  };
  return <section ref={section} className="flex flex-col gap-5 xl:min-h-[560px] xl:flex-1" aria-label="Live training metrics">
    <article data-editing={!!saveTiles || undefined} className="card metric-hero relative flex flex-col overflow-hidden px-9 pt-8 xl:flex-1">
      <div className="power-readout contents">
        <div className="power-heading flex items-start justify-between gap-4">
          <h2 className="card-title flex items-center gap-2"><Zap className="size-4 text-accent-fg" strokeWidth={2.5} />Power</h2>
          <div className="flex items-center gap-2">
            {targetWatts !== null && <TargetChip value={formatMetricWithUnit("power", targetWatts, "W")} />}
            <SourcePreference metric={power} metricKey="power" label="Power" {...picker} />
          </div>
        </div>
        <div className="numeric mt-2 flex items-baseline gap-3 text-accent-fg">
          <span className="text-[clamp(7rem,15vw,14rem)] font-extrabold leading-[.85] tracking-tight">{formatLivePower(displayWatts)}</span>
          <span className="text-3xl font-semibold text-muted">W</span>
          {targetWatts !== null && sample !== null && <Delta sample={sample} target={targetWatts} band={targetBand} />}
        </div>
        <SourceWarning text={missingSourceText(power, picker.sourceName)} />
        {children}
      </div>
      <div className="power-trace mt-4 flex h-28 flex-col xl:h-auto xl:min-h-24 xl:flex-1">
        {trace && <Sparkline buckets={trace.buckets} window={trace.window} color="var(--accent)" target={trace.target} />}
      </div>
    </article>
    <MissingSourceChoices metrics={metrics} visible={["power", ...shown.flatMap(tile => "metric" in tile ? [tile.metric] : [])]}
      {...picker} />
    {(shown.length > 0 || available.length > 0) && <div className="metric-tiles grid gap-3 border-t border-line"
      style={{ gridTemplateColumns: `repeat(${Math.min(shown.length || 1, 4)}, minmax(0, 1fr))` }}>
      {shown.map((tile, index) => {
        const { id, label, unit, Icon, color } = tile;
        const role = "metric" in tile ? tile.metric : null;
        const metric = role ? find(role) : undefined;
        const value = "format" in tile ? tile.format({ activeMs, power: displayWatts, ftpWatts, rideTotals }) : formatMetric(tile.metric, metric?.value ?? null);
        return <article key={id} className="card metric-tile relative grid gap-1 overflow-hidden px-4 pb-6 pt-5"
          data-dashboard-edit-tile={!!saveTiles || undefined}>
          <div className={role ? "flex items-center pr-6" : "flex items-center"}>
            <h2 className="card-title flex min-w-0 items-center gap-2 whitespace-nowrap !tracking-[.06em]"><Icon className="size-4 flex-none" style={{ color }} strokeWidth={2.5} /><span className="truncate">{label}</span></h2>
            {role && <div className="absolute right-2 top-2"><SourcePreference metric={metric} metricKey={role} label={label} {...picker} /></div>}
          </div>
          <div className="numeric flex items-baseline gap-2">
            <span className="text-3xl font-bold leading-none 2xl:text-4xl">{value}</span>
            {unit && <span className="text-lg font-semibold text-muted">{unit}</span>}
          </div>
          <SourceWarning text={missingSourceText(metric, picker.sourceName)} />
          {saveTiles && <div className="mt-1 flex gap-1 [&_button]:size-8 [&_button]:min-h-0 [&_button]:p-0">
            <button type="button" className="ghost" aria-label={`Move ${label} left`}
              disabled={index === 0} onClick={() => editTile({ kind: "move", metric: id, direction: -1 }, `Move ${label} left`, `Move ${label} right`)}>
              <ArrowLeft className="size-4" />
            </button>
            <button type="button" className="ghost" aria-label={`Move ${label} right`}
              disabled={index === shown.length - 1} onClick={() => editTile({ kind: "move", metric: id, direction: 1 }, `Move ${label} right`, `Move ${label} left`)}>
              <ArrowRight className="size-4" />
            </button>
            <button type="button" className="ghost" aria-label={`Remove ${label}`}
              disabled={!!removeLimit} title={removeLimit} onClick={() => editTile({ kind: "remove", metric: id }, "Add metric")}>
              <X className="size-4" />
            </button>
          </div>}
        </article>;
      })}
      {available.length > 0 && <DropdownMenu.Root>
        <DropdownMenu.Trigger asChild>
          <button type="button" aria-label="Add metric" className="min-w-0 border-dashed">
            <Plus className="size-4" />Add metric
          </button>
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content align="start" sideOffset={8} className="info-pop" onCloseAutoFocus={event => {
            const pending = focusAfterEdit.current;
            if (!pending?.menuClosing) return;
            // Wait for Radix to release its focus trap before focusing the new tile.
            pending.menuClosing = false;
            if (restoreEditFocus()) event.preventDefault();
          }}>
            {available.map(([id, { label }]) => <DropdownMenu.Item key={id}
              className="cursor-pointer rounded-md px-2 py-1.5 text-sm outline-none data-[highlighted]:bg-control"
              onSelect={() => editTile({ kind: "add", metric: id }, `Move ${label} left`)}>{label}</DropdownMenu.Item>)}
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>}
    </div>}
  </section>;
}

type SourcePickerProps = {
  busy: boolean;
  sourceName: (source: MetricSource) => string;
  prefer: (metric: SensorRole, source: MetricSource | null) => void;
};

export function MissingSourceChoices({ metrics, visible = [], ...picker }: SourcePickerProps & {
  metrics: LiveMetric[]; visible?: SensorRole[];
}) {
  return [...Object.values(rideMetrics), distanceMetric].map(({ metric: role, label }) => {
    if (visible.includes(role)) return null;
    const metric = metrics.find(item => item.metric === role);
    const warning = missingSourceText(metric, picker.sourceName);
    if (!warning) return null;
    return <div key={role} className="flex items-center gap-2">
      <SourceWarning text={warning} />
      <SourcePreference metric={metric} metricKey={role} label={label} {...picker} />
    </div>;
  });
}

function note(role: SensorRole, metric: LiveMetric | undefined) {
  if (metric?.value == null) return "Missing · waiting for data";
  if (role === "distance") return `Session total · ${distanceDescription(metric.distanceMethod)}`;
  if (metric.virtualSpeed) return "Live · Virtual speed";
  return metric.estimated ? "Live · estimated" : "Live · measured";
}

function missingSourceText(metric: LiveMetric | undefined, sourceName: SourcePickerProps["sourceName"]) {
  if (metric?.virtualSpeed) return null;
  const preferred = metric?.preferred ?? null;
  return preferred && !preferred.available
    ? `${sourceName(preferred)} unavailable. Choose a source or wait for it to return.` : null;
}

function SourceWarning({ text }: { text: string | null }) {
  return text && <p className="text-sm text-warn" role="status">{text}</p>;
}

function SourcePreference({ metric, metricKey, label, busy, sourceName, prefer }: SourcePickerProps & {
  metric: LiveMetric | undefined; metricKey: SensorRole; label: string;
}) {
  const candidates = metric?.candidates ?? [];
  const preferred = metric?.preferred ?? null;
  const preferredKey = sourceKey(preferred);
  const options = preferred && !candidates.some(source => sourceKey(source) === preferredKey) ? [...candidates, preferred] : candidates;
  return <Popover align="end" collisionPadding={0} className="w-72 gap-3"
    trigger={
      <button className="ghost min-h-0 size-8 rounded-lg p-0" aria-label={`Details and source · ${label}${preferred ? ` · ${sourceName(preferred)}` : " · Automatic"}`}>
        <SlidersHorizontal className="size-4" />
      </button>
    }>
    <div>
      <p className="font-semibold">{label} · {note(metricKey, metric)}</p>
      <p className="text-muted">{missingSourceText(metric, sourceName) ?? (metric?.source
        ? `${metric.source.available ? "From" : "Last from"} ${sourceName(metric.source)}` : "No current source")}</p>
    </div>
    {metric?.virtualSpeed ? <p className="note">Virtual speed uses your selected power source and body weight. Speed and distance sensor preferences apply in Trainer mode.</p> : <label>Preferred source · {label}
      <select value={preferredKey} disabled={busy} onChange={event => prefer(metricKey, options.find(source => sourceKey(source) === event.target.value) ?? null)}>
        <option value="">Automatic</option>
        {options.map(source => <option value={sourceKey(source)} key={sourceKey(source)}>{sourceName(source)}{source.available ? "" : " · unavailable"}</option>)}
      </select>
    </label>}
    {!metric?.virtualSpeed && <p className="note">Automatic picks the best available sensor and falls back when one drops out.</p>}
  </Popover>;
}

function TargetChip({ value }: { value: string }) {
  return <span className="target-chip flex flex-col items-end leading-tight">
    <span className="text-xs font-semibold uppercase tracking-widest text-muted">Target</span>
    <span className="numeric text-xl font-bold">{value}</span>
  </span>;
}

function Delta({ sample, target, band }: { sample: number; target: number; band?: Extract<WorkoutTargetStatus, { kind: "power" }> }) {
  const value = sample - target;
  const rounded = Math.round(value);
  const close = band && band.lower_watts < band.upper_watts ? sample >= band.lower_watts && sample <= band.upper_watts
    : Math.abs(value) <= Math.max(5, target * .03);
  return <span className={`numeric rounded-lg px-2 py-0.5 text-2xl font-bold ${close ? "text-muted" : "text-warn"}`}>
    {rounded > 0 ? "+" : ""}{rounded}
  </span>;
}

export function Sparkline({ buckets, window, color, target = null }: {
  buckets: PowerBucket[]; window: ReturnType<typeof liveTimeWindow>; color: string; target?: number | null;
}) {
  const fill = `trace${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  const visible = buckets.filter(({ atMs }) => atMs >= window.startMs && atMs <= window.startMs + window.durationMs);
  const startMs = visible[0]?.atMs ?? window.startMs;
  const width = Math.max(liveBucketMs, (visible.at(-1)?.atMs ?? startMs) - startMs);
  const height = 100;
  // Scale to the ridden range (with headroom) so efforts and drift are visible, not a flat line near the top.
  let high = target ?? 0, low = target ?? Infinity, known = 0;
  for (const { value } of visible) {
    if (value === null) continue;
    high = Math.max(high, value);
    low = Math.min(low, value);
    known++;
  }
  const span = Math.max(high - low, 40);
  const max = high + span * .25, min = Math.max(0, low - span * .5);
  const y = (value: number) => height - ((value - min) / (max - min)) * height;
  const segments: [TracePoint, ...TracePoint[]][] = [];
  let segment: [TracePoint, ...TracePoint[]] | undefined;
  let previousPausedMs: number | undefined;
  for (const { atMs, value, pausedMs } of visible) {
    if (value === null) { segment = undefined; continue; }
    const x = atMs - startMs;
    const point = { x, y: y(value).toFixed(1) };
    const previous = segment?.at(-1);
    if (segment && previous && pausedMs === previousPausedMs && x - previous.x === liveBucketMs) segment.push(point);
    else {
      segment = [point];
      segments.push(segment);
    }
    previousPausedMs = pausedMs;
  }
  const paths = segments.map(points => traceSegment(points, height));
  if (known < 2) return null;
  return <svg viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" className="min-h-0 w-full flex-1" aria-hidden>
    <defs><linearGradient id={fill} x1="0" x2="0" y1="0" y2="1">
      <stop offset="0" stopColor={color} stopOpacity=".28" /><stop offset="1" stopColor={color} stopOpacity="0" />
    </linearGradient></defs>
    {target !== null && <line x1="0" x2={width} y1={y(target)} y2={y(target)} stroke="var(--text)" strokeOpacity=".35" strokeDasharray="6 6" vectorEffect="non-scaling-stroke" />}
    <path d={paths.map(path => path.area).join("")} fill={`url(#${fill})`} />
    <path d={paths.map(path => path.line).join("")} fill="none" stroke={color} strokeWidth="2" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
  </svg>;
}
