import { Activity } from "lucide-react";
import { memo, useState } from "react";
import { Card, InfoTip } from "../base/ui";
import { trainingClient } from "../../bindings";
import { errorMessage } from "../../hooks/useTrainingSession";

type DiagnosticsState = { kind: "idle" } | { kind: "loading" }
  | { kind: "failed"; message: string }
  | { kind: "preview"; report: string; exporting: boolean; message: string | null };

export const DiagnosticsSettings = memo(function DiagnosticsSettings() {
  const [state, setState] = useState<DiagnosticsState>({ kind: "idle" });
  const [deviceReport, setDeviceReport] = useState<string | null>(null);
  const [deviceMessage, setDeviceMessage] = useState("");
  async function previewDevice() {
    setDeviceMessage("");
    try { setDeviceReport(await trainingClient.deviceReport()); }
    catch (error) { setDeviceReport(null); setDeviceMessage(errorMessage(error)); }
  }
  async function copyDevice() {
    if (!deviceReport) return;
    try { await navigator.clipboard.writeText(deviceReport); setDeviceMessage("Copied."); }
    catch { setDeviceMessage("Select the report text and copy it manually."); }
  }
  async function preview() {
    setState({ kind: "loading" });
    try {
      const report = await trainingClient.previewDiagnostics();
      setState({ kind: "preview", report, exporting: false, message: null });
    } catch (error) {
      setState({ kind: "failed", message: errorMessage(error) });
    }
  }
  async function save(report: string) {
    setState({ kind: "preview", report, exporting: true, message: null });
    try {
      const filename = await trainingClient.exportDiagnostics(report);
      setState({ kind: "preview", report, exporting: false,
        message: filename === null ? "Export cancelled." : `Diagnostics saved: ${filename}` });
    } catch (error) {
      setState({ kind: "preview", report, exporting: false, message: errorMessage(error) });
    }
  }
  return <><Card icon={Activity} title="Device report" id="device-report-title">
    <p className="note">Review and edit the equipment details before copying.</p>
    <button className="justify-self-start" onClick={() => void previewDevice()}>{deviceReport ? "Refresh device report" : "Preview device report"}</button>
    {deviceReport !== null && <>
      <textarea aria-label="Device report text" rows={9} className="w-full font-mono text-sm" value={deviceReport}
        onChange={event => { setDeviceReport(event.target.value); setDeviceMessage(""); }} />
      <button className="justify-self-start" disabled={!deviceReport} onClick={() => void copyDevice()}>Copy device report</button>
    </>}
    {deviceMessage && <p role="status">{deviceMessage}</p>}
  </Card><Card icon={Activity} title="Private diagnostics" id="diagnostics-settings-title">
    <p className="note">Preview a local report. Nothing is uploaded. <InfoTip label="What diagnostics include">The report lists app versions, error categories and queue and lifecycle counters. It excludes workouts, measurements, device identifiers, timestamps and private paths.</InfoTip></p>
    {state.kind !== "preview" && <button className="justify-self-start" disabled={state.kind === "loading"} onClick={() => void preview()}>Preview diagnostics</button>}
    {state.kind === "loading" && <p role="status" className="text-sm">Preparing preview…</p>}
    {state.kind === "failed" && <p role="alert" className="error">{state.message}</p>}
    {state.kind === "preview" && <>
      <pre className="diagnostic-preview" aria-label="Diagnostic export preview">{state.report}</pre>
      <div className="button-row">
        <button className="primary" disabled={state.exporting} onClick={() => void save(state.report)}>Save preview as JSON</button>
        <button disabled={state.exporting} onClick={() => void preview()}>Refresh preview</button>
        <button disabled={state.exporting} onClick={() => setState({ kind: "idle" })}>Cancel preview</button>
      </div>
      {state.message && <p role="status" className="text-sm">{state.message}</p>}
    </>}
  </Card></>;
});
