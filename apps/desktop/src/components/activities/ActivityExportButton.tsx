import { useState } from "react";
import { Download } from "lucide-react";
import { trainingClient } from "../../bindings";
import { errorMessage } from "../../hooks/useTrainingSession";
import type { ActivityExportFormat, ActivityExportResult } from "../../generated/bindings";

type ExportState = ActivityExportResult | { kind: "idle" } | { kind: "working" } | { kind: "failed"; message: string };
export function ActivityExportButton({ activityId }: { activityId: string }) {
  const [state, setState] = useState<ExportState>({ kind: "idle" });
  const [format, setFormat] = useState<ActivityExportFormat>("fit");
  async function save() {
    setState({ kind: "working" });
    try { const result = await trainingClient.exportActivity(activityId, format); setState(result); }
    catch (error) { setState({ kind: "failed", message: errorMessage(error) }); }
  }
  return <div className="grid max-w-xs gap-2">
    <label className="grid gap-1">
      Export format
      <select value={format} disabled={state.kind === "working"} onChange={event => {
        setFormat(event.target.value as ActivityExportFormat);
        setState({ kind: "idle" });
      }}>
        <option value="fit">FIT</option>
        <option value="tcx">TCX</option>
        <option value="csv">CSV</option>
      </select>
    </label>
    <button className="primary" disabled={state.kind === "working"} onClick={() => void save()}><Download className="size-4" />{state.kind === "working" ? "Exporting…" : `Export as ${format.toUpperCase()}`}</button>
    {state.kind === "cancelled" && <p role="status" className="note text-sm">Export cancelled.</p>}
    {state.kind === "failed" && <p role="alert" className="error">{state.message}</p>}
    {state.kind === "saved" && <><p role="status" className="note text-sm text-accent-fg">Saved {state.filename}</p><ul className="prose-list text-xs">{state.warnings.map(warning => <li key={warning}>{warning}</li>)}</ul></>}
  </div>;
}
