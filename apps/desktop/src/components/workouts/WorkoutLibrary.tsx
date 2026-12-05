import { workoutLibraryPageSize, type SettingsDocument, type WorkoutPreview, type WorkoutListing } from "../../generated/bindings";
import { memo, useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, Copy, Download, Pencil, Play, Plus, RefreshCw, Upload } from "lucide-react";
import { Tabs } from "radix-ui";
import { trainingClient } from "../../bindings";
import { WorkoutProfile } from "./WorkoutProfile";
import { DeleteSavedItemButton } from "../activities/DeleteActivityButton";
import { InlineAthleteValue } from "../settings/AthleteSettings";
import type { useAthleteSettings } from "../../hooks/useAthleteSettings";
import { WorkoutDetail } from "./WorkoutDetail";
import { useWorkoutFiles } from "../../hooks/useWorkoutFiles";
import { WorkoutFilePanel } from "./WorkoutFilePanel";
import { useWorkouts } from "../../hooks/useWorkouts";
import { WorkoutNodes } from "./WorkoutNodes";
import { useWorkoutPreparation } from "../../hooks/useWorkoutPreparation";
import { WorkoutPreparationActions, WorkoutPreparationPanel } from "./WorkoutPreparation";
import { formatTime, formatWorkoutDistance, workoutBlocks } from "../../lib/presentation";
import { Card, DetailBackButton, EmptyState, tabClass } from "../base/ui";

type LibraryItem = WorkoutListing & { builtIn?: true };

function watchLastFilter(last: HTMLButtonElement | null) {
  const row = last?.parentElement;
  if (!last || !row) return;
  const observer = new IntersectionObserver(([entry]) => {
    row.toggleAttribute("data-more-filters", entry.intersectionRatio < 1);
  }, { root: row, threshold: 1 });
  observer.observe(last);
  return () => { observer.disconnect(); row.removeAttribute("data-more-filters"); };
}

// Personal listings contain only names and IDs. Fetch profiles for visible rows.
const RowProfile = memo(function RowProfile({ id, profile }: { id: string; profile: SettingsDocument | null }) {
  const [preview, setPreview] = useState<WorkoutPreview | null>();
  useEffect(() => {
    let current = true;
    void trainingClient.savedWorkout(id)
      .then(document => current && document ? trainingClient.previewWorkout(document) : null)
      .then(value => { if (current) setPreview(value); })
      .catch(() => { if (current) setPreview(null); });
    return () => { current = false; };
  }, [id]);
  return preview ? <WorkoutProfile blocks={workoutBlocks(preview, profile)} profile={profile} compact />
    : <span className="row-duration">{preview === null ? "Profile unavailable" : "Loading profile…"}</span>;
});

function useLibraryPreference(key: string, initial: string) {
  const storageKey = `workout-library:${key}`;
  const [value, setValue] = useState(() => {
    try { return localStorage.getItem(storageKey) ?? initial; }
    catch { return initial; }
  });
  return [value, (next: string) => {
    setValue(next);
    try { localStorage.setItem(storageKey, next); } catch { /* Keep the in-memory preference. */ }
  }] as const;
}

function LibrarySection({ title, count, initiallyOpen = true, children }: {
  title: string; count: string | number; initiallyOpen?: boolean; children: ReactNode;
}) {
  const [preference, setOpen] = useLibraryPreference(title, String(initiallyOpen));
  const open = preference === "true";
  return <section className="border-b border-line pb-2">
    <h3><button className="ghost card-title w-full justify-start gap-2 px-1" aria-expanded={open} onClick={() => setOpen(String(!open))}><ChevronRight className={`size-4 ${open ? "rotate-90" : ""}`} />{title} · {count}</button></h3>
    {open && children}
  </section>;
}

export const WorkoutLibrary = memo(function WorkoutLibrary({ athlete, ready, busy, active, canPrepareErg, canStartErg, onStarted, startWorkout, phone = false, visible = true }: {
  athlete: ReturnType<typeof useAthleteSettings>; ready: boolean; busy: boolean; active: boolean;
  canPrepareErg: boolean; canStartErg: boolean;
  onStarted?: () => void; startWorkout: typeof trainingClient.startWorkout; phone?: boolean; visible?: boolean;
}) {
  const model = useWorkouts(ready);
  const preparation = useWorkoutPreparation(startWorkout, onStarted);
  const files = useWorkoutFiles(() => { model.page(0); model.reload(); });
  const [selected, setSelected] = useState<LibraryItem | null>(null);
  const lastRow = useRef<HTMLButtonElement | null>(null);
  const [fileOptions, setFileOptions] = useState(false);
  const { library, editor } = model;
  const startBlocked = !ready || busy || active;
  const editing = editor.kind !== "closed";
  // Library actions wait while another flow (editor, file transfer, preparation) is open.
  const locked = editing || files.active || preparation.state.kind !== "closed";
  const prepareDisabled = !ready || busy || active || editing || files.active
    || preparation.state.kind === "preparing" || preparation.state.kind === "starting";
  const format = files.format.toUpperCase();
  const preparing = preparation.state.kind !== "closed";
  const detail = (!locked || preparing) && ready ? selected : null;
  const athleteState = athlete.state;
  const settingsLoaded = "saved" in athleteState;
  const profile = settingsLoaded ? athleteState.saved : null;
  const [typeFilter, setTypeFilter] = useLibraryPreference("type", "All");
  const builtIns = library.kind === "ready" ? library.builtIns : [];
  const types = ["All", ...new Set(builtIns.map(entry => entry.workoutType))];
  const selectedType = types.includes(typeFilter) ? typeFilter : "All";
  const rampTest = builtIns.find(({ document }) => document.header.id.startsWith("spinbert-ramp-test-"));

  function workoutActions({ id, name, builtIn }: LibraryItem, requiresFtp: boolean, hasPower: boolean) {
    const heartRateZoneCount = builtIns.find(entry => entry.document.header.id === id)?.heartRateZoneCount ?? null;
    const needsFtp = requiresFtp && !profile?.ftpWatts;
    const ftpBlocksPreparation = needsFtp && heartRateZoneCount === null;
    return <div className="grid gap-2">
      <div className="flex flex-wrap items-center gap-1.5">
        <button className="primary min-h-9" aria-label={`Prepare ${name}`} aria-describedby={needsFtp && settingsLoaded ? "needs-ftp" : undefined} disabled={prepareDisabled || ftpBlocksPreparation || !settingsLoaded} onClick={() => preparation.choose({ workoutId: id, name, requiresFtp, heartRateZoneCount, erg: canPrepareErg && hasPower })}><Play className="size-3.5 fill-current" />Prepare</button>
        {!builtIn && <button className="min-h-9" aria-label={`Edit ${name}`} disabled={locked} onClick={() => void model.edit(id)}><Pencil className="size-3.5" />Edit</button>}
        <button className="min-h-9" aria-label={`Copy ${name}`} disabled={locked} onClick={() => void model.copy(id)}><Copy className="size-3.5" />Copy</button>
        {!builtIn && <button className="min-h-9" aria-label={`Export ${format} · ${name}`} disabled={!ready || busy || locked} onClick={() => void files.exportWorkout(id)}><Download className="size-3.5" />{format}</button>}
        {!builtIn && <DeleteSavedItemButton label="Delete" accessibleLabel={`Delete ${name}`} title="Delete saved workout?" disabled={!ready || editor.kind === "saving"}
          description={`Remove “${name}” from the workout library? Saved rides keep their workout details.`}
          remove={async () => {
            await model.remove(id);
            setSelected(previous => previous?.id === id ? null : previous);
          }} />}
      </div>
      {needsFtp && settingsLoaded && <p id="needs-ftp" className="note">{heartRateZoneCount === null ? "Needs your FTP" : "% FTP mode needs your FTP"}</p>}
    </div>;
  }

  function workoutRow(item: LibraryItem, preview?: WorkoutPreview) {
    return <li key={item.id} className="border-b border-line last:border-0">
      <button type="button" className="workout-list-row w-full min-w-0 text-left" disabled={(locked && !preparing) || preparation.state.kind === "starting"}
        aria-expanded={detail?.id === item.id} aria-controls={detail?.id === item.id ? "workout-detail" : undefined}
        onClick={event => { preparation.close(); lastRow.current = event.currentTarget; setSelected(previous => previous?.id === item.id ? null : item); }}>
        <span className="truncate">{item.name}</span>
        {visible && (preview ? <WorkoutProfile blocks={workoutBlocks(preview, profile)} profile={profile} compact untilExhaustion={item.id === rampTest?.document.header.id} />
          : <RowProfile id={item.id} profile={profile} />)}
        <ChevronRight className="row-chevron size-4" />
      </button>
    </li>;
  }

  const createButton = <button disabled={!ready || locked} onClick={model.create}>
    <Plus className="size-4" />Create workout
  </button>;
  return <div className="workout-library grid items-start gap-5 p-6 xl:grid-cols-[minmax(320px,420px)_minmax(0,1fr)]">
    <Card title="Workouts" id="workouts-title" label="Workout library" className={phone && (detail || locked) ? "hidden" : "xl:sticky xl:top-0"}
      actions={<>{createButton}<button className="ghost size-9 min-h-0 p-0" aria-label="Reload workouts" disabled={!ready || editor.kind === "saving"} onClick={model.reload}><RefreshCw className="size-4" /></button></>}>
      {athlete.state.kind === "load_failed" && <div role="alert" className="error">{athlete.state.message} <button onClick={athlete.reload}>Retry athlete settings</button></div>}
      {ready && settingsLoaded && !profile?.ftpWatts && <div className="grid gap-2 rounded-lg bg-raised p-3">
        <p className="text-sm font-semibold">Set your FTP to ride FTP-based workouts</p>
        <InlineAthleteValue model={athlete} field="ftp" />
        {rampTest && <button className="ghost min-h-8 justify-self-start px-0 underline" disabled={locked} onClick={event => {
          lastRow.current = event.currentTarget;
          setTypeFilter(rampTest.workoutType);
          setSelected({ ...rampTest.document.header, builtIn: true });
        }}>Don't know it? Take the ramp test</button>}
      </div>}
      {active && <div className="flex flex-wrap items-center gap-2"><p role="status" className="note">A workout is running. Stop it on the Ride view to prepare another.</p><button onClick={onStarted}>Go to Ride</button></div>}
      {library.kind === "unavailable" && <p className="note text-sm">Local workout storage is unavailable.</p>}
      {library.kind === "loading" && <p role="status" className="note text-sm">Loading workouts…</p>}
      {library.kind === "failed" && <p className="error" role="alert">{library.message}</p>}
      {library.kind === "ready" && <>
        <LibrarySection title="Your workouts" initiallyOpen={!phone || library.items.length > 0 || library.offset > 0} count={library.offset || library.items.length === workoutLibraryPageSize ? `${library.items.length} on this page` : library.items.length}>
          {library.items.length === 0 ? <p className="note px-1 py-2">{library.offset ? "No more workouts on this page." : "Create one, import a FIT/ZWO file or copy a Spinbert workout."}</p>
            : <ul className="p-0">{library.items.map(item => workoutRow(item))}</ul>}
          {(library.offset > 0 || library.items.length >= workoutLibraryPageSize) && <div className="flex items-center justify-between gap-2">
            <button className="ghost" disabled={editing || library.offset === 0} onClick={() => model.page(Math.max(0, library.offset - workoutLibraryPageSize))}><ChevronLeft className="size-4" />Previous workouts</button>
            <button className="ghost" disabled={editing || library.items.length < workoutLibraryPageSize} onClick={() => model.page(library.offset + workoutLibraryPageSize)}>More workouts<ChevronRight className="size-4" /></button>
          </div>}
        </LibrarySection>
        <LibrarySection title="Spinbert workouts" count={library.builtIns.length}>
          {builtIns.length > 0 && <Tabs.Root value={selectedType} onValueChange={value => {
            setTypeFilter(value);
            if (selected?.builtIn && value !== "All" && !builtIns.some(entry => entry.workoutType === value && entry.document.header.id === selected.id)) {
              preparation.close();
              setSelected(null);
            }
          }}>
            <Tabs.List aria-label="Spinbert workout type" className="mb-2 flex gap-1 overflow-x-auto rounded-xl bg-control p-1">
              {types.map(type => <Tabs.Trigger key={type} value={type} ref={type === types.at(-1) ? watchLastFilter : undefined} disabled={preparation.state.kind === "starting"} className={`${tabClass} !flex-[1_0_auto] !whitespace-nowrap !px-1 max-sm:!px-3 focus-visible:-outline-offset-2`}>{type}</Tabs.Trigger>)}
            </Tabs.List>
            <Tabs.Content value={selectedType}>
              <ul className="p-0">{builtIns.filter(entry => selectedType === "All" || entry.workoutType === selectedType)
                .map(({ document, preview }) => workoutRow({ ...document.header, builtIn: true }, preview))}</ul>
            </Tabs.Content>
          </Tabs.Root>}
        </LibrarySection>
      </>}
      <div className="grid gap-4 border-t border-line pt-4">
        {phone ? <button className="ghost justify-between" aria-expanded={fileOptions} onClick={() => setFileOptions(!fileOptions)}>
          Import &amp; export<ChevronRight className={`size-4 ${fileOptions ? "rotate-90" : ""}`} />
        </button> : <h3 className="card-title">Import &amp; export</h3>}
        {(!phone || fileOptions) && <>
        <div className="grid grid-cols-2 gap-2">
          <label>Workout file format<select value={files.format} disabled={locked} onChange={event => { const format = event.currentTarget.value; if (format === "fit" || format === "zwo") files.setFormat(format); }}><option value="fit">FIT</option><option value="zwo">ZWO</option></select></label>
          {files.format === "fit" && <label>FIT ramp sampling<select value={files.rampIntervalMs} disabled={files.active} onChange={event => files.setRampIntervalMs(Number(event.currentTarget.value))}>
            {[1000, 2000, 5000, 10000, 30000, 60000].map(ms => <option key={ms} value={ms}>{ms / 1000} {ms === 1000 ? "second" : "seconds"}</option>)}
          </select></label>}
        </div>
        <button disabled={!ready || busy || locked} onClick={() => void files.importWorkout()}><Upload className="size-4" />Import {format}</button></>}
      </div>
    </Card>

    <div className={`grid min-w-0 ${phone && detail && !preparing ? "gap-1" : "gap-5"}`}>
      {phone && detail && !preparing && <DetailBackButton label="Workouts" onBack={() => setSelected(null)} returnFocus={lastRow} />}
      {detail && <WorkoutDetail rampTest={detail.id === rampTest?.document.header.id} key={detail.id} item={detail} profile={profile}
        preparation={preparing && <WorkoutPreparationPanel model={preparation} athlete={athlete} canPrepareErg={canPrepareErg} canStartErg={canStartErg} blocked={startBlocked} />}
        preparationActions={<WorkoutPreparationActions model={preparation} canStartErg={canStartErg} blocked={startBlocked} />}
        actions={(requiresFtp, hasPower) => workoutActions(detail, requiresFtp, hasPower)} />}
      {!phone && !active && !locked && !detail && <div className="card">
        <EmptyState title="Pick a workout to preview">
          Select a saved workout to see its time, power profile and intervals.
        </EmptyState>
      </div>}
      {phone && files.state.kind === "message" && <button className="ghost justify-self-start" onClick={files.close}>
        Dismiss file message
      </button>}
      <WorkoutFilePanel model={files} ready={ready && !busy} />
      {editor.kind === "loading" && <p role="status" className="note text-sm">Loading workout…</p>}
      {"document" in editor && <form className="workout-editor card grid gap-4" onSubmit={event => {
        event.preventDefault();
        void model.save().then(replaced => {
          if (replaced) setSelected(previous => previous?.id === replaced ? null : previous);
        });
      }}>
        <fieldset disabled={editor.kind === "saving"} className="grid gap-4">
          <legend className="card-title mb-4">Workout editor</legend>
          <label>Workout name<input required className="!text-lg !font-semibold" value={editor.document.header.name} onChange={event => model.change({ ...editor.document, header: { ...editor.document.header, name: event.currentTarget.value } })} /></label>
          <WorkoutNodes nodes={editor.document.nodes} profile={profile} change={nodes => model.change({ ...editor.document, nodes })} />
          {editor.preview && <div className="panel grid gap-2 text-sm" role="status">
            <div className="flex flex-wrap items-baseline gap-x-6 gap-y-1">
              <strong className="numeric text-2xl">{editor.preview.occurrences} intervals</strong><span>Timed portion · {formatTime(editor.preview.timedMs)}</span>
              {editor.preview.distanceMm !== "0" && <span>Distance portion · {formatWorkoutDistance(editor.preview.distanceMm)} km</span>}
              {editor.preview.manualSteps !== "0" && <span>{editor.preview.manualSteps} intervals advance manually</span>}
            </div>
            <span className="note">Distance and manual intervals add to the timed portion. FTP and HR settings are applied when you start.</span>
            <span className="note">Interval targets · repeat groups use the counts shown in the editor.</span>
            <ol className="prose-list">{editor.preview.intervals.map((interval, index) => <li key={index}><strong className="text-fg">{interval.name}</strong> · {interval.ending} · {interval.target}</li>)}</ol>
          </div>}
          {editor.message && <p role="alert" className="error">{editor.message}</p>}
          <div className="editor-actions button-row sticky bottom-0 border-t border-line bg-bg/95 py-4 backdrop-blur">
            <button type="submit" className="primary">{editor.kind === "saving" ? "Saving workout…" : editor.kind === "save_failed" ? "Retry saving workout" : phone ? "Save" : "Save workout"}</button>
            <button type="button" onClick={() => void model.check()}>{phone ? "Preview" : "Check preview"}</button>
            <button type="button" className="ghost ml-auto" onClick={model.cancel}>{phone ? "Cancel" : "Cancel editing"}</button>
          </div>
        </fieldset>
      </form>}
    </div>
  </div>;
});
