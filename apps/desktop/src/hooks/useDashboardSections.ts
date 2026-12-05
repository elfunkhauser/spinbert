import { useEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import type { DashboardMetric, DashboardSection, WorkoutPlacement } from "../generated/bindings";
import { errorMessage } from "./useTrainingSession";

type Preferences = { hidden: DashboardSection[]; tiles: DashboardMetric[]; placement: WorkoutPlacement };
type State = Omit<Preferences, "hidden"> & { kind: "loading"; hidden: DashboardSection[] | null }
  | Preferences & ({ kind: "saving" | "unavailable" }
  | { kind: "load_failed"; message: string }
  | { kind: "ready"; error?: string });

const defaults: Preferences = { hidden: [], tiles: [], placement: "main" };
const desktopTiles: DashboardMetric[] = ["heart_rate", "distance", "cadence", "speed"];
const phoneTiles: DashboardMetric[] = ["heart_rate", "cadence", "distance", "speed"];

export function useDashboardSections(ready: boolean | null, storageRevision: number, phone = false) {
  const [stored, setState] = useState<State>({ ...defaults, kind: "loading", hidden: null });
  const state: State = ready === false ? { kind: "unavailable", ...defaults } : stored;
  const [reload, setReload] = useState(0);
  const generation = useRef(0);
  const pending = useRef<Promise<Preferences & { error?: string }> | null>(null);
  useEffect(() => {
    if (!ready) return;
    const current = generation.current;
    setState(previous => ({ ...previous, kind: "loading" }));
    void Promise.all([trainingClient.hiddenDashboardSections(), trainingClient.dashboardTiles(), trainingClient.workoutPlacement()]).then(([hidden, tiles, placement]) => {
      if (current === generation.current) setState({ kind: "ready", hidden, tiles, placement });
    }).catch(error => {
      if (current === generation.current) setState(previous => ({
        ...previous, kind: "load_failed", hidden: previous.hidden ?? defaults.hidden, message: errorMessage(error),
      }));
    });
    return () => { generation.current++; pending.current = null; };
  }, [ready, reload, storageRevision]);

  async function save<K extends keyof Preferences>(key: K, update: (value: Preferences[K]) => Preferences[K],
    persist: (value: Preferences[K]) => Promise<void>) {
    if (state.kind !== "ready" && state.kind !== "saving") return;
    const current = generation.current;
    setState(previous => previous.kind === "ready" || previous.kind === "saving"
      ? { ...previous, [key]: update(previous[key]), kind: "saving" } : previous);
    // Apply each edit to the last successful write, so a failed edit can be rolled back independently.
    const previous = pending.current ?? Promise.resolve({ ...state, error: undefined });
    const write = previous.then(async saved => {
      if (current !== generation.current) return saved;
      const value = update(saved[key]);
      try {
        await persist(value);
        return { ...saved, [key]: value };
      } catch (error) {
        const message = errorMessage(error);
        return { ...saved, error: saved.error ? `${saved.error} ${message}` : message };
      }
    });
    pending.current = write;
    const saved = await write;
    if (pending.current === write) {
      pending.current = null;
      setState({ ...saved, kind: "ready" });
    }
  }

  return {
    state: { ...state, tiles: state.tiles.length ? state.tiles : phone ? phoneTiles : desktopTiles },
    isVisible: (section: DashboardSection) => state.hidden !== null && !state.hidden.includes(section),
    setVisible(section: DashboardSection, visible: boolean) {
      return save("hidden", hidden => visible ? hidden.filter(value => value !== section) : [...hidden, section],
        trainingClient.saveHiddenDashboardSections);
    },
    setTiles(tiles: DashboardMetric[]) {
      return save("tiles", () => tiles, trainingClient.saveDashboardTiles);
    },
    setPlacement(placement: WorkoutPlacement) {
      return save("placement", () => placement, trainingClient.saveWorkoutPlacement);
    },
    reload: () => setReload(value => value + 1),
  };
}
