# Repository structure

## Current layout

| Path | Purpose |
| --- | --- |
| `apps/desktop/` | React and TypeScript UI, generated IPC bindings, and the native Tauri host |
| `crates/training-core/` | Independent Rust training logic and protocol decoding |
| `services/strava/` | Strava integration service and offline contract tests |
| `scripts/` | Repository checks and hardware diagnostics |

Commit references in the hardware, stage acceptance, Stage 0 follow-up and Windows QA records point to private pre-release history outside this repository.

## Desktop frontend

| Under `apps/desktop/src/` | Purpose |
| --- | --- |
| `main.tsx`, `styles.css` | Application entry point and global styles |
| `bindings.ts`, `generated/` | Tauri command client and generated IPC types |
| `pages/` | Top-level screens and settings layout |
| `components/base/` | Shared UI primitives and the app update toast |
| `components/settings/` | Settings panels |
| `components/training/` | Live ride metrics, controls, and workout progress |
| `components/workouts/` | Workout library, editor, details, and preparation |
| `components/activities/` | Activity history, charts, comparisons, and export |
| `components/remote/` | Remote-control UI |
| `hooks/` | React hooks for lifecycle and state |
| `lib/` | Non-React helpers, preferences, and state updates |

## Code map — follow one ride

The desktop binary starts in [`main.rs`](../apps/desktop/src-tauri/src/main.rs), which calls [`training_desktop::run`](../apps/desktop/src-tauri/src/lib.rs). This function creates the session runtime and registers the Tauri commands. The library owns the BLE, runtime, sensor, simulator, and DTO modules and exposes storage, the recording service, FIT export, and control dispatch.

1. [`ble.rs`](../apps/desktop/src-tauri/src/ble.rs) wraps notification bytes, device identity, generation, and receipt time in a `TransportEvent`.
   [`SessionState::ingest`](../apps/desktop/src-tauri/src/runtime.rs) checks the device and generation before decoding telemetry.
2. The primary trainer's core session assembles records with [`ftms.rs`](../crates/training-core/src/ftms.rs).
   The native [sensor hub](../apps/desktop/src-tauri/src/sensors.rs) decodes other supported sensor notifications with core parsers.
3. The runtime sends decoded measurements to the [recording actor](../apps/desktop/src-tauri/src/recording_service.rs) as `SourceInput`.
   The actor owns [`Capture`](../crates/training-core/src/capture.rs), which uses [`sources.rs`](../crates/training-core/src/sources.rs) for source selection and buffers canonical samples and events.
4. The actor submits batches to the [`ActivityStore` writer](../apps/desktop/src-tauri/src/storage.rs).
   The writer commits sample and event batches and activity checkpoints in [`storage/recording.rs`](../apps/desktop/src-tauri/src/storage/recording.rs).
5. In parallel, the runtime sends live snapshots with recording status over a Tauri channel.
   [`useTrainingSession.ts`](../apps/desktop/src/hooks/useTrainingSession.ts) receives them.
   [`TrainingScreen.tsx`](../apps/desktop/src/pages/TrainingScreen.tsx) passes the live recording metrics to [`LiveMetrics`](../apps/desktop/src/components/training/LiveMetrics.tsx).
6. The [Finish command](../apps/desktop/src-tauri/src/runtime/recording.rs) waits for the recording actor's save result.
   The [history reader](../apps/desktop/src-tauri/src/storage/history.rs) loads saved activity data for [`fit_export.rs`](../apps/desktop/src-tauri/src/fit_export.rs) to encode.
7. With automatic uploads enabled, [`runtime/strava.rs`](../apps/desktop/src-tauri/src/runtime/strava.rs) queues the completed activity ID.
   Its worker exports that activity through the same FIT path and sends the file to the [Strava service](../services/strava/service.mjs).
   The service uploads the file to Strava.

## Evolution triggers

| Addition | When justified | Dependency rule |
| --- | --- | --- |
| Core `workout`, `metrics`, `formats`, `training` modules | First feature in the relevant stage | No fake empty module tree before use |
| `activity-store` crate | Stage 4 needs the same Rust SQLite implementation, or separate consumers/testing make extraction useful | Depends on core; core does not depend on it |
| `device-protocols`, `workout-engine`, `training-metrics`, format crates | Independent release/user, incompatible dependencies, measured compile cost, or a clearly useful separate API | ADR and small behavior-preserving extraction; not mandatory by date |
| Tauri mobile targets | After the owner authorizes Stage 4 implementation | Same React frontend, Rust core, and Tauri commands, with platform BLE adapters |
| `packages/core-bindings` | Desktop/mobile share a stable TS-facing contract | Generated/domain DTOs + narrow adapter interface; no duplicate training logic |
| Shared frontend logic | Two concrete consumers demonstrate equivalent behavior | Domain-independent UI state, clients and validation where practical |
| `packages/ui` | Actually shared design tokens/components with compatible platform semantics | Avoid a universal training screen abstraction |
| `apps/web` | Explicit web product scope | Next.js candidate; no promise of browser BLE or native parity |
| `research` | Approved Stage 8 experiment needs Python | Optional tools; never a shipped client dependency |

`training-core` should be testable as a library without a Tauri build, Bluetooth hardware, filesystem access or network. A future standalone release requires public API, documentation, license/provenance and portability gates, not an immediate repository split.

## Branding

Use one product/distribution configuration when the app exists for display name, assets, bundle identifiers and release names. Core/domain technical names remain generic. Bundle/store identifiers can become permanent after distribution; changing a display name must not imply changing app identity or losing local data. No fabricated bundle namespace is reserved now.
