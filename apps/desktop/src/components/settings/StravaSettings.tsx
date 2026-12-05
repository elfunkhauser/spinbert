import { Share2 } from "lucide-react";
import { memo, useCallback, useEffect, useRef, useState } from "react";
import connectWithStrava from "../../assets/connect-with-strava.png";
import { Card, InfoTip } from "../base/ui";
import { trainingClient } from "../../bindings";
import { errorMessage } from "../../hooks/useTrainingSession";
import type { StravaStatus } from "../../generated/bindings";

type Notice = { kind: "success" | "actionError" | "refreshError"; message: string };
const QUEUE_REFRESH_MS = 15_000;

export const StravaSettings = memo(function StravaSettings() {
  const [status, setStatus] = useState<StravaStatus>();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice>();
  const version = useRef(0);

  const refresh = useCallback(async () => {
    const request = ++version.current;
    try {
      const value = await trainingClient.stravaStatus();
      if (request === version.current) {
        setStatus(value);
        setNotice(current => current?.kind === "refreshError" ? undefined : current);
      }
    } catch (cause) {
      if (request === version.current) setNotice({ kind: "refreshError", message: errorMessage(cause) });
    }
  }, []);
  useEffect(() => {
    const update = () => void refresh();
    update();
    window.addEventListener("focus", update);
    return () => { ++version.current; window.removeEventListener("focus", update); };
  }, [refresh]);
  const hasQueuedRides = (status?.pending ?? 0) > 0;
  useEffect(() => {
    if (!hasQueuedRides) return;
    let active = true;
    let timer = setTimeout(check, QUEUE_REFRESH_MS);
    async function check() {
      await refresh();
      if (active) timer = setTimeout(check, QUEUE_REFRESH_MS);
    }
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [hasQueuedRides, refresh]);

  async function act(action: () => Promise<void>, success?: string) {
    setBusy(true);
    setNotice(undefined);
    try {
      await action();
      if (success) setNotice({ kind: "success", message: success });
    } catch (cause) {
      setNotice({ kind: "actionError", message: errorMessage(cause) });
    } finally {
      await refresh();
      setBusy(false);
    }
  }

  return <Card icon={Share2} title="Strava" id="strava-settings-title">
    <p className="note">Automatically upload newly saved rides as FIT files. <InfoTip label="About Strava uploads">Files can include heart rate, power and other recorded metrics. Your Strava visibility settings apply.</InfoTip></p>
    {!status && !notice && <p role="status" className="text-sm">Checking Strava connection…</p>}
    {status && (status.configured ? (
      <p role="status" className="flex items-center gap-1.5 text-sm">
        {status.reachable && <span className={`dot ${status.connected ? "live" : ""}`} />}
        {status.reachable ? status.connected ? "Connected to Strava" : "Strava is disconnected" : "Strava service unavailable"}
      </p>
    ) : (
      <p role="status" className="flex items-center gap-1.5 text-sm"><span className="dot" />{status.message ?? "Strava service unavailable"}</p>
    ))}
    {(status?.configured || notice) && <div className="button-row">
      {status?.configured && status.reachable && !status.connected && <button type="button" className="rounded-sm border-0 bg-transparent p-0 active:transform-none" disabled={busy}
        onClick={() => void act(trainingClient.connectStrava, "Finish signing in, then return here.")}>
        <img src={connectWithStrava} alt="Connect with Strava" width={237} height={48} />
      </button>}
      {status?.configured && status.connected && <button type="button" disabled={busy}
        onClick={() => void act(trainingClient.disconnectStrava)}>Disconnect Strava</button>}
      <button type="button" disabled={busy} onClick={() => void refresh()}>Check connection</button>
    </div>}
    {status?.configured && <>
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={status.automatic} disabled={busy || (!status.automatic && (!status.connected || !status.uploadsAvailable))}
          onChange={event => {
            const enabled = event.target.checked;
            void act(() => trainingClient.setStravaAutomatic(enabled));
          }} />
        Automatically upload newly saved rides
      </label>
      <p className="note">Turning uploads off or disconnecting clears pending uploads. Saved rides stay in Spinbert.</p>
      {status.pending > 0 && <p role="status" className="text-sm">Queued rides: {status.pending}</p>}
      {status.message && <p role="status" className="text-sm">{status.message}</p>}
    </>}
    {notice?.kind === "success" && <p role="status" className="text-sm">{notice.message}</p>}
    {notice && notice.kind !== "success" && <p role="alert" className="error">{notice.message}</p>}
  </Card>;
});
