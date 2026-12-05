# ADR-005: Internal workout model and explicit conversion loss

Status: **Accepted for domain implementation on 2026-10-17**. Original proposal: 2026-10-06. Stable interchange and receiver acceptance remain open.

## Context

FIT/ZWO represent different workout subsets; using either as the internal type would constrain training and leak encoding conventions.

## Decision

Versioned internal finite steps/repeat groups; separate end conditions, intensity trajectories and advisory constraints. Resolve relative targets with immutable athlete-setting snapshots. FIT/ZWO adapters implement an explicit supported subset, reject unsupported behavior and disclose approximation. HR targets are advisory; no implied HR-to-ERG feedback controller.

## Consequences

Generic execution remains portable. A capability/conversion matrix, bounded validation and round-trip/independent-decoder tests are needed. Continuous ramp export may be approximate. Do not freeze the model until specification/receiver tests confirm the mapping.

## Execution rules

Rust validates a bounded authored tree and compiles it into unique resolved steps and a flat sequence of occurrences. Resolve ratios with checked integer arithmetic in basis points, where 10,000 is 100%. The recording owner supplies one monotonic timeline. Recording, workout progress, and trainer control have separate state. Guidance emits no trainer target, and a zero-power prescription remains a target. Open and HR-guided steps send no trainer command; the trainer keeps the last confirmed load until the rider changes it (owner decision 2026-11-27, TIW-151).

### ERG range selection

Before Start, choose the midpoint or enter a value within the inclusive resolved range. Repeated occurrences of an authored step reuse its choice. Save the choice and trainer preview in the immutable execution context. Use the advertised minimum and increment to find the nearest in-range grid point, rounding exact halves upward. Require acceptance of a preview that approximates the target. Reject out-of-range targets and rerun preflight when an envelope change makes the preview incompatible.

Runtime manual watt changes last until the current occurrence ends and keep workout progression running. The next occurrence restores its prescription only while trainer readiness and ownership still hold. Switching to resistance or slope pauses workout progression until explicit Resume. Manual control can run without creating a recording or workout.

### Progress and recovery

Time boundaries are end-exclusive. After a delayed tick, submit only the current changed target. Use checked interpolation for ramps, rounding to the nearest milliwatt with halves upward. Bind Next to the current execution and occurrence so stale requests cannot skip another step. Reuse the [canonical distance path](../source-selection.md#stage-2-speed-derived-distance-2026-10-17). Consume each stable coverage ID at most once. Start distance progress from a fresh occurrence or Resume baseline. Use the first accepted observation at or above the threshold and leave excess distance out of the next step. Split calculated coverage at known time boundaries and establish a new baseline for a sparse reported interval that crosses entry. If both speed and distance are unavailable, preserve existing progress, release workout ERG, and require explicit Resume after coverage returns.

Commit the immutable context and activity association before actuation. Stop, Finish, sleep, override, and cancellation invalidate pending preparation. A late writer acknowledgement cannot rearm dispatch. A delayed effect must pass the current revocation fence at submission. Stop quiesces future targets before a slow save and reports any uncertain physical state. Workout completion can leave recording active. Restart and restore retain history without replaying actuator commands.

Explicit ERG Resume on a newer generation requires the same trainer, compatible target-feature bits and the unchanged command grid. Persist the prepared connection fact before rechecking the original Resume intent, current dispatch revision, lifecycle, source readiness, and ownership. A persisted prepared fact records preparation only.

### Validation bounds

Use checked totals across the expanded workout. Validate nonempty and uniquely identified nodes, compatible target units and supported variants before expansion. Cues belong to their authored steps. Timed offsets must fit the step, and skipped cues are recorded as missed.

| Input | Application bound |
| --- | --- |
| Serialized document | 1 MiB of UTF-8 bytes |
| Immutable context | 4 MiB of UTF-8 bytes. Repeated occurrences reference authored text |
| Authored nodes / expanded occurrences | 2,048 / 8,192 |
| Nested repeat groups / count | 4 / 1–100 iterations per group |
| Time duration | 1 second–24 hours per step; at most 24 hours of finite timed portions after expansion |
| Distance end | 1 mm–1,000 km per step; at most 5,000 km after expansion |
| Name / step label | 1–120 / at most 120 Unicode scalar values |
| Notes / cues | 4,096 characters per note; 256 authored cues in total, 16 per step, 512 characters each; at most 8,192 expanded cue firings |
| IDs / zone sets | IDs at most 128 UTF-8 bytes; at most 32 power and 32 HR zones in the selected snapshot |
| Absolute and resolved power / FTP | 0–5,000 W / 1–2,000 W; relative resolution can fail the resolved ceiling |
| Relative power | 0–1,000% FTP, represented as integer basis points |
| HR / maximum HR | 1–300 bpm |
| Relative HR | 1–100% maximum HR |
| Advisory cadence | 1–250 rpm |

See the [FIT](../workout-fit.md) and [ZWO](../workout-zwo.md) contracts for adapter subsets and the [acceptance record](../stage-2-acceptance.md) for receiver limits.
