# Windows QA — 2026-11-25

## Revalidation — 2026-12-01

Rebased the Windows lifecycle changes onto `0d206e8` and removed obsolete mobile
monitor references. All 655 Rust tests and 119 frontend tests passed, as did the
frontend build, Clippy, formatting and core-isolation checks. The backup recovery
test now closes its inspection connection before expecting Windows to delete the
old copy. No new physical sleep/wake or device acceptance was performed.

The following sections record the earlier QA runs, not current open-issue status.

Scope: local Windows x64 debug executable, automated tests and the packaged
synthetic trainer. No physical Bluetooth devices, real system suspend, cloud
account changes, signing or installer acceptance. Base commit:
`84c4bc061c042f46716d5eff4047f00fea52bbcf`, plus the local Windows lifecycle fix.

## Findings and fix

The recording controls initially displayed two warnings on Windows: sleep
prevention was unavailable and system sleep could not automatically pause a
ride. Both were accurate: only macOS had a native desktop lifecycle adapter.

The Windows adapter now uses `PowerCreateRequest`/`PowerSetRequest` for system
and display requests. The handles can move between async workers and are
released on drop. The display request follows the existing recording/paused
lifetime; the system request follows the existing application service lifetime.
`PowerRegisterSuspendResumeNotification` delivers native suspend/resume events
to the existing sleep interval and trainer-dispatch fence logic. Interrupt time
includes sleep, so suspension is not counted as active riding. Duplicate wake
notifications do not count sleep twice or re-arm trainer control.

The UI warnings remain available for actual API failures. They were absent in
the updated native app at idle, during recording and while paused. The formerly
Mac-specific success text now says “computer”. No warning was merely hidden.

## Automated evidence

| Check | Result |
| --- | --- |
| `cargo test --workspace --locked` | 600 passed, 0 failed, 0 ignored |
| Windows adapter tests (included above) | 6 passed: real request handles, registration/drop, synthetic callbacks, duplicate/delayed events, clock conversion and unavailable status |
| Recording display-guard integration test | Enabled and passed on Windows; idle → recording → paused → completed |
| `pnpm --dir apps/desktop test` | 98 passed |
| `node --test services/strava/*.test.mjs` | 31 passed, offline contract fixtures |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed |
| `cargo fmt --all -- --check` | Passed |
| `node scripts/check-core-isolation.mjs` | Passed |
| Generated TypeScript binding diff | No semantic diff; generated line endings normalized back to checkout |
| Tauri debug build, no bundle, locked Cargo dependencies | Passed |

Rust tests include recording recovery/process kills, SQLite migrations and
backup/restore, independent FIT decoding, bounded workout import/export,
trainer command fencing, simulator outcomes and workout execution. These are
automated cases, not claims of native-dialog or physical-device acceptance.

## Native app checks

The actual Tauri WebView2 was automated over a local debugging connection.
The Windows Computer Use helper was unavailable (`native pipe ... os error 2`).
This was not a browser-only mock of the backend.

- Synthetic FTMS discovery, connection and live power/cadence/speed.
- ERG increment 100 → 110 W and trainer acknowledgement.
- Start, pause, resume and finish/save. Pause held active time while elapsed
  time continued; trainer Stop was confirmed and resume did not re-enable ERG.
- Saved ride in History with charts, coverage, averages, distance and pause
  accounting. Persisted ride was present after closing and reopening the app.
- Created and saved a one-minute, 150 W workout; it survived restart. Preparation
  and automatic ERG execution completed, leaving recording running as designed.
- Connected the synthetic HR strap during recording; live heart rate appeared.
- Confirmed both sleep warnings absent during recording and pause after the fix.
- Opened athlete and appearance settings; this is navigation coverage only.
- Inspected the ride layout at 1920 × 1009 and 1024 × 680. At minimum desktop
  width, document width equalled viewport width and the primary action remained
  visible. The side panel scrolls vertically.
- No JavaScript page errors observed in the updated simulator session.

## Remaining limits

- Real suspend/resume, lid close, hibernation, Modern Standby/battery policies and
  long rides remain untested. Callback injection proves app handling, not OS or
  firmware delivery under actual suspend. Windows power requests do not override
  explicit user sleep or all system power policies.
- `powercfg /requests` requires elevation on this PC, so independent inspection
  through that command was unavailable. Native API calls and registration tests
  succeeded without elevation.
- Physical trainer response, BLE permissions/reconnection, remote controllers,
  actual sensor selection and background hardware behavior remain open.
- Native file-picker export/import and backup/restore UI flows were not exercised;
  their underlying paths are covered by automated tests. Live Strava OAuth/sync
  and updater distribution were not tested.
- Non-failing build/test diagnostics remain: ts-rs reports an ignored
  `deny_unknown_fields` attribute; Cargo notes the existing debug PDB filename
  collision; Vite reports a large JavaScript chunk; some React tests emit `act`
  warnings. None failed this QA run, and they are distinct from the fixed UI warnings.

Local evidence and synthetic databases are under
`%LOCALAPPDATA%\SpinbertQA\2026-11-25`; they are not committed. QA used
`--simulate --recording-directory <that directory>\recordings` and a separate
WebView2 profile, preserving the normal user database and UI preferences.

Reproduce the native build from the repository root with the pinned Node
24.21.0, pnpm 11.19.0 and Rust 1.99.0 toolchains:

```powershell
pnpm.cmd --dir apps/desktop tauri build --debug --no-bundle --ci -- --locked
```

The `.cmd` shim preserves the Cargo `--` separator on Windows.

## Extended QA pass

The subsequent pass used the same native executable and isolated simulator
database on Windows 11 Pro, build 26200. It added live negative-input,
connection-loss, crash-recovery and accessibility checks; it did not rerun the
unchanged 729-test automated suite or modify application code.

### Confirmed open findings

1. **P2 — Workout preview bypasses invalid form fields.** In
   `apps/desktop/src/components/workouts/WorkoutLibrary.tsx:234`, Check preview is a `type="button"`
   that calls `model.check()` without validating the form. Reproduction: create
   a workout, provide a name, replace the default Duration with `garbage`, then
   click Check preview. The field remains invalid, but the preview reports the
   previous 60-second interval. `DurationField` correctly sets custom validity
   and leaves the model at its last valid value, so **Save is blocked**. This is
   misleading preview feedback, not a demonstrated invalid save. Validate the
   form before checking its model. Evidence: `invalid-duration-preview.json`
   and `.png` in the local QA directory.
2. **P2 — Settings tabs have invalid accessibility ancestry.**
   `apps/desktop/src/pages/SettingsLayout.tsx:16` puts named `section` landmarks
   between the tablist and its nine tabs. axe reports `aria-required-children`
   and `aria-required-parent` (tool impact: critical). The keyboard ArrowDown
   behavior worked, but the semantic hierarchy is invalid for assistive
   technology. Use a valid tablist structure with non-landmark grouping.
3. **P2 — Status button names omit their visible text.**
   `apps/desktop/src/components/training/StatusBar.tsx:116` sets names such as “Trainer settings”
   while showing the device name, or “Remote settings” while showing “No remote”.
   axe reports `label-content-name-mismatch` for all three badges (serious).
   Include visible status/device text in the accessible name so speech users
   can address the label they see. Reproduced across all four main sections.
4. **P3 — Missing main/navigation landmarks and page headings.**
   `apps/desktop/src/pages/TrainingScreen.tsx:189` exposes the primary navigation as a
   tablist outside a navigation landmark. Stable audits report no main landmark;
   Ride, History and Workouts also lack a level-one heading. These are navigation
   and orientation problems for assistive technology, not recording failures.

Findings were checked after UI transitions settled. Raw axe reports are in
`accessibility-expanded.json`. Severity above is the QA priority; axe's “critical”
is an accessibility classification, not a claim of application crashes or data loss.

### Additional successful checks

| Scenario | Observed result |
| --- | --- |
| FTP −1 | Native form validity rejected it; no save |
| FTP 250 W, maximum HR 190 bpm | Saved and retained after process restart |
| Power zone lower 120%, upper 80% | Rejected with explicit bound-order error; inputs retained |
| Corrected zone 50–75% FTP | Saved and retained after restart |
| Local diagnostic preview | Windows x64, healthy storage, active sleep prevention, no error categories; no export/upload performed |
| Trainer disconnect during recording | Trainer values became missing, HR continued and recording stayed active |
| Trainer reconnect | Fresh values returned without restoring the previous ERG target |
| Save with trainer data gap | History showed 31 seconds recorded / 18 seconds missing for trainer metrics; HR covered all 49 seconds |
| Ride comparison | Loaded other ride and displayed differences, coverage and overlaid charts |
| Hard kill of QA process during recording | The 36 seconds already reported saved were recovered as Interrupted / process_recovery, with 0.24 km and measurements retained |
| Restart after kill | Ready to record; no automatic continuation of interrupted recording |
| ERG 999 W and 49 W | Invalid against 50–600 W; previously confirmed 100 W remained unchanged |
| Rapid 200 → 250 W edit | Final confirmed target was 250 W |
| Double-click Start, then double-click Finish | Exactly one additional 15-second ride appeared (four → five records), no duplicate |
| Empty workout name | Preview returned “Workout name is required.” |
| Invalid duration | Save blocked with “Use e.g. 5:00, 10m or 1h 30m”; preview defect listed above |
| Correct duration `2m` | Editor total/interval changed to 2:00 |
| Cancel workout editing | Draft discarded; saved workout count stayed at one |
| Settings keyboard navigation | ArrowDown moved focus and selection from Trainer to Equipment and onward |
| Eight theme choices | All switched; no axe color-contrast violations on the Appearance screen after transitions completed |
| JavaScript runtime | No page errors observed during the expanded connected sessions |

Contrast checks are limited to the rendered Appearance screen, not every state
of every theme. Immediate scans during color transitions produced transient
mixed-color failures; settled reruns did not reproduce them and they are not
listed as defects. Results are in `contrast-expanded.json`.

Crash evidence is in `before-crash.txt` and `after-crash.txt`. Only the isolated
QA process was forcibly stopped. The normal user app and database were not
used for destructive testing. Real power loss, physical suspend and the native
file-picker flows remain outside the verified scope described above.

## Physical trainer and Polar H10 follow-up

Windows 11 Pro build 26200, Generic Bluetooth Radio, native debug build from
`c5a23f8` with the local Windows power-management changes. Both launches used
the real BLE backend. Equipment was a DECATHLON trainer, reported model 355194,
firmware 0.108, and a Polar H10.

| Check | Observed result |
| --- | --- |
| Trainer while pedalling | Power and speed arrived and the trainer acknowledged an ERG target of 100 W. Cadence and the rider's perception of the load change remain open. |
| H10 availability | After initial dropouts, a separate observation window contained 29 heart-rate readings over 71 seconds. |
| Both devices at rest | The Ride screen showed two connected devices, measured zero watts and a heart-rate value. No recording was running. |
| H10 loss | The live heart-rate value cleared, the source dialog reported missing data, and the trainer continued to report live measured FTMS power at zero watts. |
| H10 recovery | Connecting the remembered sensor progressed from Connecting to device not found. The next BLE scan offered no heart-rate sensor. |
| Trainer disconnect | Manual disconnection while stationary cleared watts, speed and the target from the UI. |
| Trainer recovery | Reconnecting returned “Bluetooth communication failed. Disconnect and retry.” The error recurred after a scan and after a normal app restart. The trainer remained selectable. Its physical wake state during those retries was unconfirmed. |
| Restart with peripherals unavailable | The same executable reopened ready to record, with missing metrics and no displayed target. A successful reconnect is still needed to check for target replay. |
| Available power states | Windows reports S3 and hibernation support. Firmware does not offer S0 Low Power Idle, so Modern Standby needs another host. No suspend was induced. |

Next physical run: wake the trainer, wear the strap, verify both live sources
while pedalling, then record, pause and finish a short local ride. Check saved
source coverage, trainer Stop and perceived release. The longer ride, physical
sleep/wake and controlled individual link interruptions remain open.
