import { useEffect, useState } from "react";
import { trainingClient } from "../bindings";
import type { RecordingStatus } from "../generated/bindings";

type Mode = "virtual" | "trainer";
const storageKey = "speed-display";

export function useSpeedDisplay(recording: RecordingStatus | null | undefined) {
  const [mode, setMode] = useState<Mode>(() => {
    try { return localStorage.getItem(storageKey) === "trainer" ? "trainer" : "virtual"; }
    catch { return "virtual"; }
  });
  const [saveError, setSaveError] = useState(false);
  const [busy, setBusy] = useState(false);
  const ready = !!recording;
  useEffect(() => {
    if (!ready) return;
    setBusy(true);
    trainingClient.setVirtualSpeed(mode === "virtual").catch(() => setSaveError(true))
      .finally(() => setBusy(false));
  }, [ready, mode]);
  return {
    mode, busy, saveError,
    needsWeight: mode === "virtual" && !!recording?.virtualSpeedNeedsWeight,
    select(next: Mode) {
      setMode(next);
      try { localStorage.setItem(storageKey, next); setSaveError(false); }
      catch { setSaveError(true); }
    },
  };
}
