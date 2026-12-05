import { useEffect, useState, type ReactNode } from "react";
import { trainingClient } from "../../bindings";
import type { NodeDocument, SettingsDocument, WorkoutDocument, WorkoutListing, WorkoutPreview } from "../../generated/bindings";
import { describeStep, estimatedWorkoutLoad, formatDuration, formatWorkoutDistance, workoutBlocks, workoutNeedsFtp } from "../../lib/presentation";
import { errorMessage } from "../../hooks/useTrainingSession";
import { WorkoutProfile } from "./WorkoutProfile";

type Detail = { kind: "loading" } | { kind: "failed"; message: string }
  | { kind: "ready"; document: WorkoutDocument; preview: WorkoutPreview };

export function WorkoutDetail({ item, rampTest, profile, actions, preparation, preparationActions }: {
  item: WorkoutListing; rampTest?: boolean; preparation?: ReactNode; preparationActions?: ReactNode; profile: SettingsDocument | null;
  actions: (requiresFtp: boolean, hasPower: boolean) => ReactNode;
}) {
  const [detail, setDetail] = useState<Detail>({ kind: "loading" });
  useEffect(() => {
    let stale = false;
    void (async () => {
      try {
        const document = await trainingClient.savedWorkout(item.id);
        if (stale) return;
        if (!document) { setDetail({ kind: "failed", message: "This workout is no longer available." }); return; }
        const preview = await trainingClient.previewWorkout(document);
        if (!stale) setDetail({ kind: "ready", document, preview });
      } catch (error) {
        if (!stale) setDetail({ kind: "failed", message: errorMessage(error) });
      }
    })();
    return () => { stale = true; };
  }, [item.id]);
  const first = detail.kind === "ready" ? detail.document.nodes[0] : undefined;
  const notes = first && "step" in first ? first.step.notes : "";

  const blocks = detail.kind === "ready" ? workoutBlocks(detail.preview, profile) : null;
  const load = !rampTest && estimatedWorkoutLoad(blocks, profile?.ftpWatts ?? null);
  return <section id="workout-detail" className="card grid min-w-0 gap-4" aria-labelledby="workout-detail-title" tabIndex={0}>
    <header className="flex flex-wrap items-start justify-between gap-3">
      <div className="min-w-0 flex-[1_1_14rem]">
        <h2 id="workout-detail-title" className="numeric text-3xl font-bold leading-tight break-words">{preparation && "Prepare · "}{item.name}</h2>
        {notes && <p className="note mt-1 text-sm">{notes}</p>}
      </div>
      {!preparation && blocks && actions(workoutNeedsFtp(blocks), blocks.some(block => block.power !== null))}
    </header>
    {detail.kind === "loading" && <p className="note" role="status">Loading workout…</p>}
    {detail.kind === "failed" && <p className="error" role="alert">{detail.message}</p>}
    {detail.kind === "ready" && <>
      <div className="flex flex-wrap items-baseline gap-x-6 gap-y-1 text-sm">
        {rampTest ? <span>Duration · Until exhaustion</span> : <span>{detail.preview.distanceMm === "0" && detail.preview.manualSteps === "0" ? "Total time" : "Timed portion"} · <strong>{formatDuration(Number(detail.preview.timedMs))}</strong></span>}
        <span>{detail.document.nodes.length} {detail.document.nodes.length === 1 ? "block" : "blocks"}</span>
        {load && <><span>Est. TSS · <strong>{Math.round(load.tss)}</strong></span><span>Est. IF · <strong>{load.intensityFactor.toFixed(2)}</strong></span></>}
        {detail.preview.distanceMm !== "0" && <span>Distance · {formatWorkoutDistance(detail.preview.distanceMm)} km</span>}
        {detail.preview.manualSteps !== "0" && <span>Manual intervals · {detail.preview.manualSteps}</span>}
      </div>
      <WorkoutProfile blocks={blocks} profile={profile} />
      {preparation || <><h3 className="card-title">Intervals</h3>
      <IntervalList nodes={detail.document.nodes} profile={profile} /></>}
    </>}
    {preparation && preparationActions}
  </section>;
}

function IntervalList({ nodes, profile, path = "" }: { nodes: NodeDocument[]; profile: SettingsDocument | null; path?: string }) {
  return <ol role="list" className={`workout-nodes list-none p-0 ${path ? "ml-3 mt-2" : ""}`}>
    {nodes.map((node, index) => {
      const position = `${path}${index + 1}`;
      if ("repeat" in node) return <li key={node.repeat.id} className="workout-node text-sm">
        <details>
          <summary className="py-1"><strong>{position}. {node.repeat.count} × </strong>{node.repeat.children.map(child => {
            if ("repeat" in child) return `Repeat ×${child.repeat.count}`;
            const { ending, target } = describeStep(child.step, profile);
            return `${ending} @${target.replace("% FTP", "%")}`;
          }).join(" / ")}</summary>
          <IntervalList nodes={node.repeat.children} profile={profile} path={`${position}.`} />
        </details>
      </li>;
      const { ending, target } = describeStep(node.step, profile);
      return <li key={node.step.id} className="workout-node flex flex-wrap items-baseline justify-between gap-x-4 text-sm">
        <span className="min-w-0 break-words">{position}. <strong>{node.step.label || "Interval"}</strong></span>
        <span className="text-muted">{ending} · {target}</span>
      </li>;
    })}
  </ol>;
}
