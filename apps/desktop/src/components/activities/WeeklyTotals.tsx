import { useState } from "react";
import type { WeekTotal } from "../../generated/bindings";
import { formatMetricWithUnit, formatTime, formatTimestamp } from "../../lib/presentation";

const chartHeight = 56;
const barGap = 4;
const weekDateOptions = { day: "numeric", month: "short" } as const;

export function WeeklyTotals({ weeks }: { weeks: WeekTotal[] }) {
  const [hovered, setHovered] = useState<number | null>(null);
  if (!weeks.length) return null;

  const currentWeek = weeks.length - 1;
  const activeTimes = weeks.map(week => Number(week.activeMs));
  const maxActive = Math.max(1, ...activeTimes);
  const totalActive = weeks.reduce((sum, week) => sum + BigInt(week.activeMs), 0n);
  const hours = totalActive / 3_600_000n;
  const minutes = totalActive / 60_000n % 60n;
  const summaries = weeks.map((week, index) => {
    const label = index === currentWeek ? "This week" : `Week of ${formatTimestamp(week.startUtcMs, weekDateOptions)}`;
    const parts = [label, `${week.rideCount} ${week.rideCount === 1 ? "ride" : "rides"}`];
    if (week.rideCount > 0) parts.push(formatTime(week.activeMs));
    if (week.distanceM !== null) parts.push(formatMetricWithUnit("distance", week.distanceM, "km"));
    if (week.ridesWithoutDistance > 0) {
      parts.push(`${week.ridesWithoutDistance} ${week.ridesWithoutDistance === 1 ? "ride" : "rides"} without distance`);
    }
    return parts.join(" · ");
  });
  const selected = hovered ?? currentWeek;
  const width = `calc(${100 / weeks.length}% - ${barGap * (weeks.length - 1) / weeks.length}px)`;

  return <section className="weekly-totals mb-2 grid gap-2 border-b border-line pb-4">
    <h3 className="text-sm font-semibold">Last {weeks.length} weeks</h3>
    <svg className="block w-full" height={chartHeight} role="img"
      aria-label={`Active time per week for the last ${weeks.length} weeks, ${hours} h ${minutes} min in total`}>
      {weeks.map((week, index) => {
        const empty = week.rideCount === 0;
        const height = empty ? 2 : chartHeight * activeTimes[index] / maxActive;
        const x = `calc(${100 * index / weeks.length}% + ${barGap * index / weeks.length}px)`;
        return <rect key={week.startUtcMs} style={{ x, width }} y={chartHeight - height} height={height}
          fill={empty ? "var(--line)" : "var(--accent)"} opacity={index === currentWeek ? 1 : 0.6}
          onPointerEnter={() => setHovered(index)} onPointerLeave={() => setHovered(null)}>
          <title>{`${summaries[index]}${week.distanceIncludesEstimated ? " · includes estimated" : ""}`}</title>
        </rect>;
      })}
    </svg>
    <div className="flex justify-between text-xs text-muted">
      <span>{formatTimestamp(weeks[0].startUtcMs, weekDateOptions)}</span><span>This week</span>
    </div>
    <p className="text-sm tabular-nums">{summaries[selected]}
      {weeks[selected].distanceIncludesEstimated && <span className="note"> · includes estimated</span>}
    </p>
  </section>;
}
