import type { SavedComparison, SavedRide } from "../../generated/bindings";
import { formatMetricWithUnit, formatTime, formatTimestamp, rideListDateOptions, rideMetrics } from "../../lib/presentation";

export function ComparisonPicker({ ride, rides, value, onChange, onClose }: {
  ride: SavedRide; rides: SavedRide[]; value: string; onChange: (id: string) => void; onClose: () => void;
}) {
  const options = rides.filter(other => other.id !== ride.id);
  const option = (other: SavedRide) => <option key={other.id} value={other.id}>
    {formatTimestamp(other.startUtcMs, rideListDateOptions)} · {formatTime(other.activeMs)}
  </option>;
  const same = options.filter(other => other.workoutId === ride.workoutId);
  const different = options.filter(other => other.workoutId !== ride.workoutId);
  return <div className="flex flex-wrap items-end gap-2">
    <label className="min-w-48">Compare with
      <select value={value} onChange={event => onChange(event.currentTarget.value)}>
        <option value="">Choose a ride</option>
        {ride.workoutId ? <>
          {same.length > 0 && <optgroup label="Same workout">{same.map(option)}</optgroup>}
          {different.length > 0 && <optgroup label="Other rides">{different.map(option)}</optgroup>}
        </> : options.map(option)}
      </select>
    </label>
    <button className="ghost" onClick={onClose}>Close comparison</button>
  </div>;
}

export function ComparisonTable({ comparison, b, sameWorkout }: SavedComparison) {
  const { activeMs, elapsedMs, distanceM } = comparison;
  const rows: { label: string; a: string; b: string; delta: string; coverage?: { a?: string; b?: string } }[] = [
    ...[{ label: "Active time", value: activeMs }, { label: "Elapsed time", value: elapsedMs }].map(({ label, value }) => {
      const delta = BigInt(value.delta);
      const formatted = formatTime(String(delta < 0n ? -delta : delta));
      return { label, a: formatTime(value.a), b: formatTime(value.b), delta: sign(delta, formatted) };
    }),
    {
      label: "Distance",
      a: formatMetricWithUnit("distance", distanceM.a, "km"), b: formatMetricWithUnit("distance", distanceM.b, "km"),
      delta: metricDifference("distance", distanceM.delta, "km"),
    },
    ...Object.values(rideMetrics).map(({ key, metric, label, unit }) => {
      const { a, b, delta } = comparison[key];
      return {
        label, a: formatMetricWithUnit(metric, a?.mean ?? null, unit), b: formatMetricWithUnit(metric, b?.mean ?? null, unit),
        delta: metricDifference(metric, delta, unit), coverage: { a: a?.coverageMs, b: b?.coverageMs },
      };
    }),
  ];
  return <section className="card grid gap-3" aria-label="Comparison">
    <div className="flex flex-wrap items-center gap-2">
      <h4 className="card-title">Comparison</h4>
      {sameWorkout && <span className="pill">Same workout</span>}
    </div>
    <div className="summary-table"><table>
      <thead><tr className="align-top">
        <th scope="col">Metric</th><th scope="col">This ride</th>
        <th scope="col">Other ride <div className="note font-normal normal-case tracking-normal">{formatTimestamp(b.ride.startUtcMs)}</div></th>
        <th scope="col">Difference</th>
      </tr></thead>
      <tbody>{rows.map(({ label, a, b, delta, coverage }) => <tr key={label}>
        <th scope="row">{label}</th>
        <td className="tabular-nums">{a}{coverage?.a && <div className="note">coverage {formatTime(coverage.a)}</div>}</td>
        <td className="tabular-nums">{b}{coverage?.b && <div className="note">coverage {formatTime(coverage.b)}</div>}</td>
        <td className="tabular-nums">{delta}</td>
      </tr>)}</tbody>
    </table></div>
  </section>;
}

function sign(delta: number | bigint, formatted: string) {
  if (!/[1-9]/.test(formatted)) return formatted;
  return `${delta < 0 ? "−" : "+"}${formatted}`;
}

function metricDifference(metric: string, delta: number | null, unit: string) {
  return delta === null
    ? formatMetricWithUnit(metric, null, unit)
    : sign(delta, formatMetricWithUnit(metric, Math.abs(delta), unit));
}
