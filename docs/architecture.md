# Architecture

The desktop app implements BLE telemetry, local recording, workout execution, and optional Strava uploads. See the [roadmap](roadmap.md) for stage status and acceptance limits.

## Boundaries and ownership

| Boundary | Owns | Must not own |
| --- | --- | --- |
| `training-core::domain` | Units, samples, device capabilities, sessions, workouts, athlete parameters | UI, OS handles, SQL, vendor schemas |
| `training-core::protocols` | BLE measurement decoding, feature/range decoding, command encoding, procedure state | Discovery, connection, permissions, native subscriptions |
| Core session/workout/metrics modules | Source selection, state transitions, interval execution, calculations | Wall-clock reads, async runtime, JS timers, disk/network |
| Desktop/native host | BLE transport, scheduling, persistence, command dispatch, credential store, lifecycle, FIT/ZWO workout import and export, FIT/TCX activity export | Duplicate parser/workout/planning logic |
| React UI | Presentation, navigation, drafts, explicit user intents | Hardware writes, authoritative session clock, training calculations |
| Optional integrations | OAuth, webhooks, vendor DTOs, mapping, retries and permission policy | Vendor IDs or schemas inside canonical core objects |
| Optional intelligence explanation | Formats approved structured conclusions | Independent ERG/control authority or hidden plan mutations |

One `training-core` crate initially. Keep OS/platform and storage dependencies in the host. A Rust core may allocate/use `std`; `no_std` is not a requirement. Keep protocol parsers synchronous and deterministic. Do not invent an all-purpose plugin bus, generic repository framework, or cross-platform async abstraction before it is needed.

## Glossary

| Term | Meaning |
| --- | --- |
| Ride | Rider-facing name for the cycling effort, including when shown in history. Use the following terms for runtime and storage details. |
| Activity | The persistent record keyed by activity ID. The writer reserves it during recording and updates its checkpoints and final state. |
| Recording | The lifecycle that tracks an activity ID, elapsed and active time, and transitions such as pause and finish. See [`Recording`](../crates/training-core/src/recording.rs). |
| Session | The live host state behind the snapshot channel. The core [`Session`](../crates/training-core/src/session.rs) tracks the primary trainer connection and power telemetry within that host state. |
| Capture | The [`Capture`](../crates/training-core/src/capture.rs) owned by the recording actor. It combines the recording lifecycle with source selection and buffers samples and events until the writer acknowledges them. |
| Device connection generation | `SensorHub` assigns a counter per device. Telemetry and source inputs carry that counter so stale notifications or disconnects from a prior connection cannot affect the current stream. |
| Primary trainer generation | The core session advances its own counter on a primary connection attempt. The native host also passes it to the FTMS control writer and procedure state, which use it to reject stale commands, write results, and indications. |
| Strava link generation | The service assigns a fresh value when it saves a confirmed connection. It checks that value before applying asynchronous token updates or clearing a link, so results from an older connection cannot affect a replacement. |
| Dispatch revision | The [`DispatchFence`](../apps/desktop/src-tauri/src/control_dispatch.rs) stamps accepted intents before queueing or preparation. Revocation advances the revision and invalidates earlier intents and permits, including during sleep or cleanup. |
| Saved revision | An immutable version of an authored workout or athlete settings. Workout revisions use the workout document ID. Athlete settings use a revision ID and effective time. |
| Fence | The native dispatch gate. It checks the permit on each poll of the BLE write future. Revocation before the first poll prevents submission. After a poll, submission can be ambiguous. |
| Permit | The recording/control owner grants a token tied to the current dispatch revision after checking intent and control readiness. A cleanup permit only allows Stop or Pause. |
| Actor task | The [recording actor](../apps/desktop/src-tauri/src/recording_service.rs) runs as one Tokio task that owns capture, workout state, and pending operations. |
| In-flight task | A spawned operation tracked by a join handle, such as a sample commit, restore, wheel setting read, or BLE write. The owner checks completion and applies the result. The SQLite writer runs on its own thread. |

## Data and control paths

```mermaid
flowchart TD
  B[OS BLE adapter] -->|characteristic bytes + native timestamp| H[Native host]
  H -->|transport events + explicit clock| P[Core protocol + session reducer]
  P -->|normalized samples and state| H
  H --> S[Local SQLite store]
  H -->|typed snapshots and lifecycle events| U[React]
  U -->|validated user intent| H
  H -->|domain command| W[Core workout and control logic]
  W -->|typed BLE write effect| H
  H -->|write + subscribe| B
  B -->|procedure response / disconnect| H
  W -->|resolved target and explanation| H
```

### Telemetry

1. Host scans for known service capabilities, connects a selected peripheral and discovers services/characteristics. Advertised names are display hints, not identity or protocol selection rules.
2. Host enables the required notification/indication subscriptions and passes characteristic identity, bytes, connection generation and monotonic receive time to core.
3. Parser returns a typed protocol measurement or a structured parse error. Stateful core code handles counters, source precedence, freshness and accumulated metrics.
4. Host records accepted source events and canonical samples according to the recording policy. UI receives an aggregate snapshot at a bounded rate; device ingest/storage are not paced by UI rendering.
5. Disconnect/permission loss invalidates the relevant stream generation. A value becomes missing/stale rather than being silently replayed as live.

### Commands and effects

1. UI submits intent such as start session, pause workout, choose power source, or set ERG target. Host validates DTO shape, authorization/capability and session identity.
2. Core computes the next state and typed effects. Each controllable device has one procedure in flight, an operation ID, expected response and deadline.
3. Host performs the BLE operation and reports transport completion; only a matching FTMS procedure response updates acknowledged trainer state. Requested, acknowledged and measured values stay distinct.
4. Timeout/rejection/ownership loss is visible. Late responses from an earlier connection cannot affect the current one. Retry rules depend on the procedure, never a generic blind retry.
5. Pause/stop/user override cancels queued target updates and requests the validated device-specific safe transition. If communication is lost, the app cannot guarantee trainer resistance changed. Show that condition and preserve the activity. The desktop requests ownership automatically on an initial, settled FTMS connection. After link loss, telemetry resumes and the rider confirms before the ownership handshake. Outside a ride or workout, a new connection can send one configured starting ERG target after ownership is confirmed. Reacquiring control during a ride leaves targets unset. Starting the trainer remains an explicit action, and uncertain transport still requires recovery before further control.

In structured workouts, ERG commands use power targets. Heart rate and cadence can guide the rider.

## Native session runtime

The host owns one session instance and serializes its state-changing events. Runtime threads/tasks are an implementation detail outside core. Time enters as elapsed monotonic durations; UTC timestamps annotate recording and export. Sample timing, pause accounting and transitions are reproducible with an injected clock.

Record discontinuities at suspend/resume, clock jump, disconnect and process recovery. Do not compress a long offline gap into normal samples. Desktop idle-system-sleep prevention is user-visible, stays active while the app is open, and is released on exit. Intentional system sleep pauses the existing recording; lid closure/system termination cannot be defeated. Mobile callbacks and background privileges are separate native responsibilities.

Use bounded queues. UI snapshots may coalesce; accepted recording samples, control responses and lifecycle events may not be silently dropped. Overflow creates a data-quality marker and diagnostic; control work must stay responsive even if a chart consumer is slow. Start with simple bounded channels, not a streaming platform.

## Device abstraction

Transport adapter operations: scan/stop, connect/disconnect, discover, read, subscribe/unsubscribe, write. Events: adapter/permission state, peripheral discovery, connection state, characteristic payload, write outcome. They are conceptual contracts, not a committed Rust trait hierarchy.

Generic core identity is an app-generated device/source ID. Desktop BLE uses `ble-` plus the first 16 hex characters of SHA-256 over a local installation salt followed by the platform peripheral identifier. The identifier remains inside the BLE adapter. Native handles remain opaque and session-scoped. Platform identifiers differ and may rotate, which changes the generated device ID. Characteristics are identified using UUID plus instance context when needed.

Capability model distinguishes measurement availability, control support, supported target range, subscription properties, protocol/service version, and observed reliability. Optional quirks belong in narrow protocol-adapter rules with regression fixtures, never brand-named branches in workout code.

Per-metric preference is ordered and freshness-aware. On failure use the next eligible source; show/log transitions. Recovery uses a documented stability window to avoid flapping. Do not synthesize missing cadence/HR from power. Do not average independent power streams or count duplicated services as two recordings.

Optional Stage 2 remotes (including Zwift Click V2) are input adapters: host-owned connection lifecycle and separately testable protocol parsing produce generic button events. Map those events to the same validated user intents as the UI, with mode/ownership/range checks and existing serialized control procedures. No second remote-specific workout/control engine. Compatibility, firmware behavior and code provenance gate support; an optional Zwift/bridge dependency never becomes a requirement for basic training.

## Frontend and bindings

The desktop host uses `btleplug` for BLE, Tauri invoke commands for requests, and a Tauri channel for session snapshots. See the [tooling decision](decisions/007-stage-0-tooling.md).

The host uses Serde and `ts-rs` for IPC types. The frontend commits the generated declarations, and CI checks for drift. The desktop client maps commands to native calls. Encode large integers safely for JavaScript.

The iOS and Android apps share the React frontend, Rust core, Tauri commands and SQLite storage with desktop. Both use the existing Rust Bluetooth transport. On iOS, btleplug uses CoreBluetooth. On Android, the activity requests Bluetooth permissions and initializes btleplug’s JNI bridge.

Native callbacks must outlive JS reloads safely and stop on disposal. No heavyweight synchronous native work on the UI thread.

Share domain contracts and appropriate presentation state; Rust remains authoritative for training behavior. Do not create both Rust and TS validators for the same complex workout semantics. UI field checks improve interaction; core is the final validator.

See [desktop appearance](appearance.md) for theme behavior.

## Implementation and review patterns

Owner-approved on 2026-10-06, before implementation. These rules apply to desktop, mobile and future consumers:

- **One authoritative implementation per domain rule.** Put training/protocol calculations, validation and state transitions in Rust wherever practical; reuse them through bindings. Do not rebuild the same behavior in React or individual screens.
- **Separate responsibilities.** Keep domain logic independent of Bluetooth I/O, persistence, vendor integrations and presentation. Platform-specific access belongs in its adapter; start with modules in the existing boundaries rather than speculative packages.
- **One owner per state.** Core/native session state is authoritative. Frontends consume snapshots and derive display values; local draft/navigation state belongs to the frontend. Avoid independently maintained copies of the same business state.
- **Frontend composition.** React custom hooks are the equivalent of composables: use them for binding subscriptions, lifecycle and reusable presentation state. Keep components focused on rendering and user interaction. Put reusable pure presentation/formatting functions in focused helper modules, with names that describe their purpose.
- **Focused files and functions.** Keep files short through clear responsibilities, without rigid line limits. Extract when there is a distinct responsibility or actual reuse; avoid tiny wrapper functions, catch-all helper files and unnecessary indirection.
- **Reuse equivalent behavior.** Check existing functions/modules before adding code. Share semantically identical logic and generate crossing-boundary types from the canonical contract; avoid handwritten duplicate models. Desktop/mobile UI composition may differ where their interaction needs differ.
- **Review every change for redundancy.** Check duplicate logic, duplicate state, repeated definitions, growing mixed responsibilities and unnecessary abstractions. Address duplication within the requested scope; preserve unrelated work and avoid incidental renaming/moving/refactoring.

## Persistence and portability

The desktop host uses bundled SQLite through `rusqlite`. One writer thread applies migrations, commits sample batches, and updates activity checkpoints. See the [storage decision](decisions/008-local-activity-storage.md) and [data model](data-model.md).

The [recording policy](stage-1-recording-policy.md) defines aggregation, distance continuity, storage acknowledgments, failure and close behavior, and restore safety.

An interrupted session recovers as interrupted with the last durable checkpoint. Never restart trainer control automatically on process launch. Finalization and export must be idempotent. Failed storage is visible during recording. FIT is derived from saved canonical data, never the live recording database.

Use an online SQLite backup/snapshot path; copying a live WAL database file alone is unsafe. Provide export/delete and restore verification. Encryption-at-rest is a separate threat-model decision; do not promise it by virtue of using SQLite.

## Formats and workouts

Internal activity/workout types stay independent of FIT messages and ZWO XML. Select legally distributable implementations before coding. Import yields validated domain objects and conversion diagnostics. Export is atomic and reports unsupported/lossy conversions before writing. Imported documents have size/nesting/step limits; disable XML external entities and network loading.

Workout structure uses finite ordered steps and bounded repeat groups; a step has an end condition, primary intensity target and optional cadence/advisory constraints. Ramp endpoints belong to a target trajectory. Recovery is an intensity annotation, not an ambiguous separate duration/target. Start with a documented supported subset and refuse unsupported repeat-until/conditional constructs. Detailed proposal in [data model](data-model.md).

## Errors, diagnostics and security

Use stable structured error categories: permission/adapter, transport, malformed protocol, unsupported capability, control rejection/timeout, invalid workout, storage, format conversion and integration. Include operation context and a safe recoverability hint. Errors become UI state/actions, not panics or raw native strings. Contain panics at native/FFI boundaries and report failure without claiming the session remained healthy.

Structured bounded local logs include session/operation IDs, state transitions and quality counts. Exclude raw personal samples, device addresses and tokens by default. An opt-in support bundle previews/redacts contents. No silent telemetry, no remotely hosted UI with BLE/file access. [Tauri capabilities](https://v2.tauri.app/security/capabilities/) must restrict the exact command/plugin surface.

## Test strategy

Pure parsers/reducers with synthetic fixtures, property/fuzz tests for untrusted bytes/imports, fake monotonic clocks, scripted fake transports, SQLite crash/migration checks and binding contract tests. An in-process simulator is sufficient initially; real GATT peripheral emulation is a separate tool only if necessary. Validate a packaged macOS app on D100, then native Windows/Linux and real iOS/Android. Compilation and mocks never prove device/store support. See [testing](testing.md).
