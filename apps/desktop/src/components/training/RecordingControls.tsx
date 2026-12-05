import { useId, useState } from "react";
import { RideWarning } from "./RideWarning";
import { Flag, Pause, Play, RotateCcw, Timer } from "lucide-react";
import type { RecordingStatus } from "../../generated/bindings";
import { formatTime, recordingAvailability, recordingLabels } from "../../lib/presentation";
import { InfoTip, Popover, PopoverClose } from "../base/ui";

export function RecordingHeader({ recording, phone = false }: { recording: RecordingStatus | null; phone?: boolean }) {
  const { state, pending } = recordingAvailability(recording);
  const activeTime = formatTime(state === "completed" ? "0" : recording?.activeMs ?? "0");
  const storageUnavailable = recording?.storage === "unavailable";
  const status = <p role="status" className={storageUnavailable ? "text-sm text-warn" : "sr-only"}>
    {storageUnavailable ? "Recording unavailable · live metrics available" : recordingLabels[state] ?? state}
  </p>;
  const details = <>
    <span className="block">Total elapsed {formatTime(recording?.elapsedMs ?? "0")} · Saved through {formatTime(recording?.persistedThroughMs ?? "0")} · {pending} changes waiting to save</span>
    {recording?.sleepPrevention === "foreground_display" && <span className="block">The screen stays awake while Spinbert is open.</span>}
    {recording?.sleepPrevention === "active" && <span className="block">Keeping this computer awake while Spinbert is open. The display can sleep.</span>}
    {recording?.sleepPrevention === "active_with_display" && <span className="block">Keeping this computer and its display awake during the ride.</span>}
    {state === "paused" && recording?.pauseReason !== "system_sleep" && <span className="block">Live metrics continue. Recording is paused.</span>}
  </>;

  if (phone) return <>
    <Popover side="bottom" align="start" trigger={
      <button type="button" className="recording-timer ghost numeric" aria-label={`Recording details, active time ${activeTime}`}>{activeTime}</button>
    }>{details}</Popover>
    {status}
  </>;

  return <>
    <header className="flex items-center justify-between gap-3">
      <h2 className="card-title flex items-center gap-2"><Timer className="size-4 text-accent-fg" strokeWidth={2.25} />Active time</h2>
      {status}
    </header>
    <div className="flex items-start gap-2">
      <strong className="numeric block text-7xl font-bold leading-none tracking-tight">{activeTime}</strong>
      <InfoTip label="Recording details">{details}</InfoTip>
    </div>
  </>;
}


export function RecordingControls({ recording, busy, ready, start, pause, resume, finish, discard, reportedError, showHeader, headerRecording, hideActions }: {
  recording: RecordingStatus | null; busy: boolean; ready: boolean; showHeader: boolean; headerRecording?: boolean; hideActions: boolean;
  start: () => void; pause: () => void; resume: () => void; finish: () => void; discard: (activityId: string) => void; reportedError?: string | null;
}) {
  const { state, pending, inProgress, canStart } = recordingAvailability(recording);
  const activeRide = state === "recording" || state === "paused";
  const rideMenu = headerRecording && activeRide;
  const [shortRideId, setShortRideId] = useState<string | null>(null);
  const shortRide = activeRide && shortRideId !== null && shortRideId === recording?.activityId;
  const shortRideDescription = useId();
  const shortRideTitle = "Save this short ride?";
  const shortRideConfirmation = shortRide && <>
    <p className="font-semibold">{shortRideTitle}</p>
    <p id={shortRideDescription}>This ride is shorter than 5 minutes.</p>
    <div className="button-row">
      <PopoverClose asChild><button autoFocus className="primary" onClick={finish}>Save ride</button></PopoverClose>
      <PopoverClose asChild><button className="danger" onClick={() => discard(shortRideId)}>Discard ride</button></PopoverClose>
    </div>
  </>;
  const canResume = state === "paused" && !busy;
  const sleepPaused = state === "paused" && recording?.pauseReason === "system_sleep";
  const recordingWarning = state === "interrupted" ? recording?.error ?? "Recording stopped. Confirmed data is retained; check storage before starting again."
    : recording?.storage === "degraded" ? recording.error ?? "Some changes could not be saved. Check your storage." : null;
  return <section className="recording-panel card grid gap-5" aria-label="Activity recording">
    {showHeader && <RecordingHeader recording={recording} />}
    <div className="recording-actions grid grid-cols-2 gap-3 empty:hidden">
      {!hideActions && <>
        {canStart && <button className="primary xl col-span-2" disabled={busy || !ready || !recording} onClick={start}><Play className="size-5 fill-current" />Start ride</button>}
        {rideMenu && <Popover modal align="end" aria-label={shortRide ? shortRideTitle : "Ride actions"}
          aria-describedby={shortRide ? shortRideDescription : undefined} onOpenChange={() => setShortRideId(null)} trigger={
          <button className="primary xl" aria-label={state === "recording" ? "Pause ride" : "Paused"}
            onClick={state === "recording" ? pause : undefined}>
            {state === "recording" ? <><Pause className="size-5 fill-current" />Pause</> : <><Play className="size-5 fill-current" />Paused</>}
          </button>
        }>
          {shortRide ? shortRideConfirmation : <>
            {/* Keep Resume focusable while the pause command is pending. */}
            <PopoverClose asChild>
              <button className="primary min-h-11" aria-disabled={!canResume || undefined} onClick={event => {
                if (!canResume) event.preventDefault();
                else resume();
              }}>Resume</button>
            </PopoverClose>
            <PopoverClose asChild><button className="min-h-11" onClick={event => {
              if (recording?.confirmShortRide) {
                event.preventDefault();
                setShortRideId(recording.activityId);
              } else finish();
            }}>Finish &amp; save</button></PopoverClose>
          </>}
        </Popover>}
        {!rideMenu && state === "recording" && <button className="xl" aria-label="Pause ride" onClick={pause}><Pause className="size-5 fill-current" /><span>Pause<span className="action-detail"> ride</span></span></button>}
        {!rideMenu && state === "paused" && <button className="primary xl" disabled={busy} aria-label="Resume ride" onClick={resume}><Play className="size-5 fill-current" /><span>Resume<span className="action-detail"> ride</span></span></button>}
        {!rideMenu && inProgress && (state === "finishing"
          ? <button className="primary xl col-span-2" disabled={busy} onClick={finish}><Flag className="size-5 shrink-0" />Retry save</button>
          : <Popover modal align="end" aria-label={shortRide ? shortRideTitle : "Finish and save this ride?"}
              aria-describedby={shortRide ? shortRideDescription : undefined}
              onOpenChange={open => setShortRideId(open && recording?.confirmShortRide ? recording.activityId : null)} trigger={
            <button className="xl" aria-label="Finish & save"><Flag className="size-5 shrink-0" /><span>Finish<span className="action-detail"> &amp; save</span></span></button>
          }>
            {shortRide ? shortRideConfirmation : <>
              <p>Finish and save this ride?</p>
              <div className="button-row">
                {/* Keep riding comes first so the popover's initial focus cannot save on a stray Enter. */}
                <PopoverClose asChild><button>Keep riding</button></PopoverClose>
                <PopoverClose asChild><button onClick={finish} className="primary">Save ride</button></PopoverClose>
              </div>
            </>}
          </Popover>)}
        {state === "interrupted" && pending > 0 && <button className="xl col-span-2" disabled={busy} onClick={finish}><RotateCcw className="size-5" />Retry interrupted save</button>}
      </>}
    </div>
    {sleepPaused && <RideWarning role="status">Paused after system sleep. Your ride is retained. Reconnect your sensors using Disconnect then Connect, wait for fresh measurements, then choose Resume.</RideWarning>}
    {recordingWarning && recordingWarning !== reportedError && <RideWarning key={recordingWarning}>{recordingWarning}</RideWarning>}
    {recording?.sleepPrevention === "unavailable" && <RideWarning>Automatic sleep prevention is unavailable on this platform. Keep the computer awake during your ride.</RideWarning>}
    {recording && recording.sleepPrevention !== "foreground_display" && !recording.suspendObservationAvailable && <RideWarning>Automatic pause on system sleep is unavailable. Pause your ride before putting the computer to sleep.</RideWarning>}
  </section>;
}
