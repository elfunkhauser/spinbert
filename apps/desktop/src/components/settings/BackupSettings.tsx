import { DatabaseBackup } from "lucide-react";
import { useState } from "react";
import { Card, InfoTip } from "../base/ui";
import { trainingClient } from "../../bindings";
import { recordingAvailability } from "../../lib/presentation";
import { errorMessage } from "../../hooks/useTrainingSession";
import type { RecordingStatus, StorageTransferResult } from "../../generated/bindings";

type TransferState = StorageTransferResult
  | { kind: "idle" }
  | { kind: "working"; action: "backup" | "restore" }
  | { kind: "failed"; message: string };

export function BackupSettings({ recording, onRestored }: {
  recording: RecordingStatus | null;
  onRestored: () => void;
}) {
  const [state, setState] = useState<TransferState>({ kind: "idle" });
  const disabled = !recording || recording.storage === "unavailable" || state.kind === "working";
  const { unsaved } = recordingAvailability(recording);

  async function transfer(action: "backup" | "restore") {
    setState({ kind: "working", action });
    try {
      const result = await (action === "backup"
        ? trainingClient.backupActivities()
        : trainingClient.restoreActivities());
      setState(result);
      if (result.kind === "restored") onRestored();
    } catch (error) {
      setState({ kind: "failed", message: errorMessage(error) });
    }
  }

  return <Card icon={DatabaseBackup} title="Local data" id="backup-settings-title">
    <p className="note">Backup files contain unencrypted training data. <InfoTip label="What a backup includes">Includes saved activities, workouts and targets, device settings, FTP and heart-rate zones. Changes still waiting to save are excluded.</InfoTip></p>
    <div className="button-row">
      <button className="primary" disabled={disabled} onClick={() => void transfer("backup")}>Create backup</button>
      <button disabled={disabled || unsaved} onClick={() => void transfer("restore")}>Restore backup</button>
    </div>
    {unsaved && <p className="text-sm text-warn">Finish saving the current ride before restoring.</p>}
    {state.kind === "working" && <p role="status" className="text-sm">{state.action === "backup" ? "Creating backup…" : "Preparing restore…"}</p>}
    {state.kind === "cancelled" && <p role="status" className="text-sm">Cancelled. Current data is unchanged.</p>}
    {state.kind === "failed" && <p role="alert" className="error">{state.message}</p>}
    {state.kind === "saved" && <p role="status" className="text-sm">Backup saved: {state.filename}</p>}
    {state.kind === "restored" && <>
      <p role="status" className="text-sm">Local data restored. Reconnect your sensors before training.</p>
      <p className="note text-sm">Previous data kept for recovery: {state.recoveryFile}</p>
    </>}
  </Card>;
}
