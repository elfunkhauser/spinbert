import { useEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { errorMessage } from "./useTrainingSession";
import type { WorkoutFileFormat, WorkoutFilePreview } from "../generated/bindings";

type State = { kind: "closed" } | { kind: "loading" } | { kind: "message"; message: string; failed: boolean }
  | { kind: "preview" | "applying"; preview: WorkoutFilePreview; accepted: boolean; feedback: { kind: "error" | "status"; message: string } | null };
export function useWorkoutFiles(imported: () => void) {
  const [format, setFormat] = useState<WorkoutFileFormat>("fit");
  const [rampIntervalMs, setRampIntervalMs] = useState(1000);
  const [state, setState] = useState<State>({ kind: "closed" });
  const generation = useRef(0);
  useEffect(() => () => { generation.current++; }, []);
  async function preview(load: () => Promise<WorkoutFilePreview | null>) {
    const current = ++generation.current;
    setState({ kind: "loading" });
    try {
      const preview = await load();
      if (current === generation.current) setState(preview ? { kind: "preview", preview, accepted: false, feedback: null } : { kind: "closed" });
    } catch (error) {
      if (current === generation.current) setState({ kind: "message", failed: true, message: errorMessage(error) });
    }
  }
  async function apply() {
    if (state.kind !== "preview") return;
    const current = ++generation.current;
    setState({ ...state, kind: "applying", feedback: null });
    try {
      const result = await trainingClient.applyWorkoutFile(state.preview.id, state.accepted);
      if (current !== generation.current) return;
      if (result.kind === "cancelled") setState({ ...state, feedback: { kind: "status", message: "Export cancelled. The reviewed preview is retained." } });
      else {
        setState({ kind: "message", failed: false, message: result.kind === "imported" ? `Imported ${result.name}.` : `Exported ${result.filename}.` });
        if (result.kind === "imported") imported();
      }
    } catch (error) {
      if (current === generation.current) setState({ ...state, feedback: { kind: "error", message: errorMessage(error) } });
    }
  }
  return { state, apply, format, setFormat, rampIntervalMs, setRampIntervalMs, active: state.kind === "loading" || state.kind === "preview" || state.kind === "applying",
    importWorkout: () => preview(() => trainingClient.previewWorkoutImport(crypto.randomUUID(), crypto.randomUUID(), format)),
    exportWorkout: (workoutId: string) => preview(() => trainingClient.previewWorkoutExport(crypto.randomUUID(), workoutId, format === "fit" ? { format, rampIntervalMs } : { format })),
    accept: (accepted: boolean) => { if (state.kind === "preview") setState({ ...state, accepted }); },
    close: () => { generation.current++; setState({ kind: "closed" }); },
  };
}
