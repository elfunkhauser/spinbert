import { useEffect, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { maxWorkoutNameChars, type BuiltInWorkout, type WorkoutDocument, type WorkoutListing, type WorkoutPreview } from "../generated/bindings";
import { errorMessage } from "./useTrainingSession";
import { newStep } from "../lib/workoutDraft";

type Library = { kind: "unavailable" | "loading" } | { kind: "failed"; message: string }
  | { kind: "ready"; items: WorkoutListing[]; builtIns: BuiltInWorkout<WorkoutDocument>[]; offset: number };
type Editor = { kind: "closed" | "loading" } | { kind: "editing" | "saving" | "save_failed"; document: WorkoutDocument; preview: WorkoutPreview | null; message: string | null };

const fork = (document: WorkoutDocument, name = document.header.name) => ({ ...document, header: { ...document.header, id: crypto.randomUUID(), name } });
const editing = (document: WorkoutDocument): Editor => ({ kind: "editing", document, preview: null, message: null });

export function useWorkouts(ready: boolean) {
  const [library, setLibrary] = useState<Library>({ kind: ready ? "loading" : "unavailable" });
  const [editor, setEditor] = useState<Editor>({ kind: "closed" });
  const [reload, setReload] = useState(0);
  const [offset, setOffset] = useState(0);
  const editorGeneration = useRef(0);
  const editorSourceId = useRef<string | null>(null);
  useEffect(() => {
    if (!ready) { setLibrary({ kind: "unavailable" }); return; }
    let stale = false;
    setLibrary({ kind: "loading" });
    void Promise.all([trainingClient.savedWorkouts(offset), trainingClient.builtInWorkouts()]).then(([items, builtIns]) => {
      if (!stale) setLibrary({ kind: "ready", items, builtIns, offset });
    }).catch(error => { if (!stale) setLibrary({ kind: "failed", message: errorMessage(error) }); });
    return () => { stale = true; };
  }, [ready, reload, offset]);
  useEffect(() => () => { editorGeneration.current++; }, []);
  function change(document: WorkoutDocument) {
    editorGeneration.current++;
    setEditor(previous => previous.kind === "saving" ? previous : editing(previous.kind === "save_failed" ? fork(document) : document));
  }
  async function loadDraft(id: string, mode: "edit" | "copy") {
    const current = ++editorGeneration.current;
    editorSourceId.current = mode === "edit" ? id : null;
    setEditor({ kind: "loading" });
    try {
      const document = await trainingClient.savedWorkout(id);
      if (current !== editorGeneration.current) return;
      if (!document) { cancel(); setLibrary({ kind: "failed", message: "This workout is no longer available. Reload the library." }); return; }
      if (mode === "copy") {
        const suffix = " (copy)";
        const name = [...document.header.name].slice(0, maxWorkoutNameChars - suffix.length).join("");
        await save(editing(fork(document, name + suffix)));
      } else {
        setEditor(editing(fork(document)));
      }
    } catch (error) {
      if (current === editorGeneration.current) { cancel(); setLibrary({ kind: "failed", message: errorMessage(error) }); }
    }
  }
  async function check() {
    if (!("document" in editor) || editor.kind === "saving") return;
    const current = ++editorGeneration.current;
    try {
      const preview = await trainingClient.previewWorkout(editor.document);
      if (current === editorGeneration.current) setEditor({ ...editor, preview, message: null });
    } catch (error) { if (current === editorGeneration.current) setEditor({ ...editor, preview: null, message: errorMessage(error) }); }
  }
  async function save(draft = editor) {
    if (!("document" in draft) || draft.kind === "saving") return;
    const current = ++editorGeneration.current;
    const replaces = editorSourceId.current;
    setEditor({ ...draft, kind: "saving", message: null });
    try {
      await trainingClient.saveWorkout(draft.document, replaces);
      if (current === editorGeneration.current) { cancel(); setOffset(0); refresh(); return replaces; }
    } catch (error) { if (current === editorGeneration.current) setEditor({ ...draft, kind: "save_failed", message: errorMessage(error) }); }
  }
  function cancel() {
    editorGeneration.current++;
    editorSourceId.current = null;
    setEditor({ kind: "closed" });
  }
  function refresh() { setReload(value => value + 1); }
  async function remove(id: string) {
    await trainingClient.deleteWorkout(id);
    if (editorSourceId.current === id) cancel();
    refresh();
  }
  return { library, editor, change, check, save, cancel, remove,
    edit: (id: string) => loadDraft(id, "edit"),
    copy: (id: string) => loadDraft(id, "copy"),
    create: () => { editorGeneration.current++; editorSourceId.current = null; setEditor(editing({ header: { version: 1, id: crypto.randomUUID(), name: "", sport: "cycling" }, nodes: [newStep()] })); },
    reload: refresh,
    page: setOffset,
  };
}
