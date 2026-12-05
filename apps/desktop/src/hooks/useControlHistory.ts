import { useEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { errorMessage } from "./useTrainingSession";
import type { ControlHistoryOffsets, ControlHistoryPage, SavedWorkoutPlan } from "../generated/bindings";

type State = { kind: "loading" } | { kind: "failed"; message: string } | { kind: "ready"; value: ControlHistoryPage };
type Plan = { kind: "closed" } | { kind: "loading" } | { kind: "failed"; executionId: string; message: string } | { kind: "ready"; value: SavedWorkoutPlan };
export function useControlHistory(activityId: string) {
  const [offsets, setOffsets] = useState<ControlHistoryOffsets>({ events: 0, procedures: 0, workouts: 0 });
  const [revision, setRevision] = useState(0);
  const [state, setState] = useState<State>({ kind: "loading" });
  const [plan, setPlan] = useState<Plan>({ kind: "closed" });
  const planGeneration = useRef(0);
  useEffect(() => {
    let stale = false;
    setState({ kind: "loading" });
    void trainingClient.savedControlHistory(activityId, offsets).then(value => {
      if (!stale) setState({ kind: "ready", value });
    }).catch(error => { if (!stale) setState({ kind: "failed", message: errorMessage(error) }); });
    return () => { stale = true; };
  }, [activityId, offsets, revision]);
  useEffect(() => () => { planGeneration.current++; }, [activityId]);
  async function openPlan(executionId: string) {
    const current = ++planGeneration.current;
    setPlan({ kind: "loading" });
    try {
      const value = await trainingClient.savedWorkoutPlan(activityId, executionId);
      if (current === planGeneration.current) setPlan({ kind: "ready", value });
    } catch (error) { if (current === planGeneration.current) setPlan({ kind: "failed", executionId, message: errorMessage(error) }); }
  }
  return { state, plan, offsets, openPlan,
    reload: () => setRevision(value => value + 1),
    page: (section: keyof ControlHistoryOffsets, offset: number) => setOffsets(value => ({ ...value, [section]: offset })),
    closePlan: () => { planGeneration.current++; setPlan({ kind: "closed" }); },
  };
}
