# Stage 0 technical selection

Date: 2026-10-06. Status: **implementation candidates selected; build, contract and hardware validation pending**. The original research step did not authorize implementation; the owner subsequently approved Stage 0, on 2026-10-06. The accepted Rust/Tauri/React stack and Stage 0 scope remain unchanged.

## Selected tools and boundaries

| Concern | Selection | Responsibility |
| --- | --- | --- |
| Training/protocol logic | One Rust `training-core` library with modules | Pure FTMS parsing, record assembly, freshness and session transitions; explicit events/time |
| Desktop host | Tauri 2 | Owns OS access, native lifecycle, scheduling and IPC; depends on core |
| Desktop BLE | `btleplug`, directly inside the desktop host | Discover/connect/read/subscribe/disconnect; convert native events into generic core inputs |
| Host scheduling | Tauri's existing Tokio runtime, with bounded Tokio channels/timers where needed | One serialized owner of session mutations; no runtime or task handles inside core |
| Request/response | Tauri `invoke` commands | Narrow user intents and subscription lifecycle, structured results/errors |
| Live UI stream | Tauri `Channel<SessionSnapshotDto>` | One ordered snapshot stream per active UI subscription; host controls rate and disposal |
| Transport types | Rust DTOs with Serde + `ts-rs` | Rust defines the wire shape once; generated TypeScript declarations live inside the desktop app |
| Frontend | React + TypeScript + Vite | Rendering, interaction and presentation state; custom hooks for native subscription lifecycle |
| Frontend styling | Plain CSS with semantic theme tokens | One component tree; Performance visual direction initially; three-theme settings in Stage 1 |
| JS tooling | Node 24 LTS + pnpm 11 | One frontend package and lockfile; no JS monorepo framework yet |
| Diagnostics | Host `tracing` events and structured error codes | Bounded/redacted local diagnostics; core returns errors and quality information |
| Simulator | In-process scripted transport input + injected clock | Exercise the same parser/reducer boundary as hardware; no GATT peripheral emulator initially |

There is no database, FIT implementation, web/mobile app, cloud/backend, global frontend state library, router or shared UI package in Stage 0. React state/hooks suffice for the single training view. Add a dependency only when an actual responsibility requires it.

## BLE choice and alternatives

Choose **`btleplug` 0.13.4 as the first desktop candidate**. Its native backends cover macOS CoreBluetooth, Windows and Linux BlueZ. Use service/capability discovery, not a trainer-name match. Keep `btleplug` types, native peripheral identifiers and errors within the host; the core receives characteristic context, bytes, connection generation and monotonic receive time. Use a small host adapter module rather than a universal transport/plugin framework. The published 0.13.4 manifest, changelog and license were inspected through the [official crate distribution](https://crates.io/api/v1/crates/btleplug/0.13.4/download).

| Alternative | Benefit | Reason to defer |
| --- | --- | --- |
| `bluest` 0.6.9 | Another thin Rust BLE abstraction with desktop support | Retain as fallback if a reproducible `btleplug` blocker appears; parallel production implementations would add maintenance without evidence |
| Direct Swift/CoreBluetooth adapter | Full access to native macOS lifecycle behavior | Requires a separate desktop bridge and platform implementation; use only if a required behavior cannot be delivered through the selected library |
| Third-party Tauri BLE plugin | Ready-made frontend BLE calls | Our Rust host must own sessions and transport events; a JS hardware surface adds an unnecessary boundary for this PoC |

Upstream support tables are evidence of intended backends, not proof of D100 reliability or identical behavior on every OS. The [btleplug documentation](https://github.com/deviceplug/btleplug) includes platform permission/build notes; the [Bluest documentation](https://github.com/alexmoon/bluest) describes its alternative API and runtime constraints. Mobile adapter/binding selection stays in Stage 4; choosing desktop `btleplug` does not commit React Native to the same transport implementation.

**2026-11-23 update.** The owner selected Tauri 2 mobile. See the [current mobile BLE plan](architecture.md#frontend-and-bindings).

The selected release's changelog records recent CoreBluetooth discovery/late-callback fixes and Windows reconnect/scanning fixes. These justify testing the current patch rather than assuming older examples are reliable. Still set host operation deadlines and invalidate connection generations; a timeout result alone is not proof that an OS operation was cancelled.

Validate a packaged macOS `.app` with its Bluetooth usage description, not only a terminal/dev process. Observe denied permission and adapter-off behavior, discover FTMS service `1826`, read Feature `2ACC`, subscribe to Indoor Bike Data `2AD2`, then disconnect and reconnect. CCCD subscription configuration is allowed; Stage 0 issues no FTMS Control Point commands. No fixed MAC-address identity assumption. Windows/Linux require their own native build prerequisites and later hardware checks; Linux scan results need application-side filtering where OS discovery filters are shared.

## IPC and type generation

Use native Tauri commands for requests and a channel for normalized live snapshots. Channels provide ordered streaming delivery; the host must still limit/coalesce snapshot production and handle send failures. They do not automatically make ingest, queues or frontend lifetime safe. Maintain a subscription identity separately from the device connection generation, send current state on subscription, and dispose the old subscriber on unmount/reload/replacement. A disposed UI must not retain its snapshot producer or terminate the native session. See [Tauri channels](https://v2.tauri.app/develop/calling-frontend/#channels) and [runtime](https://docs.rs/tauri/latest/tauri/async_runtime/).

Select **`ts-rs` 12.0.1 with `serde-compat`** for wire DTO declarations. Keep DTO definitions, Serde derives and export support in the host boundary; `training-core` does not depend on Tauri or a TypeScript generator. A DTO is a transport projection, not a second implementation of a core rule. Reuse core values where suitable and perform projection in one place. Commit generated declarations under the desktop app and regenerate deterministically for a drift check. Do not hand-maintain equivalent TS interfaces. See [ts-rs documentation](https://docs.rs/ts-rs/12.0.1/ts_rs/) and its [published manifest](https://crates.io/api/v1/crates/ts-rs/12.0.1/download).

`ts-rs` generates types, **not command wrappers, runtime validators or guarantees about serialization**. A single desktop bindings module owns the few command names, argument mapping, channel setup and Promise rejection handling. React components do not call raw `invoke` independently. This is one purposeful boundary, not a new helper for every trivial operation. An `invoke<T>` annotation alone cannot prove the Rust handler returns `T`.

Use explicitly tagged DTO variants, unit-specific field names, `null` for absent metrics and separate freshness/connection state. Keep IDs and potentially large counters as decimal/opaque strings where appropriate; bounded numeric durations/measurements must stay within JS safe ranges. `ts-rs`'s large-integer type override does not change Serde's actual wire representation, and JSON numbers do not become JavaScript `bigint` automatically. Prove serialization/generation agreement with representative null, zero, negative power, error, tagged-enum and large-counter fixtures. Never suppress unsupported Serde-attribute warnings to make the drift check pass.

**Alternative considered: Tauri Specta.** It can generate typed commands/events as well as DTOs. Registry metadata currently lists `tauri-specta` 2.0.0-rc.25 / Specta 2.0.0-rc.25 for the Tauri 2 integration, while stable `tauri-specta` 1.0.2 targets Tauri 1. For the small Stage 0 command surface, choose stable DTO generation plus focused boundary tests over a prerelease integration. The trade-off is that command names/argument binding still need tests. Revisit if the command surface grows enough to justify full call generation; do not build a competing home-grown generator. See [upstream compatibility table](https://github.com/specta-rs/tauri-specta) and [registry versions](https://crates.io/api/v1/crates/tauri-specta).

## Version baseline and reproducibility

These are **researched starting versions, not a compiled dependency set**. At implementation start, recheck releases/security notices, install only approved prerequisites, resolve dependencies together, and commit the actual lockfiles. A build or peer-dependency failure requires an evidence-based adjustment within the accepted stack; a major architecture change still needs owner approval.

| Tool/dependency | Starting version | Evidence / note |
| --- | --- | --- |
| Rust stable | 1.99.0 | Official stable channel dated 2026-10-01; pin via `rust-toolchain.toml`, with rustfmt/clippy |
| Node LTS | 24.21.0 | Official Node release index; current local 24.14.1 is older |
| pnpm | 11.19.0 | Already installed; registry requires Node >=22.13; no need to migrate to pnpm 12 for this task |
| Tauri Rust crate / JS API / JS CLI | 2.12.1 | Use the stable 2.x family together; do not select the published Tauri 3 alpha |
| `btleplug` | 0.13.4 | Published 2026-10-03; edition 2024, no declared MSRV in the inspected manifest |
| `ts-rs` | 12.0.1 | Stable; manifest declares Rust 1.78 while rendered README states 1.88; use selected current Rust and prove the build, not either as a project MSRV |
| Tokio | 1.53.2 candidate resolution | Use Tauri's runtime; minimal required features, no second application runtime |
| Serde | 1.0.229 | Host wire serialization with derives; companion JSON dependency resolved/locked as needed |
| `tracing` | 0.1.44 | Host instrumentation; add one local subscriber/sink when diagnostics are implemented |
| React / React DOM | 19.3.0 | Matching versions |
| Vite / React plugin | 8.3.3 / `@vitejs/plugin-react` 6.1.2 | Plugin declares Vite ^8; selected Node satisfies both Node engine ranges |
| TypeScript | 7.0.2 | Stable registry release; Vite transformation is not a substitute for separate TS type checking |

Primary version sources read on 2026-10-06: [Rust stable manifest](https://static.rust-lang.org/dist/channel-rust-stable.toml), [Node release index](https://nodejs.org/dist/index.json), [Node LTS policy](https://nodejs.org/en/about/previous-releases), official [crates.io metadata](https://crates.io/api/v1/crates/btleplug) for each Rust package, and npm metadata for [Tauri API](https://registry.npmjs.org/@tauri-apps/api), [Tauri CLI](https://registry.npmjs.org/@tauri-apps/cli), [React](https://registry.npmjs.org/react), [Vite](https://registry.npmjs.org/vite), [React plugin](https://registry.npmjs.org/@vitejs/plugin-react), [TypeScript](https://registry.npmjs.org/typescript), and [pnpm 11.19.0](https://registry.npmjs.org/pnpm/11.19.0). [Vite prerequisites](https://vite.dev/guide/) and [pnpm package-manager configuration](https://pnpm.io/package_json) inform the setup plan. Mutable URLs must be rechecked when executed.

Create a Cargo workspace for core + desktop host, a committed `Cargo.lock`, one desktop `package.json` with exact package-manager selection and `pnpm-lock.yaml`, and a recorded Node version when implementation is authorized. CI uses locked/frozen installs and the same tool versions. Do not create a JS workspace just because the Git repository is a monorepo. The tested dependency graph determines minimum Rust/OS support; a compiler version chosen for development is not an MSRV promise.

Local read-only check on 2026-10-06: rustup 1.29.1 is available and reports installed stable Rust 1.99.0 for `aarch64-apple-darwin`. `rustup which` locates both compiler and Cargo in the installed toolchain, but direct `rustc`/`cargo` commands are absent from PATH and `~/.cargo/bin` has no corresponding proxies. Node 24.14.1 and pnpm 11.19.0 are in PATH, and Xcode is selected. Resolve the Homebrew rustup/proxy/PATH setup before S0-03, then verify compiler/Cargo commands explicitly. No shell configuration or installed tool was changed by this selection step.

## Licensing and validation gates

Project code remains MIT. Selected packages have permissive declared licenses: Tauri Apache-2.0 OR MIT, `ts-rs` MIT, React/Vite/pnpm MIT, TypeScript Apache-2.0. `btleplug`'s metadata uses a mixed legacy license string; its actual notice covers BSD-3-Clause plus inherited MIT/Apache and BSD portions. Preserve applicable upstream notices in distribution; project MIT does not replace them. Review the resolved transitive graph before release. No FIT/Garmin SDK or restricted dependency is selected in Stage 0.

| Existing issue | Validation required after implementation authorization |
| --- | --- |
| S0-03 / TIW-21 | Toolchain/proxies work; versions resolve together; core builds independently; desktop dev shell and packaged macOS app build |
| S0-06 / TIW-24 | Real D100 discovery/features/notifications, denial/off/disconnect, deadline cleanup and old-generation callback rejection |
| S0-08 / TIW-26 | DTO generation agrees with JSON; command names/args/errors work through real IPC; ordered initial/live snapshots; repeated mount/disposal and slow consumer handling |
| S0-11 / TIW-29 | Core dependency isolation, formatting/lint/tests, DTO drift, TS check and native desktop build matrix |
| S0-12 / TIW-30 | Packaged macOS D100 live watts for at least 10 minutes plus loss/recovery evidence |

The [FTMS fixture plan](protocols/ftms-telemetry.md) drives pure parser/assembler tests and the in-process simulator. A focused IPC test proves the adapter boundary; simulator and CI success do not close the physical-device gate. If `btleplug` has a reproducible blocker, record a minimized scenario before evaluating `bluest` or native CoreBluetooth. If `ts-rs` cannot represent the selected wire contract faithfully, simplify the contract or document the generator trade-off before replacing it. The original planning step did not compile/install libraries or test hardware. The Stage 0 execution record and pre-release tracker documented implementation evidence and remaining gates.
