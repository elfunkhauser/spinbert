# Stage 1 macOS acceptance

On 2026-10-16 the owner accepted the private macOS daily tracker with the limits below. Windows and Linux hardware qualification and public distribution have separate gates.

Current verification: 146 workspace Rust tests, 17 frontend tests, TypeScript/Vite build, strict workspace Clippy, formatting, core isolation, and diff checks pass. The frontend connection-control follow-up is documented in the [dashboard contract](desktop-dashboard.md); the Rust/BLE recording behavior is unchanged.

## Required evidence

| Requirement | Current evidence | Status |
| --- | --- | --- |
| At least 60-minute physical recording | [D100/H10 run](hardware/stage-1-2026-10-12.md): 3,992,805 ms, 7,645 valid fragments, independent FIT read | Passed |
| Saved history survives restart | Same long-run evidence, including summary after process restart | Passed |
| Pause, coverage, provenance and missing values | [Core/source contract](source-selection.md), [recording pipeline](recording-persistence.md), [physical pause](hardware/stage-1-2026-10-09.md), [sensor-loss run](hardware/stage-1-2026-10-16.md) | Passed for D100/H10 and tested reference cases |
| Checkpoint loss bound and process recovery | [Owned-process tests](recording-persistence.md) enforce the ten-second accepted-data bound; [physical Force Quit](hardware/stage-1-crash-2026-10-16.md) preserved the confirmed portion | Passed within stated test scopes; no power-loss guarantee |
| Independent FIT decoding | Long-run, paused, sensor-loss, sleep-recovery and interrupted exports checked against saved facts | Passed |
| Minimized recording | Long-run checkpoints continued after minimization | Passed |
| Display-only sleep | The owner explicitly skipped this test on 2026-10-16. Minimization is not display-off evidence; no verified display-off claim is made. | Skipped by owner; excluded from the current acceptance run |
| Intentional system sleep | [Short-cycle recovery](hardware/stage-1-sleep-2026-10-16.md): pause, gap, D100 reconnect, H10 connection, same-ride Resume, SQLite/FIT checks, no radio toggle | Pause and recovery with both sensors pre-connected passed; native sleep lasted two seconds before DarkWake, so at least thirty seconds of continuous sleep remains unverified |
| Permission/adapter loss while recording | [Physical adapter loss](hardware/stage-1-adapter-loss-2026-10-16.md): recording continued, missing fields persisted, both streams recovered after manual scan/connect with an H10 retry, SQLite/FIT checks passed. `permission_or_adapter_loss_does_not_end_recording` covers both errors through host/actor/SQLite | Adapter loss passed with retry; [permission workflow](hardware/stage-1-permission-2026-10-16.md) passed with macOS-required restart, interrupted recovery, denied-access feedback and restored streams. Immediate in-process revocation not exercised |
| Network-disabled account-free workflow | [Owner-operated offline test](hardware/stage-1-offline-2026-10-16.md): reconnect, recording, two pauses, local history and FIT export; saved facts independently checked | Passed within stated owner-reported network scope |
| Normal close and failed-save retry | [Packaged lifecycle checks](desktop-lifecycle.md), real SQLite failure/retry tests | Passed within stated isolated-storage scope |
| Safe backup/restore | [Real SQLite and packaged isolated-storage checks](backup-restore.md), including retained original, rollback, lease and killed replacement | Passed within stated scope; no owner-store replacement performed |
| Themes, history, deletion, diagnostics | [Appearance](appearance.md), [history](activity-history.md), [private diagnostics](private-diagnostics.md), [additional packaged checks](#additional-packaged-checks) | Implemented and checked; see each feature’s limits |

Initial scan timeouts remain an intermittent observation. A first scan after process restart with the app raised found both devices on 2026-10-16, without a timeout. This does not diagnose or establish a fix for the earlier cold-start timeouts. Empty scans must not be presented as successful connection or current measurements.

No external power meter or wheel sensor was available for physical qualification. Their parsers/reference cases do not establish hardware support. D100 FTMS speed does not require bicycle wheel circumference; absent cadence and distance remain absent.

## Owner-controlled system tests

The owner declined agent changes to WLAN, Bluetooth and display state on 2026-10-16. Only the owner performs those actions. Keep each test separate so a failure can be attributed. The agent can operate Spinbert, read confirmed checkpoints, validate saved facts and export FIT without changing these settings.

1. **Offline workflow.** With Bluetooth on, the owner disables internet connectivity, including any alternative network path. While the Mac is offline, the owner operates the packaged app: scan/connect, record, pause/resume, finish, open saved history and export FIT without an account. Agent tooling may also lose connectivity during this interval; the agent inspects the local results after connectivity returns. The owner restores the original network state. Record the actual offline interval and whether each operation succeeded. The existing 60-minute recording is separate long-run evidence; do not call it a network-disabled 60-minute run.
2. **Display only: skipped by owner on 2026-10-16.** No display setting is changed and no display-off acceptance is claimed. Any future test must distinguish display-only sleep from system sleep.
3. **Adapter loss.** During a new recording, the owner turns Bluetooth off while retaining a way to operate the Mac. The recording must stay active with missing sensor fields and advancing confirmed time. After the owner turns Bluetooth on, scan/reconnect, await fresh data, finish, and inspect the persisted missing interval.
4. **Permission loss.** In another recording, the owner revokes only Spinbert Bluetooth permission. Recording continues with missing affected fields and an actionable error. The owner restores permission. If macOS requires Quit & Reopen, finish/save first and record that requirement; do not claim same-process recovery.
5. **Longer intentional sleep.** Connect both D100 and H10 and begin a new recording. The owner stops pedaling, selects Ruhezustand, waits at least thirty seconds, then wakes/unlocks the Mac. Do not reset Bluetooth or power-cycle sensors. The app must remain paused; scan/reconnect both streams, explicitly Resume, finish and validate the same activity. Use actual native sleep timestamps, not the requested duration.

If a sensor has become inactive or is connected elsewhere, record that separately rather than guessing an app failure. Stop a test on an unsaved error; retry saving the same activity before quitting. Existing activities are never deleted as part of this checklist.

## Additional packaged checks

In a packaged macOS run with the D100 and H10, the selected equipment stayed locked while connected, both devices could disconnect and reconnect independently, and selecting **Add another sensor** left the live H10 stream intact. See the [packaged diagnostic export results](private-diagnostics.md#verification) for preview, cancellation, and byte-level checks.

## Completion rule

The owner authorized closing the current private macOS phase after reviewing the completed tests and disclosed limits. Close #28 and #100 against published evidence. Display-only testing was explicitly waived. At least thirty seconds of continuous system sleep remains unverified after native DarkWake; the accepted behavior is automatic pause and successful same-ride recovery with both sensors pre-connected in the observed cycles. Immediate in-process permission revocation was not exercised because macOS required restart. Bluetooth recovery can require retry. Retain these as support limits and open follow-ups, not passed tests.

The [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05) resolves the generated-profile gate (pre-release issue #24). Release dependency notices (pre-release issue #96) remain a separate check. Optional TCX/CSV and Windows/Linux qualification remain open follow-up work outside the completed private macOS milestone. Closing that milestone neither authorizes public distribution nor Stage 2 implementation.
