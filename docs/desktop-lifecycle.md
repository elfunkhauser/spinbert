# Desktop recording lifecycle

S1-21 keeps recording in the existing native actor. React visibility does not own the recording or its lifetime.

## macOS idle sleep prevention

While Spinbert is open, the native host keeps `/usr/bin/caffeinate -i -w <application PID>` running. This creates an idle-system-sleep assertion even before a ride starts and after it finishes. The existing process is reused across ticks and recording transitions. The guard is terminated and waited for when the recording actor shuts down; the PID watch also releases the assertion after abrupt application termination. Failure to start or retain the guard produces an explicit UI warning. No new dependency or frontend shell permission is added.

On 2026-11-23, the owner requested that the display stay awake during rides. A second guard runs `/usr/bin/caffeinate -d -w <application PID>` while recording or paused. It releases the display assertion when the ride ends or the app exits. The display can idle to sleep outside rides.

Windows and Linux currently report sleep prevention unavailable. Their native inhibition and suspend observation remain unsupported and require implementation and package verification before a support claim.

## Forced suspend

macOS system power notifications identify intentional sleep and wake. Clock-delta inference alone is insufficient: the physical test on 2026-10-16 entered Deep Idle and DarkWake, but the earlier clock comparison missed it. Display-off alone must not create a system-sleep boundary. Native observation availability is exposed separately from idle-sleep prevention.

On wake, the core seals the last known partial sample and pauses the same activity at its last accepted timestamp. Paused elapsed time includes system sleep; active time and measurement coverage do not. Existing Paused and Gap timer facts pass through the normal SQLite writer. No catch-up samples are created. A previously paused activity stays paused.

The desktop uses one copied `ElapsedClock` origin for transport receipts, live ticks, and recording. On macOS this reads continuous native time, including sleep. Scan deadlines retain their separate operation-time clocks. The recording durability budget excludes observed system sleep but still counts awake time, including manual pauses. Each in-flight batch retains its original budget coordinate, so an older acknowledgement cannot hide newer unsaved awake time. Event and fragment caps remain enforced.

Sleep invalidates source generations and measurement/counter baselines while preserving settings and already-recorded distance. The UI shows Paused after system sleep. If a transport still shows Connected, use Disconnect then Connect, wait for fresh measurements, and choose Resume. Reconnect alone does not resume recording. A pre-sleep connection request or queued Resume cannot bypass this boundary.

The pause notice is separate from storage errors and survives healthy checkpoints. Storage/buffer failure can still interrupt recording, retaining confirmed data. Closing or losing the process uses existing finalization or interrupted-recovery behavior; continuation across an app restart is not added here.

The owner confirmed this policy on 2026-10-16: prevent automatic sleep throughout application lifetime, and pause the existing ride when the user intentionally requests system sleep. Display sleep continues recording normally. Intentional sleep, lid closure, power loss, and process termination can override idle-sleep prevention; reliable BLE capture is not possible during actual system sleep.

## Phone lock and background

Android keeps the screen on while the activity is visible. iOS disables the idle timer while the app is active and declares the `bluetooth-central` background mode. Switching apps or locking the phone leaves BLE links, telemetry, trainer targets, workout execution, and ride recording running while the OS grants background execution. Native lifecycle callbacks track which links to check on return.

On return, Spinbert reconnects previously connected devices that reported a disconnect or stopped sending measurements. Silence means 3 seconds for trainer and other telemetry or 5 seconds for heart rate. Fresh links keep their connection and trainer target. The header shows **Reconnecting equipment…** during recovery. Returning to the background cancels recovery, and a manual connection change takes precedence for that device.

A trainer link replaced during foreground recovery returns with telemetry. **Retry trainer control** starts the ownership handshake, and an acknowledged Reset clears the unconfirmed-stop warning. Recording and paused rides keep their activity ID. The rider chooses any subsequent target. [Trainer handshake](hardware/d100.md#erg-target-retained-after-disconnect-2026-11-26)

If the OS kills the process, the next launch recovers the last durable checkpoint. Test screen lock and app switching on physical phones with live sensors before claiming background ride support. Follow up on long Android rides with a foreground service of type `connectedDevice`. [Android background BLE guidance](https://developer.android.com/develop/connectivity/bluetooth/ble/background)

## Close and Quit

Window close and application Quit route through the same finish/drain/commit gate. On macOS, the default native Quit menu invokes `NSApp.terminate` directly and bypasses this gate. The application replaces that item with a custom Quit action and preserves the rest of the default menu. Command-Q uses this action.

A save failure keeps the app open and presents a native dialog. **Stay and retry** is the safe default. **Cancel** also keeps the app open. Only **Quit without saving** explicitly accepts loss of data after the last confirmed commit. After fixing the storage problem, **Retry save** uses the same activity and finish operation. Successful close disconnects sensors before exit.

## Verification on 2026-10-09

108 workspace Rust tests pass, including the native idle-sleep child lifetime test, clock-delta discrimination, the existing no-catch-up core interruption tests, and native close/finalization failure/retry tests. Clippy with warnings denied, formatting, eleven binding tests, TypeScript/Vite, core isolation, and the debug macOS bundle pass.

In an isolated packaged simulator run, macOS `pmset -g assertions` showed a real `PreventUserIdleSystemSleep` assertion owned by the guard and tied to the application PID. An injected SQLite finalization failure kept the corrected Command-Q path open and showed the native dialog. The owner also supplied a screenshot of that dialog. After removing the test trigger, staying in the app and retrying saved the same activity. The assertion was released after finish. While the window was minimized, confirmed checkpoints continued through 80 seconds. Normal Command-Q then saved a completed 105-second synthetic ride and released the assertion. These tests did not modify the owner's activity database or use physical BLE sensors.

## Accepted macOS scope and limits

- Minimized D100/H10 recording passed in the physical long run. The owner explicitly skipped display-only testing on 2026-10-16; no display-off support claim is made.
- [System-sleep pause and explicit Resume passed](hardware/stage-1-sleep-2026-10-16.md), including recovery of both previously connected sensors without radio reset. Native sleep lasted two seconds before DarkWake; thirty seconds of continuous sleep remains unverified.
- [Adapter loss](hardware/stage-1-adapter-loss-2026-10-16.md) preserved recording and missing fields, with an H10 retry during recovery. [Permission change](hardware/stage-1-permission-2026-10-16.md) required macOS restart, recovered the interrupted recording and restored both streams after reauthorization.
- Windows/Linux native inhibition and suspend handling remain unqualified.

S1-21 is complete for this private macOS scope. The [acceptance matrix](stage-1-acceptance.md) retains the unverified limits and separates them from public/platform release gates.

## Sleep-pause verification on 2026-10-16

145 workspace Rust tests and 16 frontend contract tests pass, with strict Clippy, TypeScript/Vite, formatting, and core isolation. Native tests cover real IOKit registration/cleanup, sleep entry before delayed wake, non-overlapping sleep credits, queued sleep cycles, and keeping the real macOS idle guard active before a ride and after completion. The observer samples time and sleep state under the same native lock before sleep acknowledgement.

Core and actor tests cover same-millisecond sleep, repeated and already-paused sleep, fresh-generation reconnect, stale receipt/queued Resume rejection, and the awake storage-loss limit. Pending native sleep blocks input and clock advancement while already-frozen writer acknowledgements can complete. Event capacity is reserved before state changes.

A real temporary SQLite test simulates an hour of sleep while retaining one activity. An older frozen writer acknowledgement preserves newer budget debt. An injected paused-checkpoint failure remains retryable. Finish produces 2,750 ms active versus 3,602,780 ms elapsed; independent FIT decoding verifies pre- and post-pause record timestamps, retained partial samples, and timer totals. No schema change or new dependency is required.

The initial clock-based candidate failed physical acceptance despite passing deterministic checks. macOS recorded Deep Idle/DarkWake, but that candidate counted the 119,935 ms test ride entirely as active. The test was finished safely and retained; SQLite quick_check passed. The [IOKit-based physical follow-up](hardware/stage-1-sleep-2026-10-16.md) passed automatic pause, same-activity Resume, SQLite checks, and independent FIT validation. That initial follow-up needed a manual Bluetooth reset. Subsequent runs in the same evidence document recovered both pre-connected sensors without a reset. Display-only behavior remains unverified.
