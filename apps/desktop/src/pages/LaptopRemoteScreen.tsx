import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronsRight, Ellipsis, Pause, Play, ScanQrCode, TriangleAlert } from "lucide-react";
import { requestLocalNetworkAccess, trainingClient } from "../bindings";
import type { LaptopState, PhoneCommand, PhoneResult } from "../generated/bindings";
import { formatDuration, formatTime, formatWorkoutDistance } from "../lib/presentation";
import { Popover, PopoverClose } from "../components/base/ui";
import { useAppearance } from "../hooks/useAppearance";
import { errorMessage } from "../hooks/useTrainingSession";

const statusMaxAgeMs = 3000;
type PowerDelta = Extract<PhoneCommand, { kind: "power" }>["delta"];

export function LaptopRemoteScreen({ state, receivedAt }: { state: Exclude<LaptopState, { kind: "local" }>; receivedAt: number }) {
  useAppearance();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const power = useRef<{ queue: PowerDelta[] | null; accepted: { watts: number; at: number } | null }>({
    queue: null, accepted: null,
  });
  const freshUntil = useRef(0);
  const mounted = useRef(false);
  const cancelScan = useRef<(() => Promise<void>) | null>(null);
  const [scanning, setScanning] = useState(false);
  const [scanTimedOut, setScanTimedOut] = useState(false);
  const [, refreshExpiry] = useState(0);
  const remote = state.kind === "remote" ? state : null;
  const status = remote?.status;
  const workout = status?.workout;
  const target = status?.trainerWatts;
  const paused = status?.rideState === "paused";
  const expiresAt = receivedAt + statusMaxAgeMs - (status?.ageMs ?? 0);
  const fresh = !!remote?.connected && !!status && performance.now() <= expiresAt;
  const controlsDisabled = busy || !fresh;
  useLayoutEffect(() => () => {
    power.current = { queue: null, accepted: null };
  }, [remote?.connected, remote?.laptop]);
  useLayoutEffect(() => {
    freshUntil.current = fresh ? expiresAt : 0;
  }, [fresh, expiresAt]);
  useEffect(() => {
    if (!remote?.connected || !status) return;
    const timer = setTimeout(() => refreshExpiry(value => value + 1), expiresAt + 1 - performance.now());
    return () => clearTimeout(timer);
  }, [remote?.connected, status, expiresAt]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      void cancelScan.current?.().catch(() => {});
    };
  }, []);

  async function run(action: () => Promise<PhoneResult | void>) {
    if (pending.current) return;
    pending.current = true; setBusy(true); setError("");
    try {
      const result = await action();
      if (result?.kind === "refused") setError(result.reason);
    } catch (cause) { setError(errorMessage(cause)); }
    finally { pending.current = false; setBusy(false); }
  }
  const canSend = () => fresh && performance.now() <= expiresAt;
  function command(value: PhoneCommand) {
    if (!canSend()) return;
    void run(() => trainingClient.laptopCommand(value));
  }
  function nudge(delta: PowerDelta) {
    if (!canSend() || target == null) return;
    const batch = power.current;
    if (batch.queue) {
      batch.queue.push(delta);
      return;
    }
    if (pending.current) return;
    // Rust accepts the exact delta or refuses it. Older status frames can
    // still show the target from before a successful command.
    const statusAt = expiresAt - statusMaxAgeMs;
    let seenTarget = batch.accepted && batch.accepted.at >= statusAt ? batch.accepted.watts : target;
    void run(async () => {
      try {
        batch.queue = [delta];
        for (const step of batch.queue) {
          batch.accepted = null;
          if (performance.now() > freshUntil.current) {
            throw new Error("Wait for current laptop status.");
          }
          const result = await trainingClient.laptopCommand({ kind: "power", delta: step, seenTarget });
          if (batch !== power.current) return;
          if (result.kind === "refused") return result;
          seenTarget += step;
          batch.accepted = { watts: seenTarget, at: performance.now() };
        }
      } finally {
        batch.queue = null;
      }
    });
  }
  function scan() {
    void run(async () => {
      await requestLocalNetworkAccess();
      if (!mounted.current) return;
      const scanner = await import("@tauri-apps/plugin-barcode-scanner");
      if (await scanner.checkPermissions() !== "granted" && await scanner.requestPermissions() !== "granted") {
        throw new Error("Allow camera access in Settings to scan the laptop code.");
      }
      if (!mounted.current) return;
      let content: string;
      cancelScan.current = scanner.cancel;
      setScanning(true);
      const timer = setTimeout(() => setScanTimedOut(true), 20_000);
      try { ({ content } = await scanner.scan({ windowed: true, formats: [scanner.Format.QRCode] })); }
      catch (cause) {
        if (errorMessage(cause) === "cancelled") return;
        throw new Error("Camera unavailable. Try scanning again.");
      } finally {
        clearTimeout(timer);
        cancelScan.current = null;
        setScanning(false);
        setScanTimedOut(false);
      }
      if (mounted.current) await trainingClient.pairLaptop(content);
    });
  }
  const leave = () => void run(() => trainingClient.laptopMode("leave"));
  const notice = error || remote?.error || status?.error;
  if (scanning) return <main className="laptop-scanner flex h-full flex-col items-center justify-between p-4">
    <p className="pill bg-surface">Point the camera at the laptop code</p>
    {(error || scanTimedOut) && <p className="error bg-surface" role="alert">{error || "No code found yet."}</p>}
    <button onClick={() => void cancelScan.current?.().catch(() => setError("Could not close the camera."))}>Cancel scan</button>
  </main>;
  return <main className="laptop-remote scroll-area flex h-full flex-col gap-3 p-4">
    <header className="flex items-center gap-3">
      <button className="size-11 rounded-full border-0 bg-surface p-0" disabled={busy} onClick={leave} aria-label="Back to ride"><ChevronLeft /></button>
      <div className="min-w-0 flex-1"><h1 className="truncate text-base font-semibold">{remote ? remote.laptop : "Control a laptop"}</h1>
        {remote && <p className="flex items-center gap-2 text-sm text-muted"><span className={`dot ${fresh ? "connected" : "warn"}`} />{fresh ? "Connected" : "Reconnecting…"}</p>}
      </div>
      {remote && <Popover align="end" trigger={<button className="size-11 rounded-full border-0 bg-surface p-0" disabled={busy} aria-label="Laptop options"><Ellipsis /></button>}>
        <PopoverClose asChild><button onClick={() => void run(() => trainingClient.laptopMode("forget"))}>Forget laptop</button></PopoverClose>
      </Popover>}
    </header>
    {notice && <p role="alert" className="error">{notice}</p>}
    {remote && !fresh && <p role="status" className="flex items-center gap-2 rounded-xl bg-control p-3 text-xs text-warn">
      <TriangleAlert className="size-4 shrink-0" />{status && "Values are out of date. "}Controls will return with current laptop status.
    </p>}
    {!remote ? <>
      <section className="m-auto grid max-w-sm justify-items-center gap-4 py-5 text-center">
        <div className="grid size-28 place-items-center rounded-2xl border-2 border-dashed border-line text-muted"><ScanQrCode className="size-12" /></div>
        <h2 className="numeric text-3xl font-bold">Pair with your laptop</h2>
        <p className="note">Your trainer stays connected to the laptop.</p>
        <ol className="list-decimal space-y-2 rounded-2xl bg-surface py-4 pr-4 pl-9 text-left text-sm">
          <li>On the laptop, open Remote on the Ride screen.</li>
          <li>Turn on Phone remote to show the code.</li>
          <li>Join the same Wi-Fi network and scan the code here.</li>
        </ol>
      </section>
      <button className="primary" onClick={scan} disabled={busy}>Scan code</button>
    </> : <div className="laptop-remote-body flex flex-1 flex-col gap-4">
      <section aria-label="Laptop ride" className={`grid content-start gap-3 ${fresh ? "" : "opacity-50"}`}>
        <div><div className="flex items-center justify-between"><p className="eyebrow text-muted">Active time</p>
          <span className={`pill capitalize ${paused ? "text-warn" : "text-accent-fg"}`}>{status?.rideState === "recording" && <i className="dot live" />}{status?.rideState ?? "Waiting"}</span></div>
          <strong className="numeric mt-2 block text-6xl leading-none">{status && /^\d+$/.test(status.activeMs) ? formatTime(status.activeMs) : "—"}</strong>
        </div>
        {workout && <section className="grid gap-2 rounded-2xl bg-surface p-3">
          <p className="eyebrow text-muted">{workout.name} · {workout.seenInterval.ordinal + 1}/{workout.totalIntervals}</p>
          <h2 className="numeric text-2xl font-bold">{workout.interval}{status?.prescribedWatts != null && ` · ${status.prescribedWatts} W`}</h2>
          <div className="flex items-baseline justify-between gap-2 text-sm">
            <strong>{workout.remainingMs !== null ? `${formatDuration(Math.round(workout.remainingMs))} left`
              : workout.remainingMm !== null ? `${formatWorkoutDistance(String(workout.remainingMm))} km left` : "Manual interval"}</strong>
            <span className="text-right text-muted">{paused ? "Workout paused" : workout.nextInterval && `Next · ${workout.nextInterval}`}</span>
          </div>
          {workout.progress !== null && <progress aria-label="Interval progress" className="h-1.5 w-full accent-accent" value={workout.progress} max={100} />}
        </section>}
        <div className="grid grid-cols-2 gap-3">
          <section className="rounded-2xl bg-surface p-3"><h2 className="eyebrow text-muted">Power</h2><p><strong className="numeric text-5xl text-accent-fg">{status?.watts ?? "—"}</strong> W</p>
            <p className="note">Target {target == null ? "—" : `${target} W`}</p></section>
          <section className="rounded-2xl bg-surface p-3"><h2 className="eyebrow text-muted">Heart rate</h2><p><strong className="numeric text-4xl">{status?.heartRate ?? "—"}</strong> bpm</p></section>
        </div>
      </section>
      <section aria-label="Laptop controls" className="mt-auto grid gap-2">
        <button className="primary rounded-2xl text-xl" disabled={controlsDisabled || !status?.rideId || !(paused || status.rideState === "recording")}
          onClick={() => { if (status?.rideId) command({ kind: paused ? "resume" : "pause", seenRide: status.rideId }); }}>{paused ? <Play /> : <Pause />}{paused ? "Resume" : "Pause"}</button>
        <div className="grid grid-cols-4 gap-2">{([-10, -5, 5, 10] as const).map(delta => <button className="stepper rounded-xl" key={delta}
          disabled={!fresh || target == null} aria-label={`${delta > 0 ? "+" : ""}${delta} W`}
          onClick={() => nudge(delta)}>{delta > 0 ? "+" : "−"}{Math.abs(delta)}</button>)}</div>
        {fresh ? <button className="stepper rounded-xl" disabled={busy || !workout?.canAdvance}
          onClick={() => { if (workout) command({ kind: "next_interval", seenInterval: workout.seenInterval }); }}><ChevronsRight className="size-4" />{workout?.finishRamp ? "Finish ramp" : "Next interval"}</button>
          : <>
            {!remote.connected && window.spinbertLocalNetwork && <button className="ghost" disabled={busy}
              onClick={() => void run(requestLocalNetworkAccess)}>Reconnect</button>}
            <button className="ghost" disabled={busy} onClick={scan}>Scan again</button>
          </>}
      </section>
    </div>}
  </main>;
}
