import { useMemo, useState } from "react";
import type { PointerEvent } from "react";
import type { RideSeries, SavedActivity, SeriesBucket } from "../../generated/bindings";
import { formatMetricWithUnit, formatTime, rideMetrics, traceSegment, type TracePoint } from "../../lib/presentation";

const plotHeight = 88;
const labelBand = 16;

type RideChartData = { series: RideSeries; metrics: SavedActivity["metrics"] };

export function RideChart({ series, metrics, elapsedMs, other }: RideChartData & { elapsedMs: string; other?: RideChartData & { label: string } }) {
  const [hovered, setHovered] = useState<number | null>(null);
  const otherSeries = other?.series;
  const bucketCount = Math.max(series.power.length, otherSeries?.power.length ?? 0);
  const bucketMs = BigInt(series.bucketMs);
  const charts = useMemo(() => Object.values(rideMetrics).map(metric => {
    const buckets = series[metric.key];
    const otherBuckets = otherSeries?.[metric.key] ?? [];
    const max = Math.max(1, 1.1 * [...buckets, ...otherBuckets].reduce((peak, bucket) => Math.max(peak, bucket?.mean ?? 0), 0));
    const current = trace(buckets, max, metric.key === "power");
    const overlay = trace(otherBuckets, max, false);
    return { ...metric, buckets, otherBuckets, max, current, overlay, recorded: !!(current.solid || current.dashed || overlay.solid || overlay.dashed) };
  }), [series, otherSeries]);
  const recorded = charts.filter(chart => chart.recorded);
  const missing = charts.filter(chart => !chart.recorded);

  function hover(event: PointerEvent<SVGSVGElement>) {
    const { left, width } = event.currentTarget.getBoundingClientRect();
    const index = Math.floor((event.clientX - left) / width * bucketCount);
    setHovered(Math.max(0, Math.min(bucketCount - 1, index)));
  }

  return <section aria-label="Ride charts">
    {other && <div className="mb-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted">
      <span className="inline-flex items-center gap-2"><span aria-hidden="true" className="h-0.5 w-4 rounded-full bg-accent-fg" />This ride</span>
      <span className="inline-flex items-center gap-2"><span aria-hidden="true" className="h-0.5 w-4 rounded-full bg-accent-fg opacity-[.45]" />Other ride · {other.label}</span>
    </div>}
    <div className="grid gap-4">
      {recorded.map(({ key, metric, label, unit, color, buckets, otherBuckets, max, current, overlay }) => {
        const average = metrics.find(item => item.metric === metric)?.mean ?? null;
        const otherAverage = other?.metrics.find(item => item.metric === metric)?.mean ?? null;
        const value = hovered === null ? average : buckets[hovered]?.mean ?? null;
        const otherValue = hovered === null ? otherAverage : otherBuckets[hovered]?.mean ?? null;
        const display = formatMetricWithUnit(metric, value, unit);
        const otherDisplay = formatMetricWithUnit(metric, otherValue, unit);
        const averageLabel = average === null ? "" : `, average ${formatMetricWithUnit(metric, average, unit)}`;
        const otherAverageLabel = otherAverage === null ? "" : `, other ride average ${formatMetricWithUnit(metric, otherAverage, unit)}`;
        return <div key={key}>
          <div className="flex items-baseline justify-between gap-2">
            <h4 className="text-sm font-semibold">{label}</h4>
            <span className="text-sm tabular-nums">{display}{other && ` · ${otherDisplay}`}{(current.dashed || overlay.dashed) && <span className="note"> estimated</span>}</span>
          </div>
          <div className="relative">
            <svg role="img" aria-label={`${label} over the ride${averageLabel}${otherAverageLabel}`}
              className="block w-full" height={plotHeight} viewBox={`0 0 ${bucketCount} ${plotHeight}`} preserveAspectRatio="none"
              onPointerMove={hover} onPointerLeave={() => setHovered(null)}>
              {series.pauseSpans.map(([start, end]) => <rect key={start} x={Number(start) / Number(bucketMs)} y={0}
                width={Number(BigInt(end) - BigInt(start)) / Number(bucketMs)} height={plotHeight} fill="var(--line)" fillOpacity={0.5} />)}
              {current.area && <path d={current.area} fill={color} fillOpacity={0.12} />}
              <g fill="none" stroke={color} strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round">
                {overlay.solid && <path d={overlay.solid} vectorEffect="non-scaling-stroke" strokeOpacity={0.45} />}
                {overlay.dashed && <path d={overlay.dashed} vectorEffect="non-scaling-stroke" strokeOpacity={0.45} strokeDasharray="4 3" />}
                {current.solid && <path d={current.solid} vectorEffect="non-scaling-stroke" />}
                {current.dashed && <path d={current.dashed} vectorEffect="non-scaling-stroke" strokeDasharray="4 3" />}
              </g>
              {hovered !== null && <line x1={hovered} x2={hovered} y1={0} y2={plotHeight}
                stroke="var(--muted)" strokeWidth={1} vectorEffect="non-scaling-stroke" />}
            </svg>
            <span aria-hidden="true" className="pointer-events-none absolute left-1 top-0 text-xs text-muted">{formatMetricWithUnit(metric, max, unit)}</span>
          </div>
        </div>;
      })}
    </div>
    {recorded.length > 0 && <div className="mt-1 grid grid-cols-3 text-xs tabular-nums text-muted">
      <span>{formatTime("0")}</span>
      <span className="text-center">{formatTime(String(BigInt(elapsedMs) / 2n))}</span>
      <div className="flex justify-end gap-2">
        {hovered !== null && <span className="text-fg">At {formatTime(String(BigInt(hovered) * bucketMs))}</span>}
        <span>{formatTime(elapsedMs)}</span>
      </div>
    </div>}
    {missing.length > 0 && <p className="note text-sm">Not recorded: {missing.map(chart => chart.label).join(", ")}</p>}
  </section>;
}

function trace(buckets: (SeriesBucket | null)[], max: number, fill: boolean) {
  type Segment = { estimated: boolean; points: [TracePoint, ...TracePoint[]] };
  const segments: Segment[] = [];
  let segment: Segment | undefined;
  buckets.forEach((bucket, x) => {
    if (bucket === null) { segment = undefined; return; }
    const point = { x, y: (labelBand + (plotHeight - labelBand) * (1 - bucket.mean / max)).toFixed(1) };
    if (segment?.estimated === bucket.estimated) {
      segment.points.push(point);
    } else {
      const previous = segment?.points.at(-1);
      segment = { estimated: bucket.estimated, points: previous ? [previous, point] : [point] };
      segments.push(segment);
    }
  });
  let solid = "", dashed = "", area = "";
  for (const { estimated, points } of segments) {
    const first = points[0];
    const { line, area: segmentArea } = traceSegment(points, plotHeight);
    const stroke = points.length === 1 ? `${line}L${first.x},${first.y}` : line;
    if (estimated) dashed += stroke;
    else solid += stroke;
    if (fill) area += segmentArea;
  }
  return { solid, dashed, area };
}
