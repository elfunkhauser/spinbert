# Stage 0 follow-up tasks

Owner instruction, 2026-10-07: continue independently while the owner sleeps; document questions and tests that need their participation. No more questions or owner-dependent ride tests are requested during this work session. Stage 1 is not authorized.

## Answers and remaining questions

| Question | Status / later action |
| --- | --- |
| Is the D100 powered, nearby and free of competing clients? | Owner confirmed ready/free before the captures. Recheck this before the next physical test. |
| Cassette or Zwift Cog/Click? | Owner confirmed Cog/Click fitted. Recorded in [inventory](hardware/d100.md). |
| Was the first announced capture actually ridden? | Not explicitly answered; its payload was constant. The second capture contained changing measurements and matched both measurement paths, so this historical question no longer blocks the layout profile. |
| When can the owner perform the ten-minute ride and physical interruption tests? | Arrange in the next interactive session. No appointment or automation was created. |
| Can denial recovery be performed in-process on this macOS version? | Requires the manual permission test below; record any OS-required restart rather than assuming success. |

## Deferred manual acceptance — GitHub #12

These tasks are part of the existing S0-12 TIW-30, not additional product scope. Leave that issue and the Stage 0 acceptance gate open until the required results exist. Simulator/build success cannot complete them.

### M1 — packaged FTMS ride for at least ten minutes

- [x] Build the current debug bundle with `pnpm --dir apps/desktop tauri build --debug -- --locked` using the pinned tools. On Windows use Git Bash for commands that forward `--` through pnpm.
- [x] Quit other trainer clients, power/wake the D100 and open the packaged macOS app in its default mode, **without `--simulate`**.
- [x] Scan, select the D100 and connect. Ride at least ten minutes, including easy/harder effort and coasting to measured zero. No Control Point commands, resistance or ERG targets are part of this test.
- [x] Confirm watts update and remain labelled live only when fresh. Missing data must show an em dash; coasting zero must show `0 W`. A retained stale value must be explicitly marked stale.
- [ ] Record commit/build, macOS/architecture, firmware 0.108, Cog/Click configuration, actual start/end times, observed dropouts and UI delay. Keep raw personal measurement series local; attach only sanitized technical evidence.

### M2 — real disconnect, loss and reconnection

- [x] During a short ride, use Disconnect: current watts clear, connection becomes disconnected and the trainer is released.
- [x] Reconnect in the same process and verify new physical watts; old queued callbacks cannot restore an earlier value.
- [x] With the owner present, interrupt trainer power/range and observe loss. If native disconnect arrives immediately, clearing watts is correct; do not require an artificial stale interval first.
- [x] Restore/wake the trainer, scan and reconnect without restarting when the OS permits. Record time to recovery and any required workaround.

### M3 — stale gap without physical trainer control

- [x] Run a debug build with `--simulate`. Scan/select the explicitly synthetic trainer and connect.
- [x] Observe missing → `0 W` → changed watts. The speed-only packet must not renew power's receipt time.
- [x] At roughly four seconds after connection, the retained 183 W becomes stale; at five seconds a fresh 240 W recovers it. Later a split record produces 200 W, followed by loss around nine seconds.
- [x] Verify the stale label and its non-color explanation visually, then reconnect. This checks presentation only and does not replace M1/M2.

### M4 — actual macOS Bluetooth permissions / adapter state

- [x] With the owner controlling system settings, test denied Bluetooth access, retry after granting access, and adapter unavailable/off when this will not disrupt needed input devices or other connections.
- [x] Confirm a safe actionable error, no fabricated watts, no crash, and successful retry where the OS allows it.
- [ ] First-time permission behavior may require a fresh app authorization state. Do not reset TCC, change bundle identity or toggle global Bluetooth automatically merely to manufacture a test result.
- [x] If macOS requires restarting after a permission change, record the platform constraint and adjust the documented recovery expectation explicitly; do not mark in-process recovery passed.

### M5 — keyboard and shutdown

- [x] Confirm trainer selection, Scan, Connect and Disconnect with the owner's macOS keyboard navigation settings; visible focus must be clear. Automated native key input did not establish focus during the first UI session.
- [x] Quit while connected, connecting and scanning; confirm orderly release and no orphan connection. Reopen and reconnect.

## Evidence already available

Read-only changing-data capture: 260 FTMS / 260 Cycling Power notifications across reconnect, all paired declared powers equal, maximum receipt skew 29 ms. This corroborates wire interpretation, not calibrated accuracy. The production path remains FTMS with an exact model/firmware/flag/length profile. See [inventory](hardware/d100.md) and [verification strategy](testing.md) for context. An earlier read-only transport test received 80 and 20 notifications across two connections at 4 Hz. The first initialization timed out and succeeded on retry. The strict decoder rejected all 100 packets before the firmware-specific layout was enabled.

After the owner went offline, a short packaged-app check showed **real FTMS 0 W at idle** through Rust/Tauri/React with no simulation marker or layout error. Disconnect cleared watts, reconnect in the same process restored current idle power, and closing while connected exited with code 0 and left no owned app process. This is partial M2/M5 evidence, **not the ten-minute ride or positive-power UI acceptance**. The latest source also has 26 automated tests and green macOS/Windows/Linux native build checks, recorded in [CI run 37545381869](https://github.com/elfunkhauser/spinbert/actions/runs/37545381869).

## Riding observation — 2026-10-08: positive power while coasting

The owner reports that watts continue to decrease while the flywheel coasts with the cranks stationary, reaching zero only when the flywheel stops. This is owner-observed behavior; no synchronized raw FTMS/Cycling Power capture of this specific coast-down has yet been recorded. Native App Use showed changing live positive watts during the session, but does not independently establish whether the owner was pedaling at each observation. The owner subsequently confirmed a continuous ride of at least ten minutes without observed dropouts; see the acceptance-session entry below.

Code inspection confirms the UI displays the core's received signed power without deriving watts from speed or cadence. Missing-power packets retain the previous sample with its original receipt time and become stale after three seconds. The decreasing reported values therefore suggest fresh trainer-reported estimates rather than a single frozen UI value; verify that inference with the wire capture below.

Decathlon's [D100 Cog/Click product description](https://www.decathlon.co.uk/p/d100-home-trainer-with-zwift-cog-and-click/355194/m8883242) describes calculated power and states that the device has no cadence sensor. It does not document this exact coast-down behavior or its firmware algorithm. Do not treat residual watts as proven current rider input, or invent a zero-power override from flywheel motion.

- [ ] After the ongoing ride, arrange a labeled read-only capture: steady pedaling, cranks stationary while the flywheel coasts, then full stop. Correlate fresh FTMS power, declared speed and diagnostic Cycling Power across these phases; record notification receipt times. Keep raw series local.
- [ ] Compare sequentially with a manufacturer-supported app or an independent crank/pedal power meter if available, without competing BLE clients. Agreement between the trainer's two BLE characteristics only confirms its own outputs, not rider-power accuracy.
- [ ] Record the coast-down duration and whether zero arrives while stationary. Preserve the finding as a device-data-quality limitation unless a decoding/delivery defect is established. No application logic change is authorized by this observation alone.

## Acceptance session — 2026-10-08

Build/source: `e08be9a`, packaged default-mode `Spinbert.app`, macOS 26.5.2 / arm64. The ride started at 17:06:30 CEST. The owner confirmed at least ten minutes of continuous riding without observed interruptions in response to the combined duration/stability question. The exact stop time and quantified UI latency were not measured. App Use independently sampled changing fresh positive power; it did not continuously monitor the entire ride. Owner also observed coasting values decreasing to zero at flywheel stop; later App Use confirmed live zero at rest. No trainer-control writes or calibrated rider-power accuracy claim.

M2 in progress: App Use pressed Disconnect and observed `Disconnected` / `— W`, then pressed Connect in the same app process and observed `Connecting`. Same-process reconnect restored fresh positive power while the owner confirmed pedaling. After the owner unplugged the trainer, App Use observed the retained last sample explicitly marked `Power is stale` with explanatory text; after a further 12-second observation interval it showed `Disconnected` / `— W`. This interval is an observation bound, not a measured exact BLE timeout. After the owner restored trainer power, Scan rediscovered the device and Connect restored fresh positive FTMS power without restarting the app. The app was still connecting at the first follow-up and live at the next observation, approximately 20 seconds after the command; this includes polling overhead and is not precise recovery latency. No error or workaround was needed. M2 physical UI behavior passes; arbitrary old-callback races remain covered by automated generation tests rather than this manual observation. M3–M5 remain pending in this session.

M3 passed via native App Use on the packaged `--simulate` executable: initial missing data, live zero, live 183 W, retained 183 W explicitly labeled stale with non-color explanatory text, recovery to live 240 W, assembled live 200 W, and simulated disconnection clearing watts with a safe retry error. Reconnect restarted the script. Synthetic device and simulation labels were visible. Deliberate malformed data produced an actionable protocol error; later valid data cleared it. The speed-only packet did not prevent the scripted stale transition.

M5 partial: owner confirmed keyboard navigation, visible focus and control operation. Automated key injection alone did not independently establish traversal. Closing the real connected app left no `training-desktop`/Spinbert process; the subsequently launched simulator closed with exit code 0. Quitting during scan/connect and reopening native mode remain to be verified. M4 is awaiting owner-controlled permission changes.

M4 permission denial passed: owner disabled only Spinbert's Bluetooth permission, then native Scan returned `Allow Bluetooth access in system settings, then retry.` The app stayed disconnected with unavailable watts and did not crash. After the owner re-enabled access, macOS displayed a modal stating that Spinbert would not have Bluetooth access until quit, offering `Quit & Reopen`. The owner's screenshot confirms this OS-required restart on macOS 26.5.2; in-process permission recovery is unsupported in this observed case and must not be claimed passed. Post-restart discovery/connection remain pending. No TCC reset, bundle-ID change or automatic system permission change was used.

M4 recovery passed after the OS-required `Quit & Reopen`: Scan rediscovered D100 and Connect restored fresh FTMS zero at rest, with no permission error. The restart requirement is explicitly retained; this is not an in-process recovery pass. Global adapter-off behavior is awaiting the owner's safe-test decision.

M4 adapter-off passed: owner safely switched global Bluetooth off. The active native link became disconnected and cleared watts; Scan returned `Turn Bluetooth on, then retry.` After the owner switched Bluetooth on, the same app process rediscovered and reconnected the D100, restoring fresh zero at rest. No app restart was required for this adapter-state recovery.

M5 shutdown passed: App Use initiated Scan, observed `Scanning`, then closed the app. A process check found no surviving Spinbert executable. After reopening/discovery, App Use initiated Connect, observed `Connecting`, then closed again; a later process check found no surviving executable. Final reopen/Scan/Connect restored fresh FTMS zero, confirming the trainer was not left unusable by the earlier shutdowns. A final Disconnect released the trainer; the app remains open in native/default mode, disconnected. Keyboard operation remains owner-confirmed, not independently proven by automated key injection.

### Current acceptance status

| Group | Result / evidence boundary |
| --- | --- |
| M1 ride | At least ten minutes without observed dropouts confirmed by owner; sampled positive/live values independently read with App Use. Exact stop time and packet-to-visible-UI latency were not measured. |
| M2 loss/recovery | Passed: manual Disconnect, same-process positive-power reconnect, real trainer power loss with stale then disconnected state, and restored-power reconnect. |
| M3 simulation | Passed: visible missing/zero/changed/stale/recovery/split/loss states and explicit simulation labels. |
| M4 permissions/adapter | Passed for observed macOS denial, OS-required permission-recovery restart, and adapter-off/on recovery without restart. First-time permission prompting was not newly reset/tested. |
| M5 keyboard/shutdown | Keyboard/focus confirmed by owner; connected/scanning/connecting shutdown, absent orphan processes and reopen/reconnect observed. |

Remaining S0-12 evidence task: measure BLE receipt-to-visible-UI delay with an explicitly described, reproducible timing method. Human observations and App Use sampling are not an exact latency measurement. Do not publish raw ride series. Keep #12 open for this evidence task; no functional failure was found in the tested scenarios. Coast-down wire/reference comparison remains an optional investigation of the observation, not a proven defect or a trainer-specific zero override.

## S0-12 latency evidence — 2026-10-08

Instrumented application source `a73f779`, packaged debug macOS app, macOS 26.5.2 / arm64, real D100 FTMS default mode with previously verified firmware profile 0.108 and Cog/Click. The owner agreed to a short varying-effort ride; App Use observed positive live values during this run. Window visible, no simulation, no Control Point writes. Explicit local report flag `--measure-latency /private/tmp/spinbert-d100-latency-2026-10-08.json`.

120 unique fresh power samples were offered to React and confirmed after the render effect plus two animation-frame callbacks. Native receipt and returned acknowledgement use the same Rust `Instant` origin. Report completed with zero pending-record evictions: **minimum 14 ms, median 52 ms, p95 75 ms, maximum 86 ms**. The [sanitized aggregate report](hardware/d100-latency.json) is retained; no personal watt time series or device identifiers are in the report. The exact procedure is in [desktop development](../apps/desktop/README.md#opt-in-stage-0-latency-diagnostic).

These are observed **conservative rendering-latency proxy values**, including publication/coalescing, React scheduling, two frame callbacks and returning IPC. Physical pixels and the trainer's internal latency are not measured. Only power samples selected for presentation count; unrendered/coalesced samples and minimized/background-window behavior are not represented. The maximum is not a guaranteed production latency bound. This completes the previously missing reproducible timing evidence without pretending to measure literal pixel onset.

The measurement app disconnected and exited with code 0, releasing the trainer. All M1–M5 functional results above remain recorded. Closing Stage 0 is pending the final source review and post-cache-fix CI matrix, not more owner-dependent pedaling. The optional coast-down/reference investigation remains unproven device behavior rather than an acceptance failure.

## Stage 0 completion — 2026-10-08

Final review and [CI run 37803613772](https://github.com/elfunkhauser/spinbert/actions/runs/37803613772) at `c40b947` passed: independent core and native macOS/Windows/Linux jobs, 28 tests (14 core, 10 host, four bindings), formatting, warnings-denied Clippy, DTO drift and locked builds. The rendering diagnostic remains opt-in and bounded; core/protocol logic and normal delivery acknowledgements are unchanged. A final packaged default-mode smoke check restored real D100 live zero without the measurement flag, then disconnected/released the trainer and left the app open.

S0-12 and the Stage 0 milestone are complete. Earlier pending statements in this chronological record are superseded by the measured proxy evidence and successful final CI. Exact ride stop time, physical-pixel timing, independent power calibration, a newly reset first-time authorization prompt and hardware on Windows/Linux were not measured and are not claimed. These limits do not negate the documented macOS live-power PoC acceptance. The optional coast-down investigation may be revisited without changing trainer-reported watts now.
