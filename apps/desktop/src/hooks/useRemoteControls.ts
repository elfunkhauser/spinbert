import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { errorMessage, type useTrainingSession } from "./useTrainingSession";
import { createRemoteNavigation, modalSelector } from "../lib/remoteNavigation";
import { defaultRemoteBindings, isShortcut, readRememberedRemote, readRemoteSettings, rememberedRemoteKey, remoteStorageKey, remoteBinding, type RemoteBindings, type RemoteShortcut } from "../lib/remotePreferences";
import { usePhoneRemote } from "./usePhoneRemote";
import { canAdvanceWorkout } from "../components/training/WorkoutProgress";
import { canNudge } from "../components/settings/TrainerSettings";
import type { PhoneCommand, PhoneResult, ClickSide, InputEvent } from "../generated/bindings";

export function decideRemoteButton(receivedAtMs: string, {
  now, inputNotBefore, contextChangedAt, focused, modalVisible, shortcut,
}: {
  now: number;
  inputNotBefore: number;
  contextChangedAt: number;
  focused: boolean;
  modalVisible: () => boolean;
  shortcut: RemoteShortcut | undefined;
}) {
  const receivedAt = Number(receivedAtMs);
  const age = now - receivedAt;
  if (!focused || !Number.isFinite(age) || age < 0 || age > 500 || receivedAt <= inputNotBefore) return { kind: "ignore" } as const;
  if (shortcut === undefined) return { kind: "navigate" } as const;
  if (receivedAt <= contextChangedAt || modalVisible()) return { kind: "ignore" } as const;
  return { kind: "shortcut", shortcut } as const;
}

type Action = { kind: "pause" | "resume" | "next_interval" } | Pick<Extract<PhoneCommand, { kind: "power" }>, "kind" | "delta">;
const refused = (reason: string): PhoneResult => ({ kind: "refused", reason });

const disconnectedClicks: Record<ClickSide, { lastInput: Date | null } | null> = { left: null, right: null };

export function useRemoteControls(session: ReturnType<typeof useTrainingSession>, view: string, setView: (view: string) => void, nextInterval: string | null = null) {
  const [settings, setSettings] = useState(readRemoteSettings);
  const [status, setStatus] = useState("Disconnected");
  const [clicks, setClicks] = useState(disconnectedClicks);
  const connected = clicks.right !== null;
  const rightOnly = connected && !clicks.left?.lastInput;
  const leftUsable = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [shortcutNotice, setShortcutNotice] = useState("");
  const [announcement, announce] = useState("");
  const [selection, choose] = useState<HTMLSelectElement | null>(null);
  const [navigation] = useState(() => createRemoteNavigation(announce, choose));
  const inputNotBefore = useRef(Date.now());
  const contextChangedAt = useRef(Date.now());
  useLayoutEffect(() => { contextChangedAt.current = Date.now(); }, [
    session.snapshot?.workout?.executionId, session.snapshot?.workout?.revision, session.snapshot?.workout?.state.kind,
    session.snapshot?.recording?.activityId, session.snapshot?.recording?.state, session.snapshot?.trainerControl?.generation, settings.bindings,
  ]);
  const operation = useRef(0);
  const startupChecked = useRef(false);
  const pending = useRef(false);
  const mounted = useRef(true);
  const pendingConnect = useRef<Promise<() => Promise<void>> | null>(null);
  const resetNavigation = () => { navigation.clear(); choose(null); setShortcutNotice(""); };
  useLayoutEffect(() => { inputNotBefore.current = Date.now(); resetNavigation(); }, [view, navigation]);
  useEffect(() => {
    mounted.current = true;
    const reset = () => { inputNotBefore.current = Date.now(); navigation.clear(); choose(null); };
    window.addEventListener("blur", reset);
    window.addEventListener("focus", reset);
    const pointerReset = (event: PointerEvent) => {
      inputNotBefore.current = Date.now();
      if (event.target instanceof Element && event.target.closest("dialog[open]")) return;
      reset();
    };
    document.addEventListener("pointerdown", pointerReset);
    return () => {
      mounted.current = false; ++operation.current;
      window.removeEventListener("blur", reset); window.removeEventListener("focus", reset); document.removeEventListener("pointerdown", pointerReset);
      navigation.clear();
      if (pendingConnect.current) void pendingConnect.current.then(dispose => dispose()).catch(() => {});
    };
  }, [navigation]);
  const [nudgeRevision, setNudgeRevision] = useState(0);
  const workout = session.snapshot?.workout ?? null;
  const canAdvance = canAdvanceWorkout(workout, session.ready, session.busy !== null);
  const modalVisible = () => selection !== null || Array.from(document.querySelectorAll<HTMLElement>(modalSelector)).some(element => element.getClientRects().length > 0);
  async function run(action: Action, phoneId?: string): Promise<PhoneResult> {
    if (phoneId && modalVisible()) return refused("Close the dialog on the laptop first.");
    const state = session.snapshot?.recording?.state;
    if (!session.ready) return refused("The training session is not ready.");
    switch (action.kind) {
      case "pause":
      case "resume":
        if (state !== "paused" && state !== "recording") return refused("Start a ride before using Pause / Resume.");
        if (action.kind === "resume" && state === "paused" && session.busy !== null) return refused("Pause or resume is temporarily unavailable.");
        return session[action.kind](phoneId);
      case "power": {
        if (!canNudge(session.snapshot?.trainerControl ?? null, session.busy !== null, session.cleanupRequested)) {
          return refused("Power adjustment unavailable. Connect a controllable trainer and set an ERG target first.");
        }
        setNudgeRevision(revision => revision + 1);
        return session.nudge(action.delta, phoneId);
      }
      case "next_interval": {
        if (!workout || (workout.state.kind !== "running" && workout.state.kind !== "paused")) return refused("Start a workout before using Next interval.");
        if (!canAdvance) return refused("Next interval is unavailable. Resume the workout and retry.");
        return session.workoutAction({ kind: "next", execution_id: workout.executionId, revision: workout.revision }, phoneId);
      }
    }
  }
  const phone = usePhoneRemote(session.snapshot, session.powerDisplay.watts, nextInterval, session.error, canAdvance,
    request => run(request.command, request.id));
  function shortcut(action: RemoteShortcut) {
    if (action === "show_ride" || action === "show_workouts") { setView(action === "show_ride" ? "ride" : "workouts"); return; }
    if (action === "none") return;
    const command: Action = action === "pause_resume" ? { kind: session.snapshot?.recording?.state === "paused" ? "resume" : "pause" }
      : action === "next_interval" ? { kind: "next_interval" } : { kind: "power", delta: action === "power_up" ? 5 : -5 };
    void run(command).then(result => { if (result.kind === "refused") setShortcutNotice(result.reason); });
  }
  function showDisconnected(message: string | null) {
    leftUsable.current = false;
    setClicks(disconnectedClicks);
    setStatus("Disconnected");
    setError(message);
  }
  const handler = useRef<(event: InputEvent) => void>(() => {});
  useLayoutEffect(() => { handler.current = event => {
    switch (event.kind) {
      case "side_connected":
      case "side_input": {
        const lastInput = event.kind === "side_input" ? new Date() : null;
        if (event.side === "left") leftUsable.current = lastInput !== null;
        setClicks(previous => ({ ...previous, [event.side]: { lastInput } }));
        break;
      }
      case "left_unavailable":
        if (leftUsable.current) resetNavigation();
        leftUsable.current = false;
        setClicks(previous => ({ ...previous, left: event.disconnected ? null : { lastInput: null } }));
        break;
      case "ready":
        setStatus("Connected. Press and release one button on each controller to arm it.");
        try { localStorage.setItem(rememberedRemoteKey, JSON.stringify(event.deviceIds)); }
        catch { setError("Connected, but Spinbert couldn't remember your remote for next time."); }
        break;
      case "disconnected":
        ++operation.current;
        showDisconnected(event.message); resetNavigation();
        break;
      case "button": {
        const decision = decideRemoteButton(event.receivedAtMs, {
          now: Date.now(), inputNotBefore: inputNotBefore.current, contextChangedAt: contextChangedAt.current,
          focused: document.hasFocus(), shortcut: remoteBinding(event.button, settings.bindings, leftUsable.current), modalVisible,
        });
        if (decision.kind === "ignore") return;
        if (decision.kind === "navigate") {
          switch (event.button) {
            case "left": case "right": case "up": case "down": navigation.move(event.button); break;
            case "a": navigation.confirm(); break;
            case "b": navigation.back(); break;
            case "plus": case "minus": case "y": case "z": break;
            default: { const exhaustive: never = event.button; return exhaustive; }
          }
          return;
        }
        setShortcutNotice("");
        shortcut(decision.shortcut);
        break;
      }
      default: { const exhaustive: never = event; return exhaustive; }
    }
  }; });
  async function connect(deviceIds?: ReturnType<typeof readRememberedRemote>) {
    if (pending.current || !session.ready) return;
    startupChecked.current = true;
    pending.current = true;
    const token = ++operation.current;
    leftUsable.current = false;
    setClicks(disconnectedClicks); setBusy(true); setError(null); setStatus(deviceIds ? "Reconnecting remote…" : "Scanning for controllers…");
    const request = trainingClient.connectRemote(event => {
      if (mounted.current && operation.current === token && !(pending.current && event.kind === "button")) handler.current(event);
    }, deviceIds);
    pendingConnect.current = request;
    try { await request; }
    catch (cause) { if (mounted.current && token === operation.current) { ++operation.current; showDisconnected(errorMessage(cause)); } }
    finally { pending.current = false; if (mounted.current) setBusy(false); }
  }
  const hasSnapshot = session.snapshot !== null;
  useEffect(() => {
    if (startupChecked.current || !session.ready || !hasSnapshot || session.busy !== null) return;
    startupChecked.current = true;
    const deviceIds = readRememberedRemote();
    if (deviceIds) void connect(deviceIds);
  }, [session.ready, hasSnapshot, session.busy]);

  async function disconnect() {
    if (pending.current) return;
    pending.current = true;
    ++operation.current; setBusy(true); resetNavigation();
    try {
      const dispose = await pendingConnect.current;
      await dispose?.();
      pendingConnect.current = null;
      showDisconnected(null);
      try { localStorage.removeItem(rememberedRemoteKey); }
      catch { setError("Disconnected, but Spinbert couldn't forget your remote."); }
    }
    catch (cause) { showDisconnected(errorMessage(cause)); }
    finally { pending.current = false; if (mounted.current) setBusy(false); }
  }
  function save(bindings: RemoteBindings) {
    let persistenceError = false;
    try { localStorage.setItem(remoteStorageKey, JSON.stringify({ version: 1, ...bindings })); }
    catch { persistenceError = true; }
    setSettings({ bindings, persistenceError });
  }
  function bind(button: keyof RemoteBindings, value: string) {
    if (isShortcut(value)) save({ ...settings.bindings, [button]: value });
  }
  let displayStatus = status;
  if (rightOnly) {
    const pairing = clicks.left ? "Press and release a left arrow for paired navigation." : "Wake both controllers and reconnect for paired navigation.";
    displayStatus = `Right controller only. Plus +5 W, B −5 W, Y pauses or resumes, Z advances the interval. ${pairing}`;
  } else if (clicks.left?.lastInput && clicks.right?.lastInput) {
    displayStatus = "Ready. Arrows navigate; A enters/confirms; B goes back.";
  }
  const controlLaptop = hasSnapshot && window.spinbertMobile ? () => {
    if (session.busy || pending.current) { setError("Wait for the current operation to finish."); return; }
    pending.current = true;
    setBusy(true); setError(null);
    void trainingClient.laptopMode("enter").catch(cause => setError(errorMessage(cause))).finally(() => {
      pending.current = false;
      setBusy(false);
    });
  } : undefined;
  return { ...settings, phone, controlLaptop, run, nudgeRevision, status: displayStatus, clicks, rightOnly, connected, busy: busy || !session.ready, error, announcement, shortcutNotice, selection, closeSelection: () => choose(null),
    connect, disconnect, bind, reset: () => save({ ...defaultRemoteBindings }) };
}
