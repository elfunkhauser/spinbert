import { formatTime, formatWorkoutDistance } from "../../lib/presentation";
import type { useWorkoutFiles } from "../../hooks/useWorkoutFiles";

export function WorkoutFilePanel({ model, ready }: { model: ReturnType<typeof useWorkoutFiles>; ready: boolean }) {
  const { state } = model;
  if (state.kind === "closed") return null;
  if (state.kind === "message") return <p role={state.failed ? "alert" : "status"} className={state.failed ? "error" : "text-sm"}>{state.message}</p>;
  if (state.kind === "loading") return <p role="status" className="note text-sm">Preparing file preview…</p>;
  const preview = state.preview;
  const format = preview.format.toUpperCase();
  const importing = preview.direction === "import";
  const working = state.kind === "applying";
  return <section className="card gap-3 text-sm" aria-labelledby="workout-file-title">
    <h3 id="workout-file-title" className="card-title">{importing ? `Import ${format}` : `Export ${format}`} · {preview.name}</h3>
    <p>{preview.filename} · intervals: {preview.workout.occurrences} · timed portion {formatTime(preview.workout.timedMs)}</p>
    {preview.workout.distanceMm !== "0" && <p>Distance portion · {formatWorkoutDistance(preview.workout.distanceMm)} km</p>}
    {preview.workout.manualSteps !== "0" && <p>{preview.workout.manualSteps} {preview.workout.manualSteps === "1" ? "interval advances" : "intervals advance"} manually</p>}
    {preview.ftpWatts !== null && <p>FTP used for this conversion · {preview.ftpWatts} W</p>}
    <p className="note">{importing ? "These are the file's targets before saving locally." : "These are the proposed file targets after conversion."} Relative power and HR targets use the receiving athlete's FTP and maximum heart rate.</p>
    <p className="note">Sequence · {preview.sequence}</p>
    <ol className="prose-list">{preview.workout.intervals.map((interval, index) => <li key={index}>{interval.name} · {interval.ending} · {interval.target}</li>)}</ol>
    {preview.notices.length > 0 && <>
      <h4 className="text-sm font-semibold text-warn">Conversion changes</h4>
      <ul className="prose-list">{preview.notices.map((notice, index) => <li key={index}>
        {notice.occurrence !== null ? `Interval ${notice.occurrence + 1}` : "Workout"} · {notice.field}: {notice.message}
        {notice.maximumErrorMilliwatts !== null && <span> Numeric error bound · {notice.maximumErrorMilliwatts} mW in the saved context used for this preview.</span>}
      </li>)}</ul>
      <label className="check-field"><input type="checkbox" checked={state.accepted} disabled={working} onChange={event => model.accept(event.currentTarget.checked)} />Accept all listed conversion changes</label>
    </>}
    {state.feedback && <p className={state.feedback.kind === "error" ? "error" : ""} role={state.feedback.kind === "error" ? "alert" : "status"}>{state.feedback.message}</p>}
    <div className="button-row">
      <button className="primary" disabled={!ready || working || (preview.notices.length > 0 && !state.accepted)} onClick={() => void model.apply()}>
        {working ? "Saving…" : importing ? "Import workout" : `Export ${format} file`}
      </button>
      <button disabled={working} onClick={model.close}>Discard file preview</button>
    </div>
    <p className="note">Import/export keeps the existing workout unchanged. Receiver compatibility has not yet been verified.</p>
  </section>;
}
