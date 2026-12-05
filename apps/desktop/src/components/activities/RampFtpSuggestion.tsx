import { useEffect, useState } from "react";
import { trainingClient } from "../../bindings";
import type { FtpTestResult, RecordingStatus } from "../../generated/bindings";
import type { useAthleteSettings } from "../../hooks/useAthleteSettings";
import { errorMessage } from "../../hooks/useTrainingSession";

type Athlete = ReturnType<typeof useAthleteSettings>;

export function SavedRampFtpSuggestion({ activityId, executionId, recording, athlete }: { activityId: string; executionId?: string; recording?: RecordingStatus | null; athlete: Athlete }) {
  const [estimate, setEstimate] = useState<FtpTestResult | null>();
  const [completedAt] = useState(recording?.elapsedMs);
  const persisted = !completedAt || Number(recording?.persistedThroughMs) >= Number(completedAt);
  useEffect(() => {
    if (!persisted) return;
    let active = true;
    const result = executionId ? trainingClient.rampResult(activityId, executionId) : trainingClient.savedActivity(activityId).then(activity => activity.rampFtpEstimate);
    void result.then(
      value => { if (active) setEstimate(value); },
      () => { if (active) setEstimate(undefined); },
    );
    return () => { active = false; };
  }, [activityId, executionId, persisted]);
  if (executionId && estimate === null) return <p className="note">No FTP estimate. The ramp needs a full minute of continuous power.</p>;
  return estimate && <RampFtpSuggestion estimate={estimate} athlete={athlete} />;
}

export function RampFtpSuggestion({ estimate, athlete }: { estimate: FtpTestResult; athlete: Athlete }) {
  if (estimate.kind === "invalid") return <p className="note">No FTP estimate. {estimate.reason}</p>;
  return <FtpSuggestion estimate={estimate} athlete={athlete} />;
}

function FtpSuggestion({ estimate, athlete }: { estimate: Exclude<FtpTestResult, { kind: "invalid" }>; athlete: Athlete }) {
  const { ftpWatts } = estimate;
  const { state, save } = athlete;
  const currentFtp = "saved" in state ? state.saved?.ftpWatts ?? null : null;
  const canSave = "saved" in state && state.kind !== "saving";
  const [previousFtp, setPreviousFtp] = useState<number | null>();
  const [error, setError] = useState<string | null>(null);

  async function apply() {
    setError(null);
    try {
      if (await save({ field: "ftp", value: ftpWatts })) setPreviousFtp(currentFtp);
    } catch (error) {
      setError(errorMessage(error));
    }
  }

  return <div className="card grid justify-items-start gap-2 text-sm">
    <p><strong>Estimated FTP: {ftpWatts} W</strong> ({estimate.kind === "twenty_minute"
      ? `95% of your 20-minute average, ${estimate.averageWatts} W`
      : `75% of your best ramp minute, ${estimate.bestMinuteWatts} W`})</p>
    {estimate.kind === "ramp" && estimate.reachedCeiling && <p>You completed the highest available stage. Your FTP may be higher.</p>}
    {currentFtp === ftpWatts
      ? <p role="status">{previousFtp === undefined ? `Current FTP: ${ftpWatts} W`
        : previousFtp === null ? `FTP saved at ${ftpWatts} W.` : `FTP updated: ${previousFtp} W → ${ftpWatts} W.`}</p>
      : <>
        {currentFtp !== null && <p className="note">{currentFtp} W → {ftpWatts} W</p>}
        <button type="button" disabled={!canSave} onClick={() => void apply()}>Use as my FTP</button>
      </>}
    {error && <p role="alert" className="error">{error}</p>}
    {state.kind === "load_failed" && <p role="alert" className="error">{state.message} <button type="button" onClick={athlete.reload}>Retry loading athlete settings</button></p>}
  </div>;
}
