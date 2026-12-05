import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { trainingClient } from "../bindings";
import { errorMessage } from "./useTrainingSession";
import { athleteValueFields, formFromSettings, settingsDocument } from "../lib/athleteSettingsForm";
import type { AthleteValue, SettingsForm } from "../lib/athleteSettingsForm";
import type { SettingsDocument } from "../generated/bindings";

type Editable = { saved: SettingsDocument | null; form: SettingsForm };
type State = { kind: "unavailable" } | { kind: "loading" }
  | { kind: "load_failed"; message: string }
  | (Editable & ({ kind: "clean"; message: string } | { kind: "editing" } | { kind: "saving" }
    | { kind: "save_failed"; document: SettingsDocument; message: string }));

export function useAthleteSettings(ready: boolean, storageRevision: number) {
  const [state, setState] = useState<State>(ready ? { kind: "loading" } : { kind: "unavailable" });
  const [reload, setReload] = useState(0);
  const saveGeneration = useRef(0);
  useEffect(() => {
    if (!ready) { setState({ kind: "unavailable" }); return; }
    const beforeLoad = saveGeneration.current;
    setState({ kind: "loading" });
    void trainingClient.athleteSettings().then(saved => {
      if (beforeLoad === saveGeneration.current) setState({ kind: "clean", saved, form: formFromSettings(saved), message: saved ? "Saved settings loaded." : "No athlete settings saved yet." });
    }).catch(error => {
      if (beforeLoad === saveGeneration.current) setState({ kind: "load_failed", message: errorMessage(error) });
    });
    return () => { saveGeneration.current++; };
  }, [ready, reload, storageRevision]);

  const change = useCallback((update: (form: SettingsForm) => SettingsForm) => {
    setState(previous => {
      if (!("form" in previous) || previous.kind === "saving") return previous;
      const { saved } = previous;
      const form = update(previous.form);
      return JSON.stringify(form) === JSON.stringify(formFromSettings(saved))
        ? { kind: "clean", saved, form, message: "" }
        : { kind: "editing", saved, form };
    });
  }, []);
  const save = useCallback(async (update?: { field: AthleteValue; value: number }) => {
    if (!("saved" in state) || state.kind === "saving") return;
    if (!update && state.kind !== "editing" && state.kind !== "save_failed") return;
    const current = ++saveGeneration.current;
    const identity = { revision: crypto.randomUUID(), effectiveUtcMs: Date.now().toString() };
    const savedForm = formFromSettings(state.saved);
    const document = update
      ? { ...(state.saved ?? settingsDocument(savedForm, identity)), ...identity, [athleteValueFields[update.field].key]: update.value }
      : state.kind === "save_failed" ? state.document : settingsDocument(state.form, identity);
    const editable = { saved: state.saved, form: state.form };
    setState({ kind: "saving", ...editable });
    try {
      const saved = await trainingClient.saveAthleteSettings(document);
      if (current === saveGeneration.current) {
        const savedValues = formFromSettings(saved);
        let form = savedValues;
        if (update) {
          const { field, value } = update;
          const draft = state.form[field];
          form = { ...state.form, [field]: draft === savedForm[field] || Number(draft) === value ? savedValues[field] : draft };
        }
        setState(JSON.stringify(form) === JSON.stringify(savedValues)
          ? { kind: "clean", saved, form, message: "Athlete settings saved locally." }
          : { kind: "editing", saved, form });
        return saved;
      }
    } catch (error) {
      if (current !== saveGeneration.current) return;
      if (update) {
        setState(state);
        throw error;
      }
      setState({ kind: "save_failed", ...editable, document, message: errorMessage(error) });
    }
  }, [state]);
  return useMemo(() => ({ state, change, save, reload: () => setReload(value => value + 1) }), [state, change, save]);
}
