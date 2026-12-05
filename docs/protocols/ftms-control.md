# FTMS control contract

## Capability-driven trainer controls

At each connection, Spinbert decodes the feature bits, reads the related ranges, and subscribes to the control point and status. Each command requires ownership. The dated implementation notes below describe earlier builds.

Resistance (0x04) takes one unsigned byte in tenths of a level. The six-byte 2AD6 characteristic uses signed minimum and maximum and an unsigned increment, all in tenths. Spinbert requires its advertised endpoints to fit the command byte and align to the advertised grid. The three-byte GSS characteristic describes the fields as both whole levels and decimal exponent +1. Spinbert uses only command bytes valid on both grids. For example, `00 14 01` allows levels 0, 10 and 20. The rider enters a usable level or steps between levels. Opening a tab sends no command. [Legacy SIG characteristic definition](https://github.com/oesmith/gatt-xml/blob/master/org.bluetooth.characteristic.supported_resistance_level_range.xml)

Direct incline (0x03) requires its feature and a readable range that includes zero on its grid. Simulated grade (0x11) requires the separate simulation bit. It uses readable inclination bounds within ±25% with zero on the advertised grid. Only simulation-only trainers with no incline range use the ±10% fallback. A missing required range, an unreadable range or implausible bounds disable the affected controls. Rust sets wind to zero, rolling coefficient to 0.004 and wind coefficient to 0.51. FTMS Table 4.20 encodes these as 0, 40 and 51. The UI exposes only grade.

## Pinned sources

The [FTMS 1.0.1 full HTML](https://www.bluetooth.com/specifications/specs/html/?src=ftms-v1-0-1_1756429637%2FFTMS_v1.0.1%2Fout%2Fen%2Findex-en.html) was readable in the In-App Browser on 2026-10-16. The earlier review's redirect failure no longer blocks access. The revision date is 2024-10-01. Incorporated errata are listed in the [telemetry contract](ftms-telemetry.md#pinned-primary-references).

The [official GATT Specification Supplement](https://btprodspecificationrefs.blob.core.windows.net/gatt-specification-supplement/GATT_Specification_Supplement.pdf), dated 2026-09-09, was checked again against SHA-256 `34ad6b5f2e48c29759c2ef17f01502cb60080aff5d213712a6f581c56c9150b8`. Range layouts are in sections 3.228, 3.230 and 3.231, printed pages 182–183. This URL is mutable. Source documents stay outside this repository; tests use independently authored synthetic bytes.

## Read-only capability and range decoding

Feature 0x2ACC contains two little-endian u32 fields, exactly eight bytes. First-field bit 14 means power measurement. Second-field bits 1, 2, 3 and 13 mean target inclination, target resistance, target power and indoor-bike simulation respectively. Other bits remain available as raw metadata and do not enable controls. These bits describe advertised support, not ownership, an acknowledged setting or measured output.

Power range uses signed 16-bit minimum and maximum watts and an unsigned 16-bit increment. Inclination uses the same layout in tenths of a percent. Both require exactly six bytes. Reject reversed limits and zero increments. Target validation uses inclusive limits and increments relative to the minimum, with widened arithmetic for signed endpoints. A valid range alone does not enable dispatch.

The newer GSS resistance range uses three unsigned octets. Diagnostics preserve the original bytes. The pinned GSS description has inconsistent scale text, while FTMS Table 4.15 specifies an unsigned one-byte command in tenths of a level and Table 4.26 specifies a signed two-byte status in tenths of a level. Do not substitute the status layout for the command layout or silently copy a common two-byte command implementation. A raw resistance level is not inherently a percentage.

## Procedures and lifecycle

FTMS sections 4.16.1–4.16.4 require GATT Write Characteristic Value and Control Point indications. Configure indications before requesting control. Await the indication containing response opcode 0x80, the request opcode and its result. A successful GATT write alone is not procedure success. Only one procedure may be outstanding; ATT errors do not start or queue it. Missing indication configuration and an already running procedure have distinct ATT errors.

Section 4.16.4 defines the start boundary as the successful write response. It does not specify a numeric application timeout. The app uses a 10-second total host deadline from effect issuance through write completion and procedure indication. Write completion does not extend the deadline. This is an application policy, not a SIG-prescribed 30-second timeout. On ambiguous submission or timeout, invalidate the control connection. Local operation IDs cannot distinguish two wire replies to the same opcode. Reconnect with a fresh generation and explicitly reacquire control before further commands. A failed or timed-out Stop must not be displayed as confirmed physical release.

Request Control is opcode 0x00. Target power is 0x05 with signed 16-bit watts. Target inclination is 0x03 with signed 16-bit tenths of a percent. Power zero is not a generic disable operation. Start/Resume is opcode 0x07 without parameters. Stop/Pause is 0x08 with one byte, 1 for Stop or 2 for Pause. Both require ownership. Reset 0x01 revokes ownership and resets settings, so it is not a transparent resume operation.

Indoor-bike simulation 0x11 uses six parameter bytes in order: signed 16-bit wind speed in 0.001 m/s, signed 16-bit grade in 0.01 percent, unsigned 8-bit rolling coefficient in 0.0001, and unsigned 8-bit wind coefficient in 0.01. Table 4.20 labels both coefficients unitless. Simulation support is distinct from Target Inclination support and its range. Simulation dispatch requires an explicit grade envelope and ancillary parameters.

## Status subset

FTMS section 4.17, Tables 4.25–4.26 define separate notifications. Decode Reset, user Stop or Pause, safety Stop, user Start, changed inclination, changed resistance, changed power, and Control Permission Lost. Validate exact message lengths and the Stop/Pause parameter. Reject unsupported opcodes explicitly. The resistance status is signed 16-bit, unlike the command and range metadata.

A status is not a response to our pending procedure. In particular, target-change status may be sent to other clients, so absence of that status does not invalidate a successful Control Point indication. Control-lost status, Reset, disconnect and native sleep must revoke dispatch before any subsequent target write.

## Physical evidence and limits

The [2026-10-16 D100 inventory](../hardware/d100.md#stage-2-read-only-control-inventory-2026-10-16) records fresh feature bytes, ranges, firmware and Control Point/Status properties across two connections. It confirms a six-byte resistance-range discrepancy. The standard decoder rejects that layout, leaving normalized resistance limits unknown. No Control Point commands were sent.

## Core procedure policy

`training_core::ftms::procedure::ControlSession` consumes caller-supplied monotonic processing time and returns typed effects. It has no OS clock, BLE handle, database or UI dependency. The native host may call `connected` only after a verified fresh control connection with Write With Response support and successful Control Point indication and Status notification setup. Increasing an application generation alone is not a fresh transport connection.

The caller requests Acquire, polls `next_effect`, submits its command bytes through the native worker, and feeds the native write result and Control Point response back. Either callback may arrive first. The core retains at most one early response and requires both facts before acknowledgement. One operation and one latest queued command bound memory use. Native operation IDs correlate local write callbacks only. Wire responses still contain no transaction ID.

The native adapter rejects a Control Point response captured before the current effect was issued. It derives the issue time from the core's existing deadline through `pending_since_ms`, without adding clock state or renewing the procedure budget. This prevents an old same-opcode response delayed in the host queue from acknowledging a later effect. A duplicate captured after the later effect begins remains indistinguishable on the wire.

Acquire, power, capability-gated resistance, direct inclination, indoor-bike simulation, Start, Stop and Pause are implemented in core. Power and inclination each require their own feature, valid advertised range and ownership. Simulation requires its distinct feature and an explicit host-proven grade envelope. There is no raw arbitrary-command escape hatch. Requested and acknowledged power are separate snapshot values. Measured power remains exclusively in the telemetry pipeline. A rejected target does not replace the previous acknowledged target.

Stop/Pause supersedes a queued target and prevents another target from replacing it. An outstanding procedure must finish or time out before a Stop can be submitted. Stop cancels an unsent acquisition. If acquisition may already have been submitted, Stop invalidates control rather than allowing its delayed response to acquire ownership. Repeated Stop while the same Stop is queued or outstanding produces no duplicate procedure. Stop is never encoded as target power zero.

Timeout, ambiguous submission, malformed/wrong-opcode responses, control loss, reset and lifecycle interruption clear queued commands and ownership. Control stays unavailable until an actual fresh connection and explicit acquisition. A definite ATT rejection or proven non-submission is distinct from ambiguous delivery and causes no automatic retry. Old-generation callbacks are ignored before their timestamps can advance the session clock. Duplicate responses with no outstanding procedure are ignored; the protocol cannot identify a malicious or nonconforming duplicate of a successful same-opcode response arriving during a later procedure.

The recording owner routes native readiness, status, and indication events and advances procedure deadlines. A matching Stop/Pause status while that procedure is pending neither acknowledges the procedure nor revokes the requested stop. The core still awaits its Control Point response. Other user/safety stops interrupt dispatch. A queued Stop or an acknowledged FTMS procedure is not proof of physical resistance release.

## Native dispatch fence

`control_dispatch::DispatchFence` is shared by the recording service and its native suspend observer. Pause, Finish, restore, failed mailbox sends, trainer disconnect and service shutdown revoke permits before waiting for the recording owner or BLE transport lock. A native WILL_SLEEP event revokes directly in the existing interval handler before IOKit acknowledgement. Wake changes the revision again and never arms a target. HR-only disconnect does not revoke trainer control.

The ordered owner stamps an intent with its current revision before asynchronous work. Only an explicit current intent with confirmed control readiness may arm targets. An old preparation acknowledgement must retain its old revision and fail rearm after a newer Stop. A cleanup Stop/Pause permit cannot submit a power target, acquire ownership or start training. Poisoned locks and exhausted revisions deny dispatch.

The fence checks permission under a short mutex for every poll of the lazy native write future. Revocation takes that same mutex. The mutex is released whenever the poll yields, and a bounded watch notification wakes a pending submission on revocation. If no backend poll occurred, rejection is definitely not submitted. After any poll, cancellation is conservatively ambiguous. No mutex is held across an asynchronous wait.

This boundary is backend submission, not a claim to cancel an OS write. The locally pinned `btleplug` 0.13.4 macOS `corebluetooth/peripheral.rs::write` enqueues a WriteValue and then awaits a reply. Once the backend accepted that message, it may still execute after revocation. The future must be lazy; future dependency/platform changes require checking that assumption. Physical Stop timing and resistance release are still unverified.

The recording owner grants dispatch permits. See the [recording contract](../recording-persistence.md) for database operation ordering and cancellation.

## Connection-bound native writer

`control_io::ControlWriter` uses the existing btleplug Peripheral and Write With Response. Its constructor requires the FTMS Control Point Write/Indicate and Machine Status Notify characteristics; the host must first establish both subscriptions successfully. No second Bluetooth manager or global transport lock is involved. The BLE connection path now constructs it only after successful optional control subscriptions. No Tauri command can dispatch through it yet.

A worker serializes writes with one pending queue slot. It accepts typed core effects, their original issue time and the ordered owner's permit. Generation mismatch, duplicate/non-increasing operation IDs, a full queue, invalid issue time, deadline overflow or expiration before backend polling return NotSubmitted. Queue wait consumes the same ten-second procedure budget defined in core. Each backend poll checks the original deadline and both the owner fence and a private connection-liveness fence. The private liveness permit cannot authorize an owner intent or rearm a retired connection. Stop-only owner permits remain limited to Stop/Pause.

An in-flight revocation, deadline expiration after backend polling, backend error or caught backend panic returns Ambiguous and retires this connection's writer. A fresh owner intent cannot reuse it. A new verified connection needs a new writer. Retiring an old writer does not revoke a newer connection's owner permit. Backend panics are caught before unwinding through dispatch locks. Last-handle drop retires and aborts the worker; a lost worker acknowledgement is conservatively Ambiguous. Native disconnect/status routing must call retirement before any slower event handling.

Written means successful GATT Write With Response only. It does not grant FTMS ownership, acknowledge the FTMS procedure, prove physical resistance release or cancel a backend-accepted write. The pure procedure engine still requires the matching Control Point indication. btleplug errors currently do not provide a verified portable ATT-rejection classification here, so they remain Ambiguous rather than being guessed as AttRejected.

Seven synthetic I/O-boundary tests inspect actual core command bytes and cover stale generation/operation/intent, Stop-only permission, in-flight revocation, connection-specific retirement and fresh-link recovery, queue bounds, original-deadline expiration and backend error/panic. A fake monotonic clock and controlled pending futures avoid hardware commands or wall-clock timeout sleeps. Subscription routing is implemented below; owner request/effect dispatch, packaged-app behavior and physical trainer acceptance remain open.

## Subscription and ordered owner routing

A primary native trainer connection may receive a ControlSetup containing the recording owner's fence and the globally increasing primary-session generation. Generic sensor connections and read-only inspection pass no setup. The native adapter reads capabilities through core decoders, establishes Control Point and Status subscriptions and constructs the writer only if its attribute checks succeed. Partial control setup is unsubscribed and leaves a telemetry-only connection. Optional control setup finishes before enabling measurement subscriptions so setup waits cannot accumulate a telemetry backlog. Connected precedes Ready on the existing bounded transport channel. These are implementation rules, not yet hardware-verified subscription claims.

Sensor generations are per device. Control generations use the primary Session's counter, so switching trainers cannot reuse a control generation. Runtime checks primary device, sensor generation and control generation before forwarding events. Rejected Ready events retire their writer. The existing recording actor remains the sole core-state owner; callbacks only retire native links and revoke admission. Its private control adapter consumes core capabilities, indications, statuses and disconnects, and ticks the existing pure ControlSession. Readiness stays Unowned and does not Acquire, Start or change a target. It keeps GATT write success separate from the FTMS indication. Stale, disconnected and pre-sleep frames cannot alter the current control state.

Native interruption Status and malformed known Status retire the writer before event forwarding using the shared core policy described below. A native disconnect hint retires control before the asynchronous is_connected check; a hint later confirmed as an already-reconnected telemetry link leaves measurements connected but requires fresh control setup. Queue overflow retires the writer before waiting to report generation loss. Explicit disconnect, transport drop, recording-service drop and failed actor handoff also revoke/retire. Sleep, restore and input overflow invalidate owner readiness without rearming it on resume.

Five owner/actor tests cover readiness without auto-acquisition, stale generation/retirement isolation, indication-before-GATT ordering, status loss, lifecycle invalidation, disconnected/malformed/unsupported frames and live HR continuing after control loss. A transport-channel test distinguishes per-device and control generations during overflow. Actual BLE subscription failure/success, simulator command scenarios, manual owner request/effect dispatch and physical Stop remain open acceptance work. No app control command is exposed by this slice.

## Immediate Status fencing and matching cleanup procedures

The core exposes its existing status_fault policy as one pure function, reused by both receive_status and the native observation gate. ControlLost always revokes ownership. Reset, safety-stop and user Stop/Pause interrupt; a matching Stop or Pause already pending in core remains non-acknowledging and does not invalidate its own procedure. No second host copy of this classification exists.

Before queuing a Status frame, the native adapter asks the recording service to inspect the current pending command under the short owner lock. For a known interrupting Status with no pending procedure, it revokes intent permits and queues the Status under that lock, retaining the subscribed writer. The actor releases ownership and clears queued targets. A malformed Status or interruption during an outstanding procedure still retires the writer before releasing the lock. It also revokes the global intent fence only when the writer's control generation is current. A late old-link callback can therefore retire its own link without revoking a new connection's permit. Unknown unsupported Status opcodes remain ignored. The callback never changes the pure core state or acknowledges a command; the queued frame still passes through the ordered actor. This closes the target-poll gap while preserving an in-flight cleanup Stop/Pause that still needs its GATT response and FTMS indication.

A liveness hint prevents a writer retired before Ready delivery from being published as a usable connection. It is not a replacement for atomic per-poll write admission. Four synthetic callback/actor tests verify user Stop blocks a pending target before actor processing, matching Stop and Pause stay live and await both acknowledgements, old-link observations leave fresh intent valid, and retirement before Ready cannot publish readiness. Tests use the same owner fence in the actor and fake native writer.

Owner request admission now serializes original revision capture and mailbox admission with revoking admission. Send-error handling does not reacquire the already held owner lock. Capture-lifecycle cleanup Stop and simulator/physical acceptance remain open. No Tauri command can actuate a trainer in this slice.

## Explicit Rust request/effect/write-result path

RecordingService::trainer_command stamps the original control generation, intent revision and processing-clock request time under the short owner/admission lock, then queues the typed command on the existing actor. Its reply confirms queue acceptance only. control_state returns an atomic snapshot/outcome/readiness projection; only the core's successful FTMS indication combined with GATT acknowledgement changes confirmed target power. FTMS rejection remains visible and preserves prior confirmed power. This Rust API is not registered as a Tauri command. Readiness and incoming device frames cannot automatically Acquire or Start.

The actor validates the stamped generation, revision, sleep boundary, current writer and core command policy. It stores the accepted permit without refreshing it later. One effect flight calls the connection-bound writer outside the owner lock; completed results return to the same core session. Latest-power coalescing stays in core. Old generations and pre-Stop queued targets fail before submission. New readiness, disconnect, uncertainty and shutdown retire old dispatch and abort its wrapper. Manual control does not require a recording or create an activity row.

Cleanup admission closes targets immediately and reuses its revision for repeated Stop/Pause while that cleanup is pending. Only a matching acknowledged cleanup with no remaining cleanup procedure clears the latch, and clearing it does not arm targets. A stale acknowledgement cannot reopen a newer cleanup. A Stop with no acquired ownership or pending acquisition is a no-op, not proof of physical trainer stop. An ambiguous active target write can retire the writer before the Stop is accepted; the request may return Unavailable or an accepted snapshot followed by uncertainty. Neither path reports an unconfirmed Stop as acknowledged. A rejected cleanup remains closed to targets until a successful retry or fresh connection.

Primary disconnect/switch cancellation uses the same admission lock before waiting for transport, preventing a new intent from overtaking cancellation. Any failed actor send revokes and marks input overflow without recursively locking the owner. Eight actor-to-writer tests cover actual command bytes and acknowledgement/rejection, coalescing while GATT and FTMS are pending, continuing live HR, pending-write Stop uncertainty, admission-order races, repeated cleanup, generation replacement, immediate disconnect and full-mailbox lock safety. A fence test covers cleanup latching and stale completion.

Before exposing actuation through Tauri, finish automatic Stop coordination for recording Pause/Finish/close/restore, retain status/indication-order coverage including late matching cleanup Status, add the control simulator and UI error/state handling, and complete physical subscription/control acceptance. No D100 write was performed by these tests.

## Recording-triggered cleanup Stop

Recording Pause and Finish stamp an explicit Stop intent under the same admission lock as manual commands. The actor submits it through the existing core/worker path before launching slower persistence work. Stop admission does not revoke a cleanup already in flight. Its generation/revision cannot be refreshed to control a newer trainer. A read-only/unowned/disconnected controller with no pending procedure needs no write, and a previously acknowledged Stop with no intervening command does not need a duplicate Stop. No ownership is acquired by recording lifecycle actions.

Capture pause/finalization and trainer confirmation remain independent facts. Pause can return paused and Finish can return completed while GATT/FTMS cleanup is still pending; neither reply confirms physical trainer stop. Timer Resume does not rearm trainer control. Explicit target commands stay blocked during cleanup and while capture finalization is unsaved. Stop failure or uncertainty does not stop the database writer from preserving accepted activity data.

Restore requests cleanup Stop through the existing owner and waits without blocking live input. It retains its original connection generation, fence revision and request time. Replacement requires no queued/pending procedure and no unconfirmed Stop obligation; both the GATT write and FTMS response must succeed. A read-only controller with no cleanup obligation requires no write. Rejection, cancellation, sleep, exit, changed readiness or the bounded cleanup deadline preserves existing data before replacement admission. Readiness is retired before submitting replacement to the existing database writer. Once admitted, the atomic restore and retained pre-restore copy remain authoritative even if its requester leaves. This confirms protocol cleanup, not physical resistance release; hardware acceptance remains open.

Five real-actor/synthetic-I/O tests verify Pause-triggered Stop, Resume without rearm, saving while GATT is blocked, Stop progress while SQLite is blocked, no writes for a read-only recording, and data retention until restore's control prerequisite is met. In particular, saved recording data must not be mislabeled unsaved if only trainer-stop confirmation fails. The app-close path still needs to await/classify that result before actuation is exposed through Tauri. No physical trainer control was exercised.


## Shared control target modes

Rechecked FTMS 1.0.1 section 4.16.2.18 in the In-App Browser on 2026-10-17. Direct inclination uses opcode 0x03 with signed tenths of a percent. Indoor-bike simulation uses opcode 0x11 and the six-byte parameter layout above. These are separate advertised capabilities and cannot authorize one another.

The core stores one requested Target and one acknowledged Target. Existing power snapshot fields are derived projections, so switching to inclination/simulation cannot retain a falsely confirmed ERG setting. A rejected transition preserves the prior acknowledged target. All target modes reuse the same one-pending/latest-queued procedure, generation, ownership, timeout and Stop rules.

The native adapter supplies simulation limits from each trainer's current capabilities as described above. Before leaving an active manual or workout ERG target, request Stop and wait for confirmation. Start requires the displayed and acknowledged targets to match. The native command owner checks the target again before admitting Start.

## Cleanup callback ordering, synthetic acceptance

The actor/writer test covers all six permutations of Status, native GATT completion and FTMS indication for both Stop and Pause. Matching Status while cleanup is pending neither acknowledges the procedure nor retires its writer. Cleanup remains pending until both acknowledgements arrive. A matching-looking Status after completed cleanup has no protocol correlation identifier. It releases ownership and clears queued targets, but retains the subscribed connection because no command response remains outstanding. A new explicit Acquire is required before another target.

No grace period or inferred correlation is used. A late Status cannot acknowledge cleanup or replay a target. Same-connection reacquisition is covered by native actor tests; real D100 cleanup and recovery remain physical acceptance work.

## Resistance intent foundation

The command and target unions store resistance in tenths of a level. Opcode 0x04 takes one unsigned octet. Native readiness supplies the usable resistance grid decoded from 2AD6 when the device advertises resistance control. Hardware qualification is recorded separately for each trainer and firmware.

Resistance uses the same ownership, original deadline, latest-target queue, requested/acknowledged distinction, rejection and Stop rules as other modes. The native typed command and generated DTO expose the intent through the existing command endpoint. Core tests verify bytes, absent/invalid limits, feature gating, range endpoints/increments, rejected transitions and Stop superseding queued modes. The existing native simulator runtime test verifies accepted/rejected targets and transitions from resistance to inclination/simulation without creating an activity. The settings UI now renders Rust-projected level limits or the actual unavailability reason. Physical resistance acceptance remains device-specific.

## Verified acquisition-only device profile, 2026-10-21

The D100 startup exception is applied in the native adapter. The [D100 hardware record](../hardware/d100.md#acquisition-reset-notifications-2026-10-21) documents a narrow native exception for the independently identified firmware's Reset burst during explicit Request Control and after its success before any other command/target. The native callback checks the current live writer, pending or confirmed acquisition and empty target state under the existing owner lock. Consumed startup statuses never grant ownership or acknowledge a command. Every other Reset follows normal immediate revocation and ordered core handling. Simulator and unknown-device paths explicitly retain standard handling.

## Same-connection control recovery, 2026-10-21

A valid Reset, ControlLost, safety-stop, or unsolicited Stop/Pause with no outstanding procedure releases ownership to Unowned. A fully acknowledged ControlNotPermitted response does the same. Capabilities and the subscribed native writer remain available, while queued and confirmed targets are cleared. Recording continues in the same activity. The FTMS Acquire procedure still needs both GATT completion and a successful Control Point indication. The owner subsequently requested automatic desktop acquisition, as described below. No target is replayed. A conclusive control rejection releases the cleanup admission barrier so Acquire can be requested again. The core retains `stop_required` until a real Stop acknowledgement.

The native callback revokes old intent permits and queues a settled Status while holding the intent-admission lock. Commands admitted before that Status lose their permits. Commands admitted afterward follow it in the recording actor and require ownership again. Dispatch does not start queued work under a revoked revision. Simulator forwarding follows the same contract without duplicating the queued Status.

A Status during an outstanding non-cleanup procedure, a timeout, ambiguous native write, malformed response, disconnect, or lifecycle interruption still invalidates readiness. FTMS responses have no transaction identifier, so a pending response cannot safely be assigned to a new procedure on an uncertain link. These failures retain the existing fresh-transport requirement. This change does not claim that a real broken Bluetooth link can recover without reconnection.

Regression tests first reproduced the core lockout and native writer retirement. They now cover settled status variants, conclusive control rejection, reacquisition and a new target in the same recording and generation, stale-permit rejection, and all six cleanup callback orders. The D100 acquisition Reset profile remains limited to its verified identity and firmware. Subsequent physical same-connection recovery and automatic-ownership runs are recorded in the [Stage 2 acceptance matrix](../stage-2-acceptance.md).

Final local verification passed 494 workspace tests, including 270 native library tests and 51 desktop runtime tests. Workspace all-target Clippy, formatting, core isolation, and the packaged debug build are checked separately from physical D100 acceptance.

## Vendor-neutral control boundary

The shared FTMS control and recovery path uses advertised features, supported ranges, subscription readiness, and protocol acknowledgements. It does not require a manufacturer, model, firmware, display name, or brand allowlist. Recovery retains each trainer's own advertised limits rather than replacing them with D100 limits. The recovery regression covers different power ranges and increments and verifies that out-of-range targets remain rejected after reacquisition.

Device-specific compatibility remains confined to the native compatibility adapter and requires evidence for the exact identity and firmware. The D100 startup Reset exception and telemetry layout are such exceptions. They do not enable generic recovery, grant ownership, or change standard handling for other trainers. A generic trainer does not need a compatibility entry.

Current control support targets BLE FTMS. Other brands can use that same adapter when their devices expose the required FTMS services and capabilities. Proprietary BLE protocols and ANT+ FE-C need separate adapters. No physical compatibility claim for an untested brand follows from synthetic protocol tests.

## Default desktop ownership, 2026-10-21

The owner requested automatic trainer control instead of entering or leaving a control mode. The existing runtime loop requests Acquire when the FTMS connection is ready, Unowned, has no queued or outstanding procedure, and cleanup admission has finished. This covers a new connection and settled ownership release on the same connection. Confirmed ownership unlocks target controls without a separate user action. The normal acquisition buttons are removed from the owned trainer card and workout preparation.

A rejected, ATT-rejected, or unsubmitted Acquire is not retried automatically. The trainer card offers Retry while unowned. Disconnected or uncertain control cannot auto-acquire. The recording owner still validates generation, lifecycle, exit, storage, and dispatch fences. This policy uses no brand or model checks.

Automatic acquisition sends neither a target nor Start. Stop, recording pause, sleep, and workout pause retain their existing cleanup and explicit-resume behavior. Cleared target queues remain cleared after acquisition. The existing core Stop obligation is preserved, including its conservative treatment of acquisition.

Runtime integration tests exercise automatic initial ownership, an explicit target, Stop followed by settled Reset and automatic same-generation reacquisition without a target, and a fresh connection without target replay. Physical and external receiver acceptance remain separate.

## Stop/Pause status during ownership acquisition

The 2026-10-21 physical follow-up exposed a late Stopped notification arriving while automatic Acquire was pending, after the previous Stop had already acknowledged. The immediate native callback retired the writer, and the core classified the acquisition as interrupted. The subsequent user Stop action was not the cause.

The shared `status_fault` policy now treats Stopped or Paused during Acquire as motion-state information. Request Control changes ownership and never starts motion or restores a target. These statuses neither grant ownership nor complete Acquire. Its original GATT result, Control Point indication, generation, and deadline still apply. Repeated notifications and either GATT/indication order are covered by the core regression; the native regression verifies the same policy preserves the live writer and dispatch revision before the real acknowledgement.

Reset, SafetyStop and ControlLost still invalidate a pending Acquire. Stop/Pause during pending actuation still revoke that actuation. Settled unsolicited Stop/Pause retain the existing release policy. No device identity check or notification delay was added.
