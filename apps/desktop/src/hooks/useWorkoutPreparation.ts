import { useCallback, useEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { errorMessage } from "./useTrainingSession";
import type { WorkoutPreparation, WorkoutSelection } from "../generated/bindings";

type WorkoutChoice = { workoutId: string; name: string; erg: boolean; requiresFtp: boolean; heartRateZoneCount: number | null };
type Draft = WorkoutChoice & { heartRate: boolean; selections: WorkoutSelection[] };
type State = { kind: "closed" }
  | { kind: "editing" | "preparing"; draft: Draft; reference: WorkoutPreparation | null; message: string | null }
  | { kind: "reviewed" | "starting"; draft: Draft; preparation: WorkoutPreparation; accepted: boolean };

// Preparation drafts only. Rust owns execution, clocks and validated targets.
export function useWorkoutPreparation(startWorkout: typeof trainingClient.startWorkout, onStarted?: () => void) {
  const [state, setState] = useState<State>({ kind: "closed" });
  const generation = useRef(0);
  // The native host stores one prepared execution. Serialize requests when a draft changes mid-review.
  const pending = useRef(Promise.resolve());
  useEffect(() => () => { generation.current++; }, []);
  const draft = "draft" in state ? state.draft : null;
  const reference = "preparation" in state ? state.preparation : "reference" in state ? state.reference : null;
  function change(next: Draft) {
    generation.current++;
    setState({ kind: "editing", draft: next, reference, message: null });
  }
  const review = useCallback(async () => {
    if (!draft || state.kind === "starting" || state.kind === "preparing") return;
    const current = ++generation.current;
    setState({ kind: "preparing", draft, reference, message: null });
    const request = pending.current.then(() => {
      if (current !== generation.current) return null;
      return trainingClient.prepareWorkout({
        workoutId: draft.workoutId, erg: draft.erg, heartRate: draft.heartRate, selections: draft.selections,
        executionId: crypto.randomUUID(), activityId: crypto.randomUUID(),
      });
    });
    pending.current = request.then(() => {}, () => {});
    try {
      const preparation = await request;
      if (preparation && current === generation.current) setState({ kind: "reviewed", draft, preparation, accepted: false });
    } catch (error) {
      if (current === generation.current) setState({ kind: "editing", draft, reference, message: errorMessage(error) });
    }
  }, [draft, reference, state.kind]);
  async function start() {
    if (state.kind !== "reviewed") return;
    const current = ++generation.current;
    setState({ ...state, kind: "starting" });
    try {
      await startWorkout(state.preparation.executionId, state.accepted);
      if (current === generation.current) {
        setState({ kind: "closed" });
        onStarted?.();
      }
    } catch (error) {
      if (current === generation.current) setState({ kind: "editing", draft: state.draft, reference: state.preparation, message: errorMessage(error) });
    }
  }
  return { state, draft, reference, change, review, start,
    choose: (choice: WorkoutChoice) => { generation.current++; setState({ kind: "editing", draft: { ...choice, heartRate: false, selections: [] }, reference: null, message: null }); },
    close: () => { generation.current++; setState({ kind: "closed" }); },
    accept: (accepted: boolean) => { if (state.kind === "reviewed") setState({ ...state, accepted }); },
    select: (stepId: string, choice: WorkoutSelection["choice"]) => {
      if (draft) change({ ...draft, selections: [...draft.selections.filter(selection => selection.stepId !== stepId), { stepId, choice }] });
    },
  };
}
