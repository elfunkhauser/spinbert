import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Accordion, Tabs } from "radix-ui";
import { ChevronDown, Gauge, History, ListChecks, Settings, TriangleAlert, X } from "lucide-react";
import { DiagnosticsSettings } from "../components/settings/DiagnosticsSettings";
import { AthleteSettings } from "../components/settings/AthleteSettings";
import { useAthleteSettings } from "../hooks/useAthleteSettings";
import { BackupSettings } from "../components/settings/BackupSettings";
import { RemoteSettings } from "../components/settings/RemoteSettings";
import { RemoteSelectDialog } from "../components/remote/RemoteSelectDialog";
import { useRemoteControls } from "../hooks/useRemoteControls";
import { AppearanceSettings } from "../components/settings/AppearanceSettings";
import { useAppearance } from "../hooks/useAppearance";
import { DashboardSettings } from "../components/settings/DashboardSettings";
import { useDashboardSections } from "../hooks/useDashboardSections";
import { ActivityHistory } from "../components/activities/ActivityHistory";
import { useTrainingSession } from "../hooks/useTrainingSession";
import { useAppUpdate } from "../hooks/useAppUpdate";
import { UpdateToast } from "../components/base/UpdateToast";
import { branding } from "../lib/branding";
import { TrainerSettings } from "../components/settings/TrainerSettings";
import { DeviceControls } from "../components/training/DeviceControls";
import { liveTargetWatts } from "../lib/livePowerTrace";
import { LiveMetrics, MissingSourceChoices } from "../components/training/LiveMetrics";
import { useNextInterval, WorkoutProgress } from "../components/training/WorkoutProgress";
import { WorkoutLibrary } from "../components/workouts/WorkoutLibrary";
import { RideWarning } from "../components/training/RideWarning";
import { RecordingControls } from "../components/training/RecordingControls";
import { SavedRampFtpSuggestion } from "../components/activities/RampFtpSuggestion";
import { usePhoneLandscape, usePhoneLayout } from "../hooks/usePhoneLayout";
import { RideReadout, StatusBar } from "../components/training/StatusBar";
import { trainerControlMessage, confirmedTrainerSetting, formatTime, recordingAvailability } from "../lib/presentation";
import { SettingsLayout, type SettingsSection } from "./SettingsLayout";
import { StravaSettings } from "../components/settings/StravaSettings";
import type { DashboardSection, LiveMetric, MetricSource } from "../generated/bindings";

const views = [
  { id: "ride", label: "Ride", icon: Gauge },
  { id: "workouts", label: "Workouts", icon: ListChecks },
  { id: "history", label: "History", icon: History },
  { id: "settings", label: "Settings", icon: Settings },
] as const;
const noMetrics: LiveMetric[] = [];
function RailSection({ value, title, live, status, children }: {
  value: string; title: string; live: boolean; status: string; children: ReactNode;
}) {
  return <Accordion.Item value={value} className="border-t border-line">
    <Accordion.Header asChild><h2>
      <Accordion.Trigger className="card-title group h-14 w-full min-h-0 justify-start gap-3 rounded-none border-0 bg-transparent px-6 hover:enabled:border-0 hover:text-accent-fg">
        {title}<span className="flex min-w-0 items-center gap-1.5 text-sm font-normal tracking-normal text-muted normal-case"><span className={`dot ${live ? "live" : ""}`} /><span className="truncate">{status}</span></span>
        <ChevronDown className="ml-auto size-4 text-muted transition-transform group-data-[state=open]:rotate-180" />
      </Accordion.Trigger>
    </h2></Accordion.Header>
    <Accordion.Content forceMount className="data-[state=closed]:hidden">{children}</Accordion.Content>
  </Accordion.Item>;
}

export function RideDashboardSection({ id, label, dashboard, editing, children, fallback = null }: {
  id: DashboardSection; label: string; dashboard: ReturnType<typeof useDashboardSections>; editing: boolean; children: ReactNode; fallback?: ReactNode;
}) {
  const visible = dashboard.isVisible(id);
  if (!visible && !editing) return fallback;
  return <>
    {editing && <label className="check-field border-t border-line px-4 py-2">
      <input type="checkbox" checked={visible}
        onChange={event => void dashboard.setVisible(id, event.currentTarget.checked)} />
      Show {label}
    </label>}
    <div data-dashboard-edit-section={editing || undefined} className={visible ? "contents" : "contents [&>*]:opacity-50"}>{children}</div>
  </>;
}

function SessionError({ message }: { message: string }) {
  const [dismissed, setDismissed] = useState(false);
  if (dismissed) return null;
  return <div className="error mx-3 mt-2 flex items-start gap-2 pr-1.5 shadow-lg">
    <TriangleAlert aria-hidden="true" className="mt-0.5 size-4 flex-none" />
    <p role="alert" className="min-w-0 flex-1 wrap-anywhere">{message}</p>
    <button type="button" className="ghost -my-2.5 size-10 shrink-0 p-0 text-inherit" aria-label="Dismiss error"
      onClick={() => setDismissed(true)}><X aria-hidden="true" className="size-5" strokeWidth={2.5} /></button>
  </div>;
}

export function TrainingScreen() {
  const appearance = useAppearance();
  const phone = usePhoneLayout();
  const compactRide = usePhoneLayout(true);
  const phoneLandscape = usePhoneLandscape();
  const session = useTrainingSession();
  const [view, setView] = useState("ride");
  const [desktopSettingsSection, setDesktopSettingsSection] = useState<SettingsSection | null>(null);
  const [phoneSettingsSection, setPhoneSettingsSection] = useState<SettingsSection | null>(null);
  const settingsSection = phone ? phoneSettingsSection : desktopSettingsSection;
  const setSettingsSection = phone ? setPhoneSettingsSection : setDesktopSettingsSection;
  useEffect(() => { if (phone) setDesktopSettingsSection(null); }, [phone]);
  const firstShortcut = useRef<HTMLSelectElement>(null);
  const [editing, setEditing] = useState(false);
  const editButton = useRef<HTMLButtonElement>(null);
  const showRide = useCallback(() => setView("ride"), []);
  const [historyRide, setHistoryRide] = useState<string | null>(null);
  const navigate = useCallback((next: string) => {
    setView(next);
    setHistoryRide(null);
    if (next !== "ride") setEditing(false);
  }, []);
  const [railSection, setRailSection] = useState<string | null>(null);
  const [historyRevision, setHistoryRevision] = useState(0);
  const busy = session.busy !== null;
  const snapshot = session.snapshot;
  const trainerConnected = snapshot?.connection === "connected";
  const recording = snapshot?.recording ?? null;
  const savedId = recording?.state === "completed" ? recording.activityId : null;
  const storageReady = recording !== null && recording.storage !== "unavailable";
  const athlete = useAthleteSettings(storageReady, historyRevision);
  const ftpWatts = storageReady && "saved" in athlete.state ? athlete.state.saved?.ftpWatts ?? null : null;
  const dashboard = useDashboardSections(recording === null && session.error === null ? null : storageReady, historyRevision, compactRide);
  const { state: dashboardState } = dashboard;
  const canEdit = dashboardState.kind === "ready" || dashboardState.kind === "saving";
  const editingRide = view === "ride" && editing && canEdit;
  useEffect(() => {
    if (!canEdit) setEditing(false);
    if (editingRide) editButton.current?.focus();
  }, [canEdit, editingRide]);
  const headerRecording = phoneLandscape && view === "ride" && !editingRide;
  const sectionProps = { dashboard, editing: editingRide };
  const showTrainer = editingRide || dashboard.isVisible("trainer");
  const showEquipment = editingRide || dashboard.isVisible("equipment");
  const { inProgress: riding, unsaved } = recordingAvailability(recording);
  useEffect(() => setRailSection(null), [riding]);
  const control = snapshot?.trainerControl;
  const preferredRail = railSection ?? (!compactRide && trainerConnected && control?.owned ? "trainer"
    : riding || trainerConnected || snapshot?.sensors.some(sensor => sensor.connected) ? "" : "equipment");
  const openRailSection = preferredRail === "trainer" && !showTrainer && showEquipment ? "equipment"
    : preferredRail === "equipment" && !showEquipment && showTrainer ? "trainer" : preferredRail;
  const sourceName = (source: MetricSource) => {
    const device = snapshot?.sensors.find(sensor => sensor.deviceId === source.deviceId)?.device
      ?? session.devices.find(device => device.id === source.deviceId);
    return `${device?.name ?? "Sensor"} · ${source.protocol.replaceAll("_", " ")}`;
  };
  const sourcePicker = { metrics: recording?.metrics ?? noMetrics, busy: busy || !session.ready, sourceName, prefer: session.prefer };
  const workout = snapshot?.workout ?? null;
  const workoutState = workout?.state.kind;
  const workoutActive = workoutState === "running" || workoutState === "paused";
  const appUpdate = useAppUpdate(!recording || unsaved || workoutActive || busy);
  const showRecording = dashboard.isVisible("activityRecording");
  const workoutActions = { ready: session.ready, busy, act: session.workoutAction };
  const nextInterval = useNextInterval(workout);
  const remote = useRemoteControls(session, view, navigate, nextInterval);
  const rideActions = { pause: () => void remote.run({ kind: "pause" }), resume: () => void remote.run({ kind: "resume" }) };
  const nextWorkout = () => void remote.run({ kind: "next_interval" });
  const trainerWarning = control && (control.controlFailed || control.stopNotice) ? control : null;
  const sessionError = trainerWarning && (trainerWarning.message === session.error || trainerWarning.stopNotice === session.error) ? null : session.error;
  const targetWatts = liveTargetWatts(snapshot);
  const connectedCount = snapshot?.sensors.filter(sensor => sensor.connected).length ?? 0;

  const trainerSettings = <TrainerSettings key={control?.generation} cancelEdit={session.cancelEdit} cleanupRequested={session.cleanupRequested}
    selfPacedTest={workoutActive && workout?.twentyMinuteTest} ergWorkout={workout?.mode === "erg" ? workout.state : undefined} connected={trainerConnected} showTitle={view === "settings"} control={control ?? null} busy={busy || !session.ready} send={session.control} nudgeRevision={remote.nudgeRevision} nudgePower={delta => remote.run({ kind: "power", delta })} />;
  const equipment = <DeviceControls showTitle={!phone && view === "settings"} session={session} />;
  const savedRampSuggestion = savedId && <SavedRampFtpSuggestion key={savedId} activityId={savedId} athlete={athlete} />;
  const recordingControls = <RecordingControls headerRecording={headerRecording} hideActions={editingRide} recording={recording} reportedError={session.error} busy={busy || appUpdate.installing} ready={session.ready}
      showHeader={!phone && (editingRide || showRecording)}
      start={() => void session.start()} {...rideActions}
      finish={() => void session.finish()} discard={activityId => void session.discard(activityId)} />;
  // FTP suggestions stay reachable when the rider hides the recording section.
  const ftpSuggestions = <>
    {!savedId && workout && (workout.rampTest || workout.twentyMinuteTest) && workoutState === "completed" && <SavedRampFtpSuggestion key={workout.executionId} activityId={workout.activityId} executionId={workout.executionId} recording={recording} athlete={athlete} />}
    {!headerRecording && savedRampSuggestion}
  </>;
  const recordingSection = <RideDashboardSection id="activityRecording" label="Activity recording" {...sectionProps} fallback={<>{unsaved && recordingControls}{ftpSuggestions}</>}>
    {recordingControls}
    {ftpSuggestions}
  </RideDashboardSection>;
  const workoutInRail = !compactRide && dashboardState.placement === "rightColumn";
  const inlineWorkout = !workoutInRail && !editingRide && dashboard.isVisible("liveMetrics");
  const savedReceipt = recording?.state === "completed" && <section className="card flex flex-wrap items-center gap-3" aria-label="Ride saved">
    <h2 className="card-title">Ride saved</h2>
    <p className="numeric">{formatTime(recording.activeMs)} active</p>
    {savedId && <button onClick={() => { navigate("history"); setHistoryRide(savedId); }}>View in History</button>}
  </section>;
  const workoutSection = <RideDashboardSection id="workoutProgress" label="Workout progress" {...sectionProps} fallback={savedReceipt}>
    {editingRide && !compactRide && <label className="flex items-center gap-2 px-4 py-2">Workout position
      <select value={dashboardState.placement}
        onChange={event => void dashboard.setPlacement(event.currentTarget.value === "rightColumn" ? "rightColumn" : "main")}>
        <option value="main">Main</option><option value="rightColumn">Right column</option>
      </select>
    </label>}
    {savedReceipt || <WorkoutProgress workout={workout} {...workoutActions} recordingState={recording?.state}
      next={nextWorkout} nextInterval={nextInterval} />}
  </RideDashboardSection>;

  return <>
  <div className={`fixed right-4 z-50 grid w-[min(24rem,calc(100vw-2rem))] gap-2 ${phone ? "top-[calc(var(--safe-top)+3.5rem)]" : "bottom-4"}`}>
    <UpdateToast {...appUpdate} />
  </div>
  <p className="sr-only" aria-live="polite">{remote.announcement}</p>
  {remote.selection && <RemoteSelectDialog select={remote.selection} close={remote.closeSelection} />}
  <Tabs.Root data-view={view} orientation={phone && !phoneLandscape ? "horizontal" : "vertical"} value={view} onValueChange={navigate}
    data-compact-ride={compactRide ? (phone ? "phone" : "tablet") : undefined} className="split relative flex h-full overflow-clip"
    onKeyDown={event => {
      // Radix menus and popovers mark the Escape that closes them as handled.
      if (!editingRide || event.key !== "Escape" || event.defaultPrevented) return;
      setEditing(false);
      editButton.current?.focus();
    }}>
    <Tabs.List aria-label="Sections" className="flex w-14 flex-none flex-col items-center gap-2 border-r border-line py-4">
      <img src="/brand-mark.svg" alt="" className="mb-4 size-9" title={`${branding.name} · ${branding.tagline}`} />
      {views.map(({ id, label, icon: Icon }) => <Tabs.Trigger key={id} value={id} title={label}
        onPointerDown={event => { event.currentTarget.dataset.pointerFocus = ""; }}
        onKeyDown={event => { delete event.currentTarget.dataset.pointerFocus; }}
        onBlur={event => { delete event.currentTarget.dataset.pointerFocus; }}
        onMouseDown={phone ? event => event.preventDefault() : undefined}
        onClick={phone ? event => { if (!event.ctrlKey) navigate(id); } : undefined}
        className="size-10 min-h-0 rounded-xl border-0 bg-transparent p-0 text-muted hover:text-fg data-[state=active]:bg-control data-[state=active]:text-accent-fg">
        <Icon className="size-[1.15rem]" strokeWidth={2} /><span className="sr-only">{label}</span>
      </Tabs.Trigger>)}
    </Tabs.List>

    <div className="flex min-w-0 flex-1 flex-col">
      <div className={headerRecording ? "ride-landscape-header" : "contents"}>
        <StatusBar onReturnToRide={phoneLandscape ? showRide : undefined} showReadout={view !== "ride" && (!phone || phoneLandscape)} phoneRide={phone} session={session} remote={remote}
          onEditShortcuts={() => {
            setSettingsSection("Remote");
            navigate("settings");
            requestAnimationFrame(() => firstShortcut.current?.focus());
          }} startPageEdit={view === "ride" ? {
          ref: editButton, enabled: canEdit, editing: editingRide, onToggle: () => setEditing(!editingRide),
        } : undefined} />
        {headerRecording && recordingSection}
      </div>
      <div role="status">{remote.shortcutNotice && <p className="note mx-6 mt-2 text-sm">{remote.shortcutNotice}</p>}</div>
      {trainerWarning && <RideWarning trainer key={`${trainerWarning.generation}/${trainerWarning.warningOperation}/${trainerWarning.stopNotice}/${trainerWarning.message}`}>
        {trainerControlMessage(trainerWarning)}
      </RideWarning>}
      {snapshot?.sensors.map(sensor => sensor.reconnectNotice && <p role="status" key={sensor.deviceId}
        className="mx-4 mt-2 text-sm text-warn">{sensor.reconnectNotice}</p>)}
      {sessionError && <SessionError key={sessionError} message={sessionError} />}

      <Tabs.Content value="ride" forceMount tabIndex={-1} className="scroll-area min-h-0 flex-1 data-[state=inactive]:hidden xl:overflow-hidden">
        <div role="status" aria-label="Workout cues" className="pointer-events-none fixed inset-x-3 top-[max(4rem,env(safe-area-inset-top))] z-30 mx-auto grid max-w-lg gap-1">
          {workoutActive && workout?.activeCues?.map((cue, index) =>
            <p key={index} className="rounded-lg border border-line bg-surface px-4 py-2 text-center font-semibold whitespace-pre-wrap wrap-anywhere shadow-lg">{cue}</p>)}
        </div>
        <div className={`ride-layout grid xl:h-full ${compactRide ? "" : "grid-cols-[minmax(0,1fr)_minmax(18rem,34%)] xl:grid-cols-[minmax(0,1fr)_380px]"}`}>
          <div className="ride-canvas relative flex min-w-0 flex-col xl:scroll-area xl:min-h-0">
            <div className="ride-compact-header contents">
              {compactRide && !headerRecording && recordingSection}
              {headerRecording && savedRampSuggestion}
            </div>
            {dashboardState.kind === "load_failed" && <div className="grid justify-items-start gap-2 px-4 py-2">
              <p role="alert" className="error">{dashboardState.message}</p>
              <button type="button" onClick={dashboard.reload}>Retry loading start page settings</button>
            </div>}
            {dashboardState.kind === "ready" && dashboardState.error && <p role="alert" className="error px-4 py-2">{dashboardState.error}</p>}
            <RideDashboardSection id="liveMetrics" label="Live metrics" {...sectionProps}
              fallback={<MissingSourceChoices {...sourcePicker} />}>
              {session.speedDisplay.needsWeight && <p className="note">Enter your weight for virtual speed. Using Trainer speed.</p>}
              <LiveMetrics {...sourcePicker} displayWatts={session.powerDisplay.watts} busy={sourcePicker.busy || !recording}
                selectedTiles={dashboardState.tiles} activeMs={storageReady && recording.state !== "idle" ? recording.activeMs : null}
                trace={session.powerTrace} targetBand={workoutActive && workout?.interval?.target.kind === "power" && workout.overrideWatts == null ? workout.interval.target : undefined}
                ftpWatts={ftpWatts} rideTotals={recording?.rideTotals ?? null} targetWatts={targetWatts}
                saveTiles={editingRide ? dashboard.setTiles : undefined}>{inlineWorkout && workoutSection}</LiveMetrics>
            </RideDashboardSection>
            {!workoutInRail && !inlineWorkout && workoutSection}
          </div>
          <aside className="flex min-w-0 flex-col border-line bg-surface xl:scroll-area xl:min-h-0 xl:border-l">
            {!compactRide && recordingSection}
            {workoutInRail && workoutSection}
            <Accordion.Root type="single" collapsible value={openRailSection} onValueChange={setRailSection} className="split-accordion">
              <RideDashboardSection id="trainer" label="Trainer" {...sectionProps}>
                <RailSection value="trainer" title="Trainer" live={!!control?.owned}
                  status={control?.owned ? confirmedTrainerSetting(control) ?? "In control" : trainerConnected ? "Not in control" : "Not connected"}>
                  {/* Leaving Ride unmounts the editor and cancels its pending target edits. */}
                  {view === "ride" && trainerSettings}
                </RailSection>
              </RideDashboardSection>
              <RideDashboardSection id="equipment" label="Equipment" {...sectionProps}>
                <RailSection value="equipment" title="Equipment" live={connectedCount > 0}
                  status={connectedCount > 0 ? `${connectedCount} connected` : "Nothing connected"}>
                  {(phone ? view === "ride" : view !== "settings") &&
                    <div className="contents" onClickCapture={() => setRailSection("equipment")}>{equipment}</div>}
                </RailSection>
              </RideDashboardSection>
            </Accordion.Root>
          </aside>
        </div>
      </Tabs.Content>

      <Tabs.Content value="workouts" forceMount className="scroll-area flex-1 data-[state=inactive]:hidden">
        <WorkoutLibrary athlete={athlete} phone={phone} visible={view === "workouts"} key={`workouts-${historyRevision}`} ready={storageReady && session.ready}
          busy={busy || appUpdate.installing} active={workoutActive} startWorkout={session.startWorkout}
          canPrepareErg={trainerConnected && !!control?.ready && !!control.powerRange}
          canStartErg={!!control?.ready && control.owned && !control.pending && !control.queued}
          onStarted={showRide} />
      </Tabs.Content>

      <Tabs.Content value="history" forceMount className="flex min-h-0 flex-1 data-[state=inactive]:hidden">
        <ActivityHistory visible={view === "history"} key={historyRevision} phone={phone} ready={recording !== null} savedId={savedId} requestedRide={historyRide} athlete={athlete} />
      </Tabs.Content>

      <Tabs.Content value="settings" forceMount className="scroll-area min-h-0 flex-1 data-[state=inactive]:hidden">
        <SettingsLayout phone={phone} section={settingsSection} onSectionChange={setSettingsSection} sections={{
          Trainer: view === "settings" && trainerSettings,
          Equipment: view === "settings" && equipment,
          Remote: <RemoteSettings remote={remote} firstShortcutRef={firstShortcut} />,
          "Athlete and zones": <AthleteSettings model={athlete} />,
          Dashboard: <DashboardSettings powerDisplay={session.powerDisplay} speedDisplay={session.speedDisplay} disabled={dashboardState.kind !== "ready"} onCustomize={() => {
            showRide();
            setEditing(true);
          }} />,
          Appearance: <AppearanceSettings {...appearance} />,
          Strava: view === "settings" && <StravaSettings />,
          Backup: <BackupSettings recording={recording} onRestored={() => setHistoryRevision(value => value + 1)} />,
          Diagnostics: <DiagnosticsSettings />,
        }} />
      </Tabs.Content>
      {phone && !phoneLandscape && view !== "ride" && riding &&
        <button type="button" className="ride-readout" onClick={showRide} title="Return to Ride">
          <RideReadout recording={recording} displayWatts={session.powerDisplay.watts} />
        </button>}
    </div>
  </Tabs.Root></>;
}
