# Roadmap and milestone gates

This draft covers Stages 0–5 of the local-first indoor cycling app and the planned cycling analytics. Planning, adaptation, ML and the coach (former Stages 6–9) belong to the separate app [Fitbert](training-planner-product.md). The maintainer tracks current tickets privately. See [AGENTS.md](../AGENTS.md#planning) for public reporting.

## Dependency graph

```mermaid
flowchart LR
  S0[0: Telemetry PoC] --> S1[1: Offline tracker]
  S1 --> S2[2: Workouts and ERG]
  S1 --> S3[3: Integrations, Strava first]
  S2 --> S4[4: Mobile training]
  S1 --> S5[5: Recorded ride analysis]
```

Stage 3 starts with the Stage 1 FIT export. Stage 5 uses locally saved rides and can ship on desktop independently of mobile and external integrations. Each implementation stage requires separate authorization.

## Stage 0 — Technical proof of concept

Stage 0 was accepted on 2026-10-08. See the [Stage 0 follow-up](stage-0-follow-up.md) for evidence and support limits.

**Objective:** packaged macOS D100 → FTMS bytes → Rust core → Tauri → React live power.

**Scope:** bounded toolchain/desktop scaffold after authorization; macOS BLE scan/select/connect/discover/subscribe/disconnect; feature inventory; instantaneous power parser; typed IPC; freshness/error state; deterministic simulator; minimal build/contract checks.

**Non-goals:** trainer writes/ERG, activity database, workout engine, full sensor suite, accounts, cloud, mobile, web or AI. Optional secondary metrics cannot hold up power acceptance.

**Dependencies:** owner reviews proposed contracts/structure and explicitly authorizes implementation; adopted FTMS rules available for implementation; access to the physical D100 for acceptance.

**Deliverables:** independently testable core, minimal native adapter/UI, simulator/fixtures, packaged-app evidence with device/firmware/platform record.

**Acceptance:** real current power for ≥10 minutes; missing/stale/disconnected clearly represented; disconnect/reconnect works without stale generation events; no control writes; core tests run without Tauri/BLE. Windows/Linux builds are compilation evidence only.

**Architecture:** validate pure core/host boundary, generated DTO strategy, event/clock/connection ownership and minimal dependency choices.

**Risks:** packaged macOS permission/signing behavior, unavailable device, firmware optional fields, adapter-library gaps.

## Stage 1 — Daily indoor cycling tracker

**Objective:** reliable account-free recording, saving and FIT activity export for unstructured indoor rides.

The private macOS daily-use scope was accepted on 2026-10-16 with [documented support limits](stage-1-acceptance.md). Native Windows/Linux verification is a separate support-claim gate and does not delay that first macOS acceptance.

**Scope:** HR/Cycling Power/CSC parsers and subscriptions; per-metric priority/fallback; time/power/HR/cadence/speed/distance dashboard; start/pause/finish; one shared interface with locally persisted Performance, Studio and Race color themes selectable in Settings → Appearance; durable SQLite recording and history summary; FIT export after license gate; privacy and desktop release checks. TCX/CSV are optional follow-up issues.

**Non-goals:** resistance control, workout execution/builder, proprietary virtual shifting, outdoor navigation, cloud/auth and adaptive training. “Replace Zwift” is limited to unstructured recording on usable default trainer resistance.

**Dependencies:** Stage 0; storage/recording policy approval; FIT implementation (profile distribution resolved by the [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05)). Independent external sensors/representative hardware required for their support claims.

**Deliverables:** dashboard, local history, save/recovery/export, sensor-source selection and packaged desktop compatibility records.

**Acceptance:** ≥60-minute real ride; records survive restart; pause/elapsed/sample semantics match export; no duplicate source counting; abrupt termination loses no more than the declared checkpoint budget (proposed 10 seconds); independent decoder reads FIT; network disabled/no account workflow succeeds. Native Windows/Linux tests precede support claims.

**Architecture:** one writer/migrations/checkpoints, coverage-aware canonical samples, source-distance continuity, commit-acknowledged saved state, bounded storage failures, native sleep/close lifecycle and safe restore. See [recording policy](stage-1-recording-policy.md).

**Execution order:** finalize S1-01 and investigate FIT S1-12 first; implement lifecycle/storage and pure sensor parsers in bounded tickets, then source selection/checkpoint integration, dashboard/history and FIT export. S1-20 covers FTMS secondary telemetry; S1-21 native sleep/close; S1-22 themes; S1-23 backup/restore; S1-24 support diagnostics. FIT export does not depend on the history UI. See the [Stage 1 acceptance record](stage-1-acceptance.md) for results.

**Risks:** Fragmented sensor data, storage failure, sleep/reconnect, OS stack differences. FIT is mandatory for this stage; do not quietly replace it with CSV.

## Stage 2 — Structured workouts and ERG

Stage 2 was accepted for private macOS use on 2026-11-11. See the [Stage 2 acceptance record](stage-2-acceptance.md) for the supported scope and remaining qualification gates.

**Objective:** build, run and exchange validated workouts with deliberate target-power trainer control.

**Scope:** capability-gated manual ERG, resistance and slope through one FTMS control path; format/model research gate; minimal FTP/HR/zone settings; finite steps/repeats, power/relative targets, HR and cadence guidance, ramps and bounded time/manual/distance end conditions; distance from valid trainer values or labeled speed-time integration; deterministic execution; builder/progress; feature/range/control-point handling; FIT Workout/ZWO subset adapters; real ERG validation.

**Optional remote extension:** Zwift Click V2 as a desktop remote (S2-15 compatibility/provenance gate → S2-16 generic button inputs → S2-17 existing-action mapping and hardware acceptance). Initial actions: ERG target up/down, pause/resume and next step where valid. Resistance adjustment only after that control mode exists. Firmware/unlock constraints must be reproduced; unsupported remote support does not block Stage 2. No spindown or Zwift virtual shifting.

**Non-goals:** adaptive planner, automatic external-power matching, HR-to-power feedback controller, proprietary shifting, arbitrary scripted/conditional workouts or universal lossless format support.

**Dependencies:** Stage 1 recording; workout model/format subset approval; control capability/range proof; independent FIT rights/encoder capability.

**Deliverables:** versioned internal workout representation, editor, execution/progress, trainer control state, imports/exports with diagnostics and hardware report.

**Acceptance:** authored warmup/repeats/recovery/ramp workout runs under virtual and real time; threshold snapshots stay stable; pause/resume/stop/control loss are explicit; unsupported targets rejected before start; trainer acknowledgement and measured behavior are separately observed; fixture round trips and independent FIT decode; no silent conversion loss.

**Architecture:** workout state separate from recording and device state; one outstanding control procedure, operation generation/deadline, reversible user override, conservative resume behavior.

**Risks:** low-cadence ERG lock-up, range/cadence-dependent trainer limits, inaccurate firmware capabilities, ramp/repeat interoperability, lost control while app/process is interrupted.

## Stage 3 — Optional external integrations

**Desktop follow-up before Stage 3 sign-off.** Spinbert tries to reconnect the last trainer and sensors once on launch when no equipment is connected. Manual scanning is available for first-time pairing and device changes. On 2026-11-12, the packaged macOS simulator reconnected a trainer and heart-rate sensor after restart using the previous manual flow. With a remembered sensor absent from the scan, the trainer still connected and the app reported the missing sensor. Verify automatic reconnect with the D100 and H10, including a launch with the sensor absent, for physical acceptance.

**Objective:** Start with uploading a saved desktop ride to Strava. Add other vendor routes as their prerequisites and access are confirmed.

**Scope:** per-vendor approval/capability/legal gate; optional OAuth/relay design; Strava activity upload, followed by other approved outbound routes relevant to indoor cycling. Evaluate workout transfer to Garmin or COROS when the route supports Spinbert workout files. Cover retries, duplicate prevention, and revocation. Separate optional research issues cover cloud backup/sync and ANT+ FE-C.

**Non-goals:** unofficial API scraping, embedded client secrets, assumed universal two-way sync, vendor-shaped domain types, mandatory cloud accounts or full sync/ANT implementation before approved design.

**Dependencies:** Strava upload uses the Stage 1 FIT Activity export and Strava consent and authentication. Start with Strava in the access review, authentication design, and upload tickets. Workout transfer uses the Stage 2 format path. Access and terms are reviewed per vendor. Inbound activities and training calendar sync are candidates for the separate planner.

**Deliverables:** capability matrix, isolated mapping/auth/job modules for approved adapters, deletion/revocation evidence; design/no-go results for unavailable partners and optional sync/ANT.

**Acceptance:** each approved path handles consent, scopes, rate limits, repeated deliveries, revocation and failure without changing local training availability; unsupported write direction clearly stated; exported data matches the saved ride or workout. Disabled/unavailable adapters have documented reasons and no false completion claims.

**Architecture:** optional integration boundary with origin/use policies, idempotent jobs and approved credential deployment. Core remains vendor-neutral.

**Risks:** partner eligibility, changing terms, analytics/ML restrictions, cloud privacy, retention/backfill limits and webhook infrastructure. Optional sync implementation requires further scoped issues after design approval.

## Stage 4 — Tauri 2 mobile

Stage 4 is authorized as side work (owner decision 2026-11-24). The first goal is sideloadable test builds: an Android debug APK and an iOS development build. Store release stays optional. The plan is tracked in TIW-11.

**Objective:** Train on iOS and Android with Tauri 2 using the same React frontend, Rust core, and Tauri commands, with phone-friendly layouts.

**Scope:** Validate the shared Tauri commands, native BLE and permissions, the native recording and control runtime, SQLite reuse, and the policy for screen lock, background execution, and restoration. Cover the live dashboard, workout interaction, export, and store distribution feasibility.

**Non-goals:** copying every desktop UI, web, watch app, HealthKit/Health Connect, undocumented indefinite background control.

**Lifecycle policy (decided 2026-11-24):** auto-pause when the screen locks or the app goes to the background; keep the screen awake while the app is open in the foreground. No background recording.

**Dependencies:** Stage 1 and 2 core contracts and behavior, access to physical iOS and Android devices, and signing facilities.

**Deliverables:** Reproducible Tauri builds for iOS and Android, platform BLE adapters, mobile training screens, a lifecycle matrix, and a privacy and store review.

**Acceptance:** foreground connect/record/workout/export parity for the supported subset; callbacks dispose correctly; physical-device lock/background/interruption/restore behavior matches the documented policy; permissions can be denied/revoked without crashes; required native ABI/page alignment verified. Store publication is a separate authorization.

**Architecture:** The native runtime schedules training independently of JavaScript. The [platform BLE adapters](architecture.md#frontend-and-bindings) feed the Rust parsers. Define callback lifetime, thread ownership, and panic handling at native boundaries. Share the storage boundary where needed.

**Risks:** OS suspension, platform WebView differences, native build complexity, battery restrictions, and app review. A narrowed lifecycle scope needs owner review before being advertised as parity.

## Stage 5 — Recorded ride analysis

**Status:** S5-08 passed in the offline macOS simulator. Physical and third-party reference evidence remain open. [Stage 5 acceptance](stage-5-acceptance.md)

**Objective:** Open a saved indoor ride and compare it with other rides recorded in Spinbert.

**Scope:** An activity detail view with elapsed and active time, available power, heart rate, cadence, speed, and distance, plus charts over the ride. Compare two saved rides side by side and show simple trends such as weekly ride count and active time. Show estimated distance as estimated. Mark missing sensor values and show coverage where it affects comparisons.

**Non-goals:** Activity import, manual activity entry, running, a training-plan calendar, adaptive recommendations, and predictive fitness or fatigue scores. FIT Workout and ZWO import remain part of Stage 2 because they describe workouts to ride.

**Dependencies:** Stage 1 recording, local history, and sensor provenance. Compare by workout only when Stage 2 saved a workout reference. Compare the same workout revision by default when available.

**Deliverables:** Ride detail, ride comparison, and weekly totals in local history. The Rust core owns shared calculations, and desktop and mobile can present the same results.

**Acceptance:** Two saved Spinbert rides open and compare offline after restart. Displayed values agree with reference recordings. Pauses, missing values, measured zero, and estimated distance remain distinguishable. The same saved ride produces the same analysis after an athlete setting changes.

**Risks:** Sensor gaps and differing ride lengths or equipment can make averages hard to compare. Show duration, coverage, and distance provenance beside the values.

## Next — Cycling analytics

**Status:** Planned in TIW-181; not yet authorized.

**Objective:** Extend ride analysis to the rider's cycling history.

**Scope:** FIT activity import for cycling with provenance and duplicate detection; FTP, maximum heart rate and zones with effective dates; reviewed metric names and formulas; per-ride metrics such as work, weighted power, intensity and load relative to FTP, variability, time in zones and best efforts; aerobic decoupling (power to heart rate); weekly and monthly load, best-effort and power-curve trends with FTP history; an optional, off-by-default fitness and form chart from cycling load with a clear notice that it reflects only cycling; a history and calendar view of rides.

**Non-goals:** Running and other sports; readiness scores, recovery or health claims and recommendations, since data from other sports, sleep and daily life is missing; planned sessions, plan generation and adaptation, which belong to Fitbert.

## Later desktop options

[Backup and device sync](backup-restore.md#optional-backup-and-device-sync) and [ANT+ FE-C](licensing.md#ant-fe-c-feasibility) are optional Stage 3 research. The existing web research ticket needs a separate product scope review.
