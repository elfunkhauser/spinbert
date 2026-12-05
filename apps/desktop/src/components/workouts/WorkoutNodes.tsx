import { useEffect, useState } from "react";
import { flushSync } from "react-dom";
import { ArrowDown, ArrowUp, ChevronRight, Plus, Repeat, Trash2 } from "lucide-react";
import { NumberField } from "./WorkoutFields";
import { describeStep, workoutBlocks } from "../../lib/presentation";
import { WorkoutProfile } from "./WorkoutProfile";
import { usePhoneLayout } from "../../hooks/usePhoneLayout";
import { WorkoutStep } from "./WorkoutStep";
import { newStep } from "../../lib/workoutDraft";
import { trainingClient } from "../../bindings";
import type { NodeDocument, SettingsDocument, WorkoutPreview } from "../../generated/bindings";

const iconButton = "ghost size-8 min-h-0 p-0";
const nodeId = (node: NodeDocument) => ("step" in node ? node.step : node.repeat).id;
function containsExpanded(node: NodeDocument, id: string | null): boolean {
  return id !== null && (nodeId(node) === id || ("repeat" in node && node.repeat.children.some(child => containsExpanded(child, id))));
}

type Props = { nodes: NodeDocument[]; profile: SettingsDocument | null; change: (nodes: NodeDocument[]) => void };

export function WorkoutNodes(props: Props) {
  const phone = usePhoneLayout();
  const { nodes, profile } = props;
  const [preview, setPreview] = useState<WorkoutPreview | null>();
  useEffect(() => {
    let current = true;
    // The inline profile depends on the intervals and can display an unnamed draft.
    void trainingClient.previewWorkout({ header: { version: 1, id: "draft", name: "Workout", sport: "cycling" }, nodes })
      .then(value => { if (current) setPreview(value); })
      .catch(() => { if (current) setPreview(null); });
    return () => { current = false; };
  }, [nodes]);
  const [expanded, expand] = useState<string | null>(() => nodes.length === 1 ? nodeId(nodes[0]) : null);
  return <div className="grid gap-3" onInvalidCapture={({ target }) => {
    // Reveal the first invalid field before the browser focuses it, including inside a closed repeat.
    if (!(target instanceof HTMLElement) || target !== target.closest("form")?.querySelector("input:invalid, select:invalid, textarea:invalid")) return;
    const id = target.closest<HTMLElement>("[data-node-id]")?.dataset.nodeId;
    if (id) flushSync(() => expand(id));
    const options = target.closest("details");
    if (options) options.open = true;
  }}>
    {preview !== undefined && <WorkoutProfile blocks={preview ? workoutBlocks(preview, profile) : null} profile={profile} expand={phone ? undefined : expand} />}
    <NodeList {...props} expanded={expanded} expand={expand} />
  </div>;
}

function NodeList({ nodes, profile, change, path = "", parentId = null, expanded, expand }: Props & {
  path?: string; parentId?: string | null; expanded: string | null; expand: (id: string | null) => void;
}) {
  function add(node: NodeDocument) {
    change([...nodes, node]);
    expand(nodeId(node));
  }
  return <div className="workout-nodes">
    {nodes.map((node, index) => {
      const id = nodeId(node);
      const open = containsExpanded(node, expanded);
      const position = path ? `${path}.${index + 1}` : `${index + 1}`;
      const summary = "step" in node ? describeStep(node.step, profile) : null;
      const update = (next: NodeDocument) => change(nodes.map((current, i) => i === index ? next : current));
      const swap = (other: number) => change(nodes.map((current, i) => i === index ? nodes[other]! : i === other ? node : current));
      return <div className="workout-node" data-node-id={id} key={id}>
        <div className="flex min-w-0 items-center gap-1">
          <button type="button" aria-expanded={open} className={`ghost min-w-0 justify-start gap-2 px-1 text-left ${"step" in node ? "flex-1" : ""}`} onClick={() => expand(open ? parentId : id)}>
            <ChevronRight className={`size-4 shrink-0 ${open ? "rotate-90" : ""}`} />
            <span>{position}</span><strong className="truncate text-fg">{"step" in node ? node.step.label || "Interval" : <>Repeat ×<span className="sr-only">{node.repeat.count}</span></>}</strong>
            {summary && <span className="ml-auto truncate">{summary.ending} · {summary.target}</span>}
          </button>
          {"repeat" in node && <div className="mr-auto w-16 shrink-0"><NumberField hideLabel label="Repeat count" minimum={1} value={node.repeat.count} change={count => update({ repeat: { ...node.repeat, count } })} /></div>}
          <button type="button" className={iconButton} aria-label={`Move ${position} up`} disabled={index === 0} onClick={() => swap(index - 1)}><ArrowUp className="size-4" /></button>
          <button type="button" className={iconButton} aria-label={`Move ${position} down`} disabled={index === nodes.length - 1} onClick={() => swap(index + 1)}><ArrowDown className="size-4" /></button>
          <button type="button" className={`${iconButton} hover:!text-danger`} aria-label={`Remove ${position}`} onClick={() => change(nodes.filter((_, i) => i !== index))}><Trash2 className="size-4" /></button>
        </div>
        {"step" in node ? <div hidden={!open} className="grid gap-3 px-2 pb-2"><WorkoutStep step={node.step} profile={profile} change={step => update({ step })} /></div>
          : <div hidden={!open} className="my-1 ml-3"><NodeList nodes={node.repeat.children} profile={profile} path={position} expanded={expanded} expand={expand} parentId={id}
            change={children => update({ repeat: { ...node.repeat, children } })} /></div>}
      </div>;
    })}
    {nodes.length === 0 && <p className="note">Add an interval or repeat group.</p>}
    <div className="button-row"><button type="button" onClick={() => add(newStep())}><Plus className="size-4" />Add interval</button>
      <button type="button" onClick={() => add({ repeat: { id: crypto.randomUUID(), count: 2, children: [newStep()] } })}><Repeat className="size-4" />Add repeat</button></div>
  </div>;
}
