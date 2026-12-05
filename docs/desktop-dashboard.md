# Desktop dashboard — S1-10

Implemented locally on 2026-10-08. Desktop React renders native values/status; training selection, expiry, timing, distance and recording logic remain in the existing Rust core/recording actor. No cloud account or trainer-control writes.

## Interaction and ownership

- One Bluetooth scan feeds separate advertised-FTMS trainer and additional-sensor pickers. Actual connect-time capabilities remain authoritative. The typed sensor API connects/disconnects additional devices independently; disconnecting the trainer no longer disconnects all sensors.
- Each equipment row shows Connect or Disconnect for the selected device. The trainer picker locks while connected. If another sensor of the same type is available, select it in that row to connect it. Other connected sensors keep their own Disconnect action.
- Native snapshots include sensor connection status and the actor's selected live metrics. Power, HR, cadence and speed are instantaneous eligible readings; distance is the canonical accumulated ride total. Missing readings show a dash; zero remains zero where the core considers it valid. Indoor speed/distance carry estimated labels. Recording samples remain coverage-weighted facts; React does not recalculate them.
- **Settings → Dashboard → Power display** selects **3 s** (default) or **Instant** and saves the choice on this device. The power readout, % FTP tile, compact ride readouts and paired phone readout follow this choice. In 3 s mode the core weights each selected power reading by its covered time in the trailing three seconds, using native receipt timestamps. The first reading appears immediately. Loss of power clears the readout, and a source change, pause or resume starts a fresh window.
- The power trace and ERG target deviation use instantaneous selected power. Ride averages, recording, FIT export and ramp-test scoring use their existing canonical inputs.
- Per-metric preferred-source controls are collapsed by default. The native selector retains the selected preference through temporary loss and supplies candidates/availability. A different active source is shown as fallback; no source explicitly says no fallback available. Automatic clears the preference. Preferences apply to this app session; stable persisted device-priority identity is not promised.
- Start creates a new activity identifier. Pause/resume/finish use the existing recording commands and native clocks. Busy UI actions prevent competing controls. No optimistic completion: `Saved locally` is shown only for native completed state after commit acknowledgment. Active and elapsed time stay separate; the UI shows the confirmed saved-through position and pending changes.
- Finalization failure offers Retry save. Interrupted recordings with pending data offer Retry interrupted save; successfully draining them preserves interrupted state, never promotes them to completed. Normal close uses the same native finalization gate.

If database initialization fails, the same bounded actor runs live source selection without a writer. Start is unavailable, storage failure/restart instructions are visible, and telemetry/preferences remain available; no duplicate fallback selector is introduced.

One screen uses semantic palette tokens. Alternate appearance themes/settings remain S1-22. Existing session hook owns UI drafts, commands and subscription lifetime; focused metric, recording and device components own presentation. Display helpers only format units and duration.

## Verification on 2026-10-08

98 Rust tests and ten IPC/presentation tests pass; workspace Clippy with `-D warnings`, formatting, TypeScript/Vite, core isolation and macOS debug package builds pass. New actor/runtime tests exercise idle live HR, preferred-source selection/fallback, interrupted-storage retry and an actual filesystem-induced storage startup failure that retains HR and rejects recording. IPC tests check source/protocol identity, Automatic, registered main-window permissions, signed/zero/missing values, unit conversions and durations above 24 hours.

Packaged native UI operated through app automation with `--simulate --recording-directory <disposable directory>`:

1. Scan showed distinct synthetic trainer and HR devices; the opened trainer dropdown contained only the FTMS trainer.
2. Additional HR connect displayed 120 bpm; trainer connect displayed 183/240 W alongside HR and declared estimated speed. The scripted trainer disconnect cleared its metrics while HR continued.
3. HR preference was selected through the native dropdown/keyboard; HR disconnect cleared the value, retained an unavailable preferred source and explicitly showed no fallback available. Actor tests separately prove two-source fallback.
4. Start, pause, resume and finish displayed their correct states. Paused time was excluded from active time; completed state had no pending facts. A synthetic SQLite trigger made finalization fail: visible unsaved/degraded status, Retry save and no false Saved. Window close stayed open on failure; removing the trigger allowed the same activity to complete.
5. Normal window close during recording exited and finalized its activity. After reopening the disposable database, three synthetic activities were completed, pause totals differed correctly, and power/HR samples existed. Restart opened idle without automatically starting a session.
6. Tab reached a source summary with a visible lime focus outline; Shift+Tab reached Start ride and Space started recording. Source dropdown selection also worked with Down/Return. Summary/select/button labels are exposed in the native accessibility tree; status/failure/missing/estimated states use text rather than color alone.

7. A file occupying the configured data-directory path caused a real startup filesystem failure. The packaged app showed recording unavailable, disabled Start, retained scan/connect/preferences and displayed synthetic 183 W plus 120 bpm through the same core actor.

Contrast calculations for the Performance palette: primary text/surface 15.22:1, muted text/surface 7.46:1, control border/control 3.87:1, accent/gradient endpoint 11.49:1, primary button label 15.43:1 and error text/background 10.55:1. Alternate themes and full assistive-technology audits remain separate.

## Limits and next tests

This is synthetic packaged acceptance, not fresh physical D100/H10 recording acceptance. Next run the dashboard with both physical devices: start/pause/resume/finish, independent sensor loss/reconnect, saved-data verification after restart, then long-run/offline/FIT acceptance in S1-16. History UI is S1-11; FIT export is S1-13; sleep prevention/richer close choices are S1-21.

CSC/CPS wheel speed/distance still require an explicit circumference. The core validator/selector and SQLite setting exist, but their desktop configuration/restore bridge remains S1-25 / TIW-125; do not claim wheel-derived recording support until it is completed. Missing fields remain missing in the meantime. This does not block the initial D100/H10 test.
