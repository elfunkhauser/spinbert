# Stage 1 recording policy and review corrections

Planning revision: 2026-10-08. S1-01 design contract resolved on 2026-10-08. The owner selected ten-second loss and buffer limits. Values below are implementation requirements. S1-09 now verifies the canonical cap, healthy checkpoint timing and real process/transaction boundaries ([evidence and limits](recording-persistence.md)); physical long-run acceptance remains separate. The [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05) resolves the S1-12 distribution gate.

## Boundaries and execution

Keep one training-core crate with focused modules. Rust owns recording transitions, source selection, counter derivation, bin aggregation and summary calculations. The host owns BLE, clocks, SQLite, sleep assertions and filesystem operations. React renders snapshots and sends intent; it does not recompute training totals or infer successful storage. No generic repository framework, duplicated high-rate database stream, event-sourcing infrastructure or threshold-ready fields in Stage 1.

Start S1-01 and FIT research S1-12 first. Then lifecycle/storage and pure sensor work; source selection and checkpoint integration; dashboard/history and independent FIT export; hardware acceptance. Themes, backup/restore and private diagnostics are separate bounded tickets. Public release remains separately gated.

## Clock and recording contract

Elapsed session time includes pauses and known gaps; active time excludes explicit pauses. Sensor loss does not itself pause recording: time continues while affected fields become unavailable. Never infer pedal stoppage from trainer watts or infer missing cadence. Preserve UTC facts with discontinuity events; interval accounting uses native elapsed time. Actual suspend and recovery are gaps, never invented samples. Host clock reconciliation must identify suspend duration without using adjustable wall time as the interval clock.

When you finish a ride with less than five minutes of active time, Spinbert asks whether to save it, discard it, or keep recording.

Normal close uses the same finish operation as the Finish button. A second finish targets the same activity. Freeze new recording input at finish intent, drain pending accepted bins/events, commit samples and finalization metadata, then report completed/saved. A failed finish stays unsaved and retryable; close offers retry or explicit quit with a warning about the last confirmed saved position. Forced termination recovers as interrupted, without automatically reconnecting/resuming a recording.

## Canonical samples and summaries

Propose one-second session-time bins, split at pause/resume, gap or source transitions. Each field retains valid duration, source and quality; a partially covered bin is not a fully covered second. Use time-weighted means over valid active spans, not arithmetic averages over notification count. A fresh value may cover time until the next update or its explicit per-metric expiry; never extend a stale value through a gap. Counter-derived metrics use their event-time semantics, not arbitrary sample holding. Initial freshness expiry: power/speed/cadence/distance channels 3,000 ms, HR 5,000 ms, measured from the last valid field update; invalid payloads never refresh a field. Eligibility requires fresh, valid data from the current connection generation. Prefer the configured first eligible source, using a 2,000 ms continuous-valid recovery window before switching back. Counter sources additionally require a valid baseline and event-time derivation; missing movement is not inferred from a notification alone. These policy values belong in the core and are tested under virtual time.

Current UI values remain instantaneous; recorded means are identified as such. Store canonical means/coverage and sparse timer/source/gap events. High-rate inputs are processed in memory, not archived twice by default. Summaries are computed from canonical coverage once in Rust and reused for history and FIT; conversion rounding belongs at export. Device-derived cumulative distance is not averaged like power.

| Reference case | Required result |
| --- | --- |
| 100 W valid for 0.25 s, then 200 W for 0.75 s | 175 W mean over 1 s; notification count cannot change it |
| 0 W valid for 0.5 s, then 200 W for 0.5 s | 100 W mean; measured zero contributes coverage |
| 200 W valid for 0.25 s, then missing for 0.75 s | 200 W mean, 0.25 s coverage; missing is not 0 W |
| One fully covered 100 W second, then 200 W for only 0.25 s | Summary 120 W over 1.25 valid seconds, not 150 W |
| 10 s recording + 5 s explicit pause + 10 s recording | 25 s elapsed, 20 s active; pause contributes no metric coverage/distance |
| 2 s active with 1 s missing power | 2 s active, 1 s valid power coverage; no invented gap power |

FIT mapping retains elapsed/active timer facts and excludes missing fields. Codec-specific quantization and partial-bin/source-boundary representation must be settled jointly in S1-01/S1-12 and tested in S1-13: no rounding that silently invents valid duration or distance. If the approved FIT subset cannot represent a detail, report the conversion limitation while preserving the original local facts.

## Counter and source continuity

Parse CSC/Cycling Power fields with their own widths and event-time scales; share derivation only after normalization makes semantics equivalent. Never copy the same counter calculation into separate protocol/UI modules. Wheel circumference is explicit, validated and persisted outside the athlete-threshold model. Changing it starts a new baseline and retains already-recorded facts.

Maintain baselines per source/connection generation. The first accepted cumulative value establishes a baseline, not a session total. Only eligible active-segment deltas contribute. On source switch, reset, reconnect, pause/resume or stale recovery, start a fresh segment; do not subtract unrelated device counters or bridge unknown gaps. Known wrap follows protocol-specific modular arithmetic; ambiguous reset or implausible jump produces a gap, not a spike. Document session distance as accumulated valid segments with coverage, not a complete distance claim when gaps exist.

| Reference case | Required result |
| --- | --- |
| Session total 2,000 m; switch from A counter 10,000 m to B counter 3,000 m | Session total stays 2,000 m; new B baseline 3,000 m |
| Next eligible B counter 3,010 m | Session total 2,010 m |
| B resets to 0 or reconnects with unknown intervening travel | Retain 2,010 m; establish new baseline and gap, no negative/spiking delta |
| Counters move while explicitly paused | No recorded distance; resume establishes a baseline |
| Wheel circumference absent | Wheel distance/speed unavailable; crank cadence can still be valid |
| Trainer provides no cadence/distance field | Show missing; no guessed tail fields or power-based distance |

Optional FTMS speed/cadence/distance has its own ticket S1-20. Extend the existing declared-field parser and More Data assembly; retain strict default validation. D100 firmware compatibility permits only evidenced prefix handling. Its undeclared bytes remain unused.

## Storage health and durability

Recording lifecycle and storage health are separate. Snapshots expose confirmed persisted-through position and healthy/degraded/failed state. An enqueued sample is not a saved sample. One serialized SQLite writer commits bounded batches and checkpoint metadata together; database I/O must not hold the domain runtime lock or block BLE ingest. UI snapshots may coalesce; recording overflow is explicit.

Propose commits at least once per second during healthy recording, a ten-second maximum accepted-sample loss target for abrupt process termination, and a hard buffer cap of ten seconds of canonical recording plus a bounded event queue. Maximum pending canonical fragments: 1,024; maximum pending lifecycle/source/gap events: 256, independently of the ten-second time cap. If more recording data would exceed a cap, interrupt explicitly. The last event slot is available for either Finish or interruption. Retry transient writes at most three times (250/500/1,000 ms), within the time cap; permanent/full-disk errors stay visible without an infinite retry loop. Timing evidence is produced in S1-09; simply scheduling writes every ten seconds is insufficient to prove a ten-second loss budget. Measure from accepted data to confirmed commits under slow-writer/queue-pressure tests.

On write failure, show degraded/unsaved status immediately and retain only the bounded buffer while attempting bounded recovery. At the cap, stop accepting recording data and mark the session interrupted with a storage reason; live telemetry may continue but is visibly not recording. Retain the last committed data. If persistence returns, save the interruption/known loss event without pretending the lost interval was captured. No automatic recording restart. A failed finalization never reports saved; retries reuse the same activity ID.

Select and verify SQLite journal/synchronous settings explicitly. A proposed WAL + FULL route must be assessed with the library and platform filesystem, including macOS sync behavior. The initial ten-second acceptance is an application-process-crash claim, not evidence from a real power cut. SQLite distinguishes application-crash durability from system/power-loss durability; see [official synchronous documentation](https://www.sqlite.org/pragma.html#pragma_synchronous). A recording checkpoint is domain metadata committed with samples, not necessarily a SQLite WAL checkpoint operation.

## Native lifecycle and restore

S1-21 owns native idle-system-sleep prevention for the entire application lifetime, including idle, recording, paused and completed sessions. Allow display sleep and show prevention availability. Release the guard on shutdown. Minimized/display-off recording needs real macOS evidence. Under the owner-approved 2026-10-16 policy, intentional system sleep pauses the same in-process activity at its last accepted boundary and records a gap. Reconnect fresh sources and explicitly Resume after wake. Display sleep continues recording; process termination still recovers as interrupted. No samples or active time are invented across sleep.

S1-23 uses a consistent SQLite online backup with schema metadata, bounded size and integrity checks. Backup during recording contains a consistent committed snapshot; restoring an unfinished session recovers it as interrupted. Restore requires no active/paused/finishing recording, exclusive store access and explicit confirmation that local records will be replaced. Stage and validate/migrate a candidate before replacement. Preserve a recoverable original through replacement failure and interruption. Unsupported newer versions/corruption/disk-full must leave the original usable. Define one-process/exclusive-access behavior before implementing replacement.

S1-14 handles logical deletion and documents at-rest limits. S1-24 provides bounded previewed diagnostics without raw rides, device identifiers, tokens or private paths. Three shared appearance themes remain S1-22, outside core/session state.

## S1-01 schema and migration contract

Stage 1 uses four relational tables, not future workout/athlete tables. SQLite schema version starts at 1; migrate under an explicit transaction before accepting recordings. Unknown newer schema is read-protected and never rewritten/downgraded. Failed migration preserves the original; S1-08 verifies this on real databases. Enable foreign keys and WAL, set synchronous=FULL on every writing connection and verify returned settings. Assess macOS fullfsync support in S1-08; do not claim a power-loss guarantee from process-kill tests.

| Table | Required facts |
| --- | --- |
| activities | Stable text ID; version; sport/environment; start/end UTC; recording state; elapsed/active ms; last committed sample/event sequence; finalization/interruption reason |
| activity_samples | Activity ID + monotonic sequence primary key; start/end elapsed ms; per-field nullable time-weighted values and valid duration ms; selected source/quality; accumulated valid-segment distance and distance coverage |
| activity_sources | Activity ID + source ID primary key; generic device identity; service/channel; role; sanitized firmware/capability facts; optional configured circumference snapshot |
| activity_events | Activity ID + monotonic sequence primary key; elapsed ms; bounded tagged timer/source/gap/clock/storage event payload with version |

Fixed power/HR/cadence/speed columns and a bounded per-sample source/coverage map are sufficient; no EAV framework. References use foreign keys with activity-owned cascade deletion. Quantities retain sufficient precision for coverage-weighted summaries; FIT rounding never mutates saved facts. UTC maps from start UTC + elapsed, with original wall-clock discontinuity observations retained separately. No Bluetooth address/serial in default source metadata.

Sample/event sequences and checkpoint are committed in one transaction. Finish uses the existing activity ID and a terminal conditional update, so duplicate finalization cannot create another row. Core emits finish intent; only matching activity/finalization acknowledgment from the writer allows completed state. Previous/late acknowledgments cannot finish another recording.

Recovery uses the committed checkpoint as the known end of captured data. It marks an unfinished activity interrupted, without appending invented offline time or automatically resuming it. Host detects real suspend/resume using platform continuous elapsed clocks/lifecycle observations. Plain Instant or adjustable UTC alone is insufficient for portable suspend accounting. S1-21 chooses/validates the native mechanism; S1-06 consumes explicit elapsed/gap inputs.

## Deterministic failure/state reference cases

| Input | Required outcome |
| --- | --- |
| Finish twice before commit | One activity, one finish intent; still finishing, never optimistically saved |
| Write fails while finishing | Same activity remains finishing/unsaved; explicit retry or quit warning |
| Commit acknowledges current finish | Completed; no accepted samples after finish boundary |
| Device disconnects during recording | Recording time continues; affected metrics become missing, gap recorded |
| Storage pending age reaches 10 s or either queue cap | Recording interrupted visibly; retain earlier committed data, live telemetry may continue |
| Normal close while paused | Finish/drain/commit via the same lifecycle, no extra active time |
| Process killed before next commit | Recover interrupted at last checkpoint; test accepted-sample loss ≤10 s |

Schema and policy are deliberately independent of FIT profile choice. S1-12/S1-13 must document fractional-second export quantization and conversion diagnostics; unresolved external representation never changes the internal coverage contract.
