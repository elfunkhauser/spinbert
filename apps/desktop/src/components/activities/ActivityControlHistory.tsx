import { useState } from "react";
import { useControlHistory } from "../../hooks/useControlHistory";
import { HistoricalWorkoutPlan } from "./HistoricalWorkoutPlan";
import { formatTime, formatTimestamp } from "../../lib/presentation";
import { controlEventPageSize, controlProcedurePageSize, workoutContextPageSize, type ControlHistoryOffsets, type HistoricalEventDetail } from "../../generated/bindings";

function EventDescription({ value }: { value: HistoricalEventDetail }) {
  switch (value.kind) {
    case "request": return <span>Accepted request · {value.command} · {value.deviceId} · connection {value.generation}</span>;
    case "workout": return <span>{value.description} · workout {value.executionId}</span>;
    case "binding": return <span>Prepared reconnect · {value.deviceId} · connection {value.generation} · workout {value.executionId}</span>;
    default: { const exhaustive: never = value; return exhaustive; }
  }
}
export function ControlHistoryPanel({ model }: { model: ReturnType<typeof useControlHistory> }) {
  const { state, plan, offsets } = model;
  if (state.kind === "loading") return <p role="status" className="text-sm">Loading trainer history…</p>;
  if (state.kind === "failed") return <div><p role="alert" className="error">{state.message}</p><button onClick={model.reload}>Retry trainer history</button></div>;
  const history = state.value;
  const baseline = history.baseline;
  const pages = (section: keyof ControlHistoryOffsets, count: number, size: number) => <div className="button-row">
    <button disabled={offsets[section] === 0} onClick={() => model.page(section, Math.max(0, offsets[section] - size))}>Previous {section === "workouts" ? "saved plans" : section}</button>
    <button disabled={count < size} onClick={() => model.page(section, offsets[section] + size)}>More {section === "workouts" ? "saved plans" : section}</button>
  </div>;
  return <section className="grid gap-2" aria-label="Trainer and workout evidence">
    <p>Historical observations only. Accepted requests may be superseded before sending. A Bluetooth write is not a trainer acknowledgement; neither is measured power. Acknowledgement does not prove physical resistance or pedalling power.</p>
    <button onClick={model.reload}>Refresh trainer history</button>
    <h4 className="mt-3 text-sm font-semibold">Trainer at recording start</h4>
    {baseline ? <>
      <p>{baseline.deviceId} · connection {baseline.generation} · {baseline.state} · native control {baseline.ready ? "available at that observation" : "unavailable at that observation"}</p>
      <p>Requested · {baseline.requested ?? "Not recorded"} · last acknowledged · {baseline.acknowledged ?? "Not recorded"}</p>
      <p>Pending at start · {baseline.pending ?? "None observed"} · queued · {baseline.queued ?? "None observed"}</p>
      {baseline.stopRequired && <p>Stop was not confirmed at this observation.</p>}
    </> : <p>No trainer start observation was recorded. This does not prove that no trainer was connected.</p>}
    <h4 className="mt-3 text-sm font-semibold">Accepted requests and workout events</h4>
    {history.events.length === 0 && <p>No recorded events on this page.</p>}
    <ol className="prose-list">{history.events.map(event => <li key={event.sequence}>{formatTime(event.elapsedMs, true)} · <EventDescription value={event.detail} /></li>)}</ol>
    {pages("events", history.events.length, controlEventPageSize)}
    <h4 className="mt-3 text-sm font-semibold">Issued trainer procedures</h4>
    {history.procedures.length === 0 && <p>No issued procedures recorded on this page.</p>}
    <ol className="prose-list">{history.procedures.map(procedure => <li key={`${procedure.generation}:${procedure.operation}`}>
      <strong>{procedure.command} · {procedure.conclusion}</strong>
      <p>Issued {formatTimestamp(procedure.issuedUtcMs, "iso")}{procedure.beforeRecording ? " · before recording started" : ` · ${formatTime(procedure.activityElapsedMs, true)} into recording`}</p>
      <p>{procedure.nativeWrite}{procedure.transportObservedUtcMs !== null && ` · observed ${formatTimestamp(procedure.transportObservedUtcMs, "iso")}`}{procedure.concludedUtcMs !== null && ` · conclusion observed ${formatTimestamp(procedure.concludedUtcMs, "iso")}`}</p>
      <details><summary>Command evidence</summary>
        <p>{procedure.deviceId} · connection {procedure.generation} · operation {procedure.operation} · origin {procedure.origin.kind}{"execution_id" in procedure.origin && procedure.origin.execution_id && ` · workout ${procedure.origin.execution_id}`}{procedure.origin.kind === "workout" && procedure.origin.ordinal !== null && ` · interval ${procedure.origin.ordinal + 1}`}</p>
        {!procedure.receiptTracking && <p>This legacy record has no receipt tracking.</p>}
        {procedure.receiptTracking && procedure.receipts.length === 0 && <p>No indication/status receipts were retained.</p>}
        <ul className="prose-list">{procedure.receipts.map((receipt, index) => <li key={index}>{receipt.kind} · received {formatTimestamp(receipt.receivedUtcMs, "iso")} · observed {formatTimestamp(receipt.observedUtcMs, "iso")} · {receipt.byteLength} bytes · prefix <code>{receipt.prefixHex || "empty"}</code></li>)}</ul>
        {procedure.omittedReceiptsAtLeast !== null && <p>At least {procedure.omittedReceiptsAtLeast} additional receipts were not retained.</p>}
      </details>
    </li>)}</ol>
    {pages("procedures", history.procedures.length, controlProcedurePageSize)}
    <h4 className="mt-3 text-sm font-semibold">Saved workout plans</h4>
    {history.workouts.length === 0 && <p>No saved workout context on this page.</p>}
    <ul className="prose-list">{history.workouts.map(workout => <li key={workout.executionId}><button onClick={() => void model.openPlan(workout.executionId)}>View saved plan · {workout.name}</button> · prepared {formatTimestamp(workout.preparedUtcMs)}</li>)}</ul>
    {pages("workouts", history.workouts.length, workoutContextPageSize)}
    {plan.kind === "loading" && <p role="status" className="text-sm">Loading saved workout plan…</p>}
    {plan.kind === "failed" && <div><p role="alert" className="error">{plan.message}</p><button onClick={() => void model.openPlan(plan.executionId)}>Retry saved plan</button></div>}
    {plan.kind === "ready" && <HistoricalWorkoutPlan plan={plan.value} />}
    {plan.kind !== "closed" && <button onClick={model.closePlan}>Close saved plan</button>}
  </section>;
}
function ControlHistoryContent({ activityId }: { activityId: string }) {
  return <ControlHistoryPanel model={useControlHistory(activityId)} />;
}
export function ActivityControlHistory({ activityId }: { activityId: string }) {
  const [expanded, setExpanded] = useState(false);
  return <details onToggle={event => setExpanded(event.currentTarget.open)}><summary className="card-title">Trainer and workout history</summary>
    {expanded && <ControlHistoryContent key={activityId} activityId={activityId} />}
  </details>;
}
