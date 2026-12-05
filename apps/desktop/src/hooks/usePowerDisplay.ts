import { useState } from "react";
import type { RecordingStatus } from "../generated/bindings";

const storageKey = "power-display";
type Mode = "3s" | "instant";

export function usePowerDisplay(recording: RecordingStatus | null | undefined) {
  const [mode, setMode] = useState<Mode>(() => {
    try { return localStorage.getItem(storageKey) === "instant" ? "instant" : "3s"; }
    catch { return "3s"; }
  });
  const [saveError, setSaveError] = useState(false);
  const watts = mode === "instant" ? recording?.metrics.find(metric => metric.metric === "power")?.value
    : recording?.threeSecondPower;
  return {
    watts: watts ?? null, mode, saveError,
    select(next: Mode) {
      setMode(next);
      try { localStorage.setItem(storageKey, next); setSaveError(false); }
      catch { setSaveError(true); }
    },
  };
}
