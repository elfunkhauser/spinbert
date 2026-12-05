# Verification strategy

Stage 0 is complete. Stage 1 is accepted for its documented private macOS scope. The [acceptance matrix](stage-1-acceptance.md) separates automated, packaged-app, and physical evidence. Stage 2 was accepted for private macOS use on 2026-11-11. The [Stage 2 acceptance matrix](stage-2-acceptance.md) maps each required issue criterion to local evidence and the remaining physical/receiver gates.

## Fast deterministic checks

- Protocol fixtures: documented flags, optional fields, signed/scaled values, truncation and unknown/reserved bits. Synthetic fixtures cite their spec basis; captured fixtures require provenance/sanitization.
- Property/fuzz checks: arbitrary bytes and imported documents never panic, overflow, exceed limits or create invalid trainer commands. Focus fuzzing on parsers/importers, not every getter.
- State machines: fake clock, explicit transport outcomes, disconnect/reconnect generation, late responses, source switching, gap handling and pause/resume.
- Workout execution: step boundaries, finite repeats, ramps, threshold snapshots, missed ticks, manual advance and user stop. Compare expected effects, not implementation internals.
- Metrics: independently calculated examples, zero versus missing, coverage, resampling, pauses and algorithm versions.

## Simulator layers

1. **In-process scripted adapter** in host tests: scan/connect/service inventory, bytes, indications, permission denial, malformed packets, loss and delays. Implements the same conceptual transport boundary as the real adapter; no fake parser shortcuts.
2. **Replay fixture**: timestamped sanitized payload/events replayed under virtual time. Reproducible failing scenario rather than an opaque real-device recording.
3. **Optional actual BLE peripheral emulator** only if OS-stack testing needs it. `btleplug` is central-only; do not assume it can advertise a mock trainer. Choose separate hardware/native emulator tooling after a documented need.

Simulator control tests must model procedure acknowledgements and ownership separately from telemetry. A simulator does not establish physical ERG behavior.

The debug `--simulate` mode uses a continuously reporting synthetic FTMS trainer when recording storage is initialized. It advertises 50–600 W ERG, resistance and simulated grade. A seeded rider model responds to acknowledged targets, tracks speed and distance from cadence, and drops cadence after sustained ERG overload. The simulated HR strap responds gradually to measured trainer power. Stop and Pause release the trainer into free ride. Disconnect retires its writer and reconnect creates a fresh Unowned generation. The short stale/malformed/disconnect replay remains the read-only simulator path and a deterministic parser test.

Run `cargo test -p training-desktop --locked simulator` for the actor/runtime scenarios. Synthetic endpoint modes cover acknowledgement, power rejection, missing/malformed responses, ownership loss and disconnect. Missing response exercises the original ten-second host deadline. These modes are test inputs, not settings for a physical trainer. Native UI control interaction remains separate acceptance work.


## Persistence and contracts

- Real temporary SQLite database: transaction/checkpoint recovery, killed process, full disk/storage failure, migrations, rollback/unsupported downgrade, backup/restore and finalization idempotency.
- FIT: independently decode generated Activity/Workout files with a reviewed tool; assert CRC/framing, timers/laps, units, absent values and sport. Round trips through the same encoder alone are insufficient.
- ZWO/TCX: bounded XML without external entities; documented supported subset; unsupported/lossy conversion diagnostics.
- Bindings: reproducible type generation, serialization variants, JS integer safety, tagged errors, callback disposal and version drift checks. Mobile FFI panic/lifetime/thread tests.
- UI: named connect/disconnect, stale value, start/pause/finish/export and workout stop interactions; keyboard accessibility, contrast, non-color status and responsive layout.

Stage 1 reference cases in [recording policy](stage-1-recording-policy.md) cover partial bins, irregular notification rates, zero/missing/paused coverage, distance source changes/resets, failed finish and committed loss boundaries. Test SQLite with process kills at transaction/finalization boundaries; distinguish process-crash evidence from system/power-loss claims. Add queue-pressure/slow-writer tests, minimized/display-off and forced-suspend recording, and restore failure/interrupted-replacement checks.

## Physical acceptance gates

| Gate | Required evidence |
| --- | --- |
| Stage 0 macOS D100 | Packaged app, permission flow, real live power for at least 10 minutes, native/firmware record, disconnect and reconnect; no control writes |
| Stage 1 daily tracker | At least 60-minute ride with FTMS + external HR/power/cadence as available; save/restart/export; duplicate-source and gap checks; crash recovery within declared checkpoint budget |
| Stage 1 platform claim | Native packaged Windows/Linux scan/connect/record/export on representative BLE hardware; builds alone count only as compilation support |
| Stage 2 control | Measured trainer response across supported target range, indication/error handling, low-cadence pause/stop, connection/ownership loss and deliberate recovery |
| Stage 3 integration | Sandbox/approved credential tests, scopes, rate limits, revoked access, duplicate delivery, deletion and per-adapter capability matrix |
| Stage 4 mobile | Physical iOS/Android: lock screen, background, interruption, permissions, restore, battery policy; native recording/control behavior matches the declared lifecycle policy |
| Stage 5 analytics | Hand-checked/reference datasets, coverage and threshold snapshots; no invented GPS or pace data |
| Stage 6–7 intelligence | Published/model provenance, constraint tests, fixed historical datasets, uncertainty, reviewed explanation and reversible changes; no claim of efficacy based on tests alone |
| Stage 8–9 | Baseline comparison, permitted data lineage, held-out evaluation, runtime budgets and explanation/tool boundaries |

Proposed performance budgets: UI snapshot at most 10 Hz, live indication reflected within 500 ms of host receipt under normal conditions, fresh-value timeout configurable and tested, normal shutdown fully durable, abrupt-process loss at most 10 seconds of accepted samples. Validate/tune these budgets during Stage 1, recording evidence and deviations. Do not imply Bluetooth guarantees a particular device notification rate.

## CI and releases

Planning validation checks relative links, unique backlog IDs, valid label/milestone mappings and acyclic dependency graphs. The Stage 0 verification workflow runs independent core checks without native prerequisites, then locked desktop tests, generated DTO drift checks, Clippy and native executable builds on macOS 15, Windows 2025 and Ubuntu 24.04 runners. See [workflow](../.github/workflows/verify.yml). These runner images describe build coverage, not minimum supported OS versions. Hardware/manual release gates remain separate. Native signing/store publication and restricted SDK installation are never concealed in green unit tests.

CI Linux prerequisites follow the [official Tauri setup guide](https://v2.tauri.app/start/prerequisites/) plus `libdbus-1-dev` for the btleplug Linux backend. Workflow Actions are pinned to verified official stable-reference commit IDs. No credentials, signing, installers or release publication are required.
