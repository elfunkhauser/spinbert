import { ActivityControlHistory } from "./ActivityControlHistory";
import { ComparisonPicker, ComparisonTable } from "./ActivityComparison";
import { DeleteActivityButton } from "./DeleteActivityButton";
import { ActivityExportButton } from "./ActivityExportButton";
import { RideChart } from "./RideChart";
import { WeeklyTotals } from "./WeeklyTotals";
import { Fragment, memo, useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, GitCompareArrows, RefreshCw, X } from "lucide-react";
import { errorMessage } from "../../hooks/useTrainingSession";
import { trainingClient } from "../../bindings";
import { savedRidePageSize, type RideSeries, type SavedActivity, type SavedComparison, type SavedRide, type WeekTotal } from "../../generated/bindings";
import { distanceDescription, formatMetric, formatMetricWithUnit, formatTime, formatTimestamp, lastWeekStarts, rideListDateOptions, rideMetrics } from "../../lib/presentation";
import { DetailBackButton, EmptyState, InfoTip } from "../base/ui";
import { RampFtpSuggestion } from "./RampFtpSuggestion";
import type { useAthleteSettings } from "../../hooks/useAthleteSettings";

type Charts = { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; series: RideSeries };
type Weekly = { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; weeks: WeekTotal[] };
type Detail = { kind: "closed" } | { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; activity: SavedActivity; charts: Charts };
type Comparison = { kind: "closed" } | { kind: "choosing" } | { kind: "loading"; otherId: string }
  | { kind: "error"; otherId: string; message: string }
  | { kind: "ready"; otherId: string; value: SavedComparison; series: RideSeries; otherSeries: RideSeries };
const labels = new Map<string, string>(Object.values(rideMetrics).map(({ metric, label, unit }) => [metric, `${label} · ${unit}`]));

export const ActivityHistory = memo(function ActivityHistory({ savedId, requestedRide, ready, athlete, phone, visible = true }: {
  savedId: string | null; requestedRide?: string | null; visible?: boolean; ready: boolean; phone: boolean; athlete: ReturnType<typeof useAthleteSettings>;
}) {
  const [rides, setRides] = useState<SavedRide[]>([]);
  const [page, setPage] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [weekly, setWeekly] = useState<Weekly>({ kind: "loading" });
  const [detail, setDetail] = useState<Detail>({ kind: "closed" });
  const [selected, setSelected] = useState<string | null>(null);
  const [comparison, setComparison] = useState<Comparison>({ kind: "closed" });
  const lastRow = useRef<HTMLButtonElement | null>(null);
  const request = useRef(0);
  const listRequest = useRef(0);
  const weeklyRequest = useRef(0);
  const comparisonRequest = useRef(0);
  async function load(offset: number) {
    const current = ++listRequest.current;
    setLoading(true); setError(null);
    try { const result = await trainingClient.savedRides(offset); if (current === listRequest.current) { setRides(result); setPage(offset); } }
    catch (error) { if (current === listRequest.current) setError(errorMessage(error)); }
    finally { if (current === listRequest.current) setLoading(false); }
  }
  function refresh(offset: number) {
    const current = ++weeklyRequest.current;
    setWeekly({ kind: "loading" });
    void trainingClient.weeklyTotals(lastWeekStarts(12)).then(
      weeks => { if (current === weeklyRequest.current) setWeekly({ kind: "ready", weeks }); },
      error => { if (current === weeklyRequest.current) setWeekly({ kind: "error", message: errorMessage(error) }); },
    );
    void load(offset);
  }
  useEffect(() => {
    if (ready) refresh(0);
    return () => { ++listRequest.current; ++weeklyRequest.current; };
  }, [savedId, ready]);
  useEffect(() => () => { ++request.current; ++comparisonRequest.current; }, []);
  useEffect(() => {
    if (requestedRide) void open(requestedRide);
  }, [requestedRide]);
  useEffect(() => {
    if (visible && !phone && !loading && !requestedRide && !selected && page === 0 && rides[0]) void open(rides[0].id);
  }, [visible, phone, loading, rides, page]);
  async function open(id: string) {
    const current = ++request.current;
    closeComparison();
    setSelected(id);
    setDetail({ kind: "loading" });
    try {
      const activity = await trainingClient.savedActivity(id);
      if (current !== request.current) return;
      setDetail({ kind: "ready", activity, charts: { kind: "loading" } });
      try {
        const series = await trainingClient.savedActivitySeries(id);
        if (current === request.current) setDetail({ kind: "ready", activity, charts: { kind: "ready", series } });
      } catch (error) {
        if (current === request.current) setDetail({ kind: "ready", activity, charts: { kind: "error", message: errorMessage(error) } });
      }
    } catch (error) { if (current === request.current) setDetail({ kind: "error", message: errorMessage(error) }); }
  }
  function close() { ++request.current; closeComparison(); setSelected(null); setDetail({ kind: "closed" }); }
  function closeComparison() { ++comparisonRequest.current; setComparison({ kind: "closed" }); }
  async function compare(id: string, otherId: string) {
    const current = ++comparisonRequest.current;
    if (!otherId) { setComparison({ kind: "choosing" }); return; }
    setComparison({ kind: "loading", otherId });
    try {
      const value = await trainingClient.savedComparison(id, otherId);
      if (current !== comparisonRequest.current) return;
      const { bucketMs } = value.comparison;
      const [series, otherSeries] = await Promise.all([
        trainingClient.savedActivitySeries(id, bucketMs),
        trainingClient.savedActivitySeries(otherId, bucketMs),
      ]);
      if (current === comparisonRequest.current) setComparison({ kind: "ready", otherId, value, series, otherSeries });
    } catch (error) {
      if (current === comparisonRequest.current) setComparison({ kind: "error", otherId, message: errorMessage(error) });
    }
  }
  const activity = detail.kind === "ready" ? detail.activity : null;
  const ride = activity?.ride;
  const comparisonOpen = rides.length >= 2 && comparison.kind !== "closed";
  const otherId = comparisonOpen && "otherId" in comparison && rides.some(item => item.id === comparison.otherId) ? comparison.otherId : "";
  const compared = otherId && comparison.kind === "ready" ? comparison : null;
  return <section className="activity-history flex min-h-0 flex-1" aria-label="Saved rides">
    <div hidden={phone && detail.kind !== "closed"} className="flex w-[360px] flex-none flex-col border-r border-line">
      <header className="flex items-center justify-between gap-2 px-5 pb-3 pt-5">
        <h2 className="card-title">Saved rides</h2>
        <button className="ghost size-9 min-h-0 p-0" aria-label="Refresh rides" disabled={loading || !ready} onClick={() => refresh(page)}><RefreshCw className={`size-4 ${loading ? "animate-spin" : ""}`} /></button>
      </header>
      <div className="scroll-area flex-1 px-3">
        {ready && (rides.length > 0 || page > 0) && <div className="px-2">
          {weekly.kind === "loading" && <p role="status" className="note text-sm">Loading weekly totals…</p>}
          {weekly.kind === "error" && <p role="alert" className="error">{weekly.message}</p>}
          {weekly.kind === "ready" && <WeeklyTotals weeks={weekly.weeks} />}
        </div>}
        {(!ready || loading) && <p role="status" className="note px-2 text-sm">Loading saved rides…</p>}
        {error && <p role="alert" className="error mx-2">{error}</p>}
        {ready && !loading && !error && rides.length === 0 && <div className="p-2"><EmptyState title={page === 0 ? "No saved rides yet." : "No older rides."}>{page === 0 && "Finish and save a ride to see it here."}</EmptyState></div>}
        <ul className="grid gap-1 p-0">{rides.map(ride => <li key={ride.id} className="list-none"><button onClick={event => { lastRow.current = event.currentTarget; void open(ride.id); }} aria-current={selected === ride.id}
            className="h-auto w-full justify-start gap-3 rounded-xl border-transparent bg-transparent px-2 py-2.5 text-left hover:enabled:border-transparent hover:bg-control aria-[current=true]:bg-control">
            <span className="grid size-11 flex-none place-items-center rounded-xl bg-raised leading-none">
              <span className="numeric text-lg font-bold">{formatTimestamp(ride.startUtcMs, { day: "numeric", numberingSystem: "latn" }, "—")}</span>
              <span className="text-[9px] font-semibold uppercase text-muted">{formatTimestamp(ride.startUtcMs, { month: "short" }, "")}</span>
            </span>
            <span className="grid min-w-0 flex-1 gap-0.5">
              <span className="truncate text-sm font-semibold">{formatTimestamp(ride.startUtcMs, rideListDateOptions)}</span>
              <span className="flex items-center gap-2 text-xs font-normal text-muted">
                <span className="numeric text-sm text-fg">{formatTime(ride.activeMs)}</span> active
                {ride.state !== "completed" && <span className="text-warn">· {ride.state}</span>}
              </span>
            </span>
          </button></li>)}</ul>
      </div>
      <div className="flex justify-between gap-2 border-t border-line p-3">
        <button className="ghost" disabled={loading || page === 0} onClick={() => { closeComparison(); void load(Math.max(0, page - savedRidePageSize)); }}><ChevronLeft className="size-4" />Newer rides</button>
        <button className="ghost" disabled={loading || rides.length < savedRidePageSize} onClick={() => { closeComparison(); void load(page + savedRidePageSize); }}>Older rides<ChevronRight className="size-4" /></button>
      </div>
    </div>

    <div hidden={phone && detail.kind === "closed"} className={`scroll-area min-w-0 flex-1 ${phone ? "p-0" : "p-6"}`}>
      {phone && detail.kind !== "closed" && <DetailBackButton label="History" onBack={close} returnFocus={lastRow} />}
      {detail.kind === "closed" && <div className="card"><EmptyState title="Select a ride">Summaries, ride export and trainer history appear here.</EmptyState></div>}
      {detail.kind !== "closed" && <div className={`mx-auto grid max-w-5xl gap-5 ${phone ? "px-4 pb-4 pt-1" : ""}`} aria-label="Saved activity summary">
        {detail.kind === "loading" && <p role="status" className="note text-sm">Loading activity…</p>}
        {detail.kind === "error" && <p role="alert" className="error">{detail.message} Select a ride to retry.</p>}
        {detail.kind === "ready" && activity && ride && <Fragment key={ride.id}>
          <header className="flex flex-wrap items-start justify-between gap-4">
            <div>
              <p className="eyebrow">{ride.state}</p>
              <h3 className="numeric text-4xl font-bold uppercase">{formatTimestamp(ride.startUtcMs)}</h3>
              {ride.interruptionReason && <p className="text-sm text-warn">Interrupted · {ride.interruptionReason}</p>}
            </div>
            <div className={`flex items-start ${phone ? "gap-1 [&_button]:px-2" : "flex-wrap gap-2"}`}>
              <ActivityExportButton activityId={ride.id} />
              {rides.length >= 2 && <button className="ghost" aria-expanded={comparisonOpen}
                onClick={() => { if (comparisonOpen) closeComparison(); else setComparison({ kind: "choosing" }); }}><GitCompareArrows className="size-4" />Compare</button>}
              <DeleteActivityButton activityId={ride.id} onDeleted={() => { close(); refresh(0); }} />
              {!phone && <button className="ghost size-10 p-0" aria-label="Close summary" onClick={close}><X className="size-4" /></button>}
            </div>
          </header>
          {activity.rampFtpEstimate && <RampFtpSuggestion estimate={activity.rampFtpEstimate} athlete={athlete} />}
          {comparisonOpen && <ComparisonPicker ride={ride} rides={rides} value={otherId} onChange={id => void compare(ride.id, id)} onClose={closeComparison} />}
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <Stat label="Active" value={formatTime(ride.activeMs)} />
            <Stat label="Elapsed" value={formatTime(ride.elapsedMs)} />
            <Stat label="Paused" value={formatTime(activity.pausedMs)} />
            <Stat label="Distance" value={formatMetricWithUnit("distance", activity.distanceM, "km")} />
          </div>
          {otherId && comparison.kind === "loading" && <p role="status" className="note text-sm">Loading comparison…</p>}
          {otherId && comparison.kind === "error" && <p role="alert" className="error">{comparison.message} Choose a ride to retry.</p>}
          {compared ? <>
            <ComparisonTable {...compared.value} />
            <RideChart key={compared.otherId} series={compared.series} metrics={compared.value.a.metrics}
              elapsedMs={BigInt(compared.value.comparison.elapsedMs.a) > BigInt(compared.value.comparison.elapsedMs.b)
                ? compared.value.comparison.elapsedMs.a : compared.value.comparison.elapsedMs.b}
              other={{ series: compared.otherSeries, metrics: compared.value.b.metrics, label: formatTimestamp(compared.value.b.ride.startUtcMs) }} />
          </> : <>
            {detail.charts.kind === "loading" && <p role="status" className="note text-sm">Loading ride charts…</p>}
            {detail.charts.kind === "error" && <p role="alert" className="error">{detail.charts.message} Select a ride to retry.</p>}
            {detail.charts.kind === "ready" && <RideChart series={detail.charts.series} metrics={activity.metrics} elapsedMs={ride.elapsedMs} />}
          </>}
          {/* Averages live in the table below with their coverage and sources; no second copy as tiles. */}
          <div className="card grid gap-3">
            <div className="summary-table ride-averages"><table><caption>Ride averages <InfoTip label="About ride averages">Averages are weighted by recorded time. Missing time is excluded.</InfoTip></caption>
              <thead><tr><th>Metric</th><th>Average</th><th>Recorded</th><th>Missing</th><th>Sources</th></tr></thead>
              <tbody>{activity.metrics.map(metric => <tr key={metric.metric}>
                <th scope="row">{labels.get(metric.metric) ?? metric.metric}{metric.estimated && " · estimated"}</th>
                <td className="numeric text-base">{formatMetric(metric.metric, metric.mean)}</td><td><span className="mobile-column-label">Recorded </span>{formatTime(metric.coverageMs)}</td>
                <td><span className="mobile-column-label">Missing </span>{formatTime(metric.missingActiveMs)}</td><td className="text-muted">{metric.sources.join(", ") || "No measurements"}</td>
              </tr>)}</tbody></table></div>
            <p className="note">{distanceDescription(activity.distanceMethod)}: {formatMetricWithUnit("distance", activity.distanceM, "km")} · coverage {formatTime(activity.distanceCoverageMs)} · sources {activity.distanceSources.join(", ") || "No measurements"}</p>
          </div>
          <div className="card text-sm"><ActivityControlHistory activityId={ride.id} /></div>
        </Fragment>}
      </div>}
    </div>
  </section>;
});

function Stat({ label, value }: { label: string; value: string }) {
  return <div className="card grid gap-1 p-4">
    <span className="card-title">{label}</span>
    <span className="numeric text-3xl font-bold">{value}</span>
  </div>;
}
