import { useEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../base/ui";
import { Trash2 } from "lucide-react";
import { trainingClient } from "../../bindings";
import { errorMessage } from "../../hooks/useTrainingSession";

export function DeleteActivityButton({ activityId, onDeleted }: { activityId: string; onDeleted: () => void }) {
  return <DeleteSavedItemButton iconOnly label="Delete saved ride" title="Delete saved ride?"
    description="Delete this saved ride and its measurements? This cannot be undone. Exported files and backups stay unchanged."
    remove={() => trainingClient.deleteActivity(activityId)} onDeleted={onDeleted} />;
}

type DeleteState = { kind: "idle" } | { kind: "confirming" } | { kind: "working" } | { kind: "failed"; message: string };
export function DeleteSavedItemButton({ label, accessibleLabel, iconOnly, title, description, disabled, remove, onDeleted }: {
  label: string; accessibleLabel?: string; iconOnly?: boolean; title: string; description: string; disabled?: boolean;
  remove: () => Promise<void>; onDeleted?: () => void;
}) {
  const [state, setState] = useState<DeleteState>({ kind: "idle" });
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  async function confirm() {
    setState({ kind: "working" });
    try {
      await remove();
      if (mounted.current) { setState({ kind: "idle" }); onDeleted?.(); }
    }
    catch (error) { setState({ kind: "failed", message: errorMessage(error) }); }
  }
  return <div className="grid gap-2">
    <ConfirmDialog open={state.kind === "confirming"}
      onOpenChange={open => setState(previous => open ? { kind: "confirming" } : previous.kind === "confirming" ? { kind: "idle" } : previous)}
      trigger={<button className={`ghost text-danger ${iconOnly ? "size-11 p-0" : ""}`} aria-label={accessibleLabel} disabled={disabled || state.kind === "working"}>
        <Trash2 className="size-4" /><span className={iconOnly ? "sr-only" : undefined}>{state.kind === "working" ? "Deleting…" : label}</span>
      </button>}
      title={<span className="uppercase">{title}</span>}
      description={description}
      cancelLabel="Cancel deletion"
      action={<button className="danger" onClick={() => void confirm()}>Confirm deletion</button>} />
    {state.kind === "failed" && <p role="alert" className="error">{state.message}</p>}
  </div>;
}
