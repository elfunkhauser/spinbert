# Domain and data model

The desktop stores activities, settings, and workout history in SQLite. The Rust core owns the recording and workout types.

## Shared conventions

Use app-generated stable IDs, versioned serialized documents, SI-based values and explicit units. Domain code is generic and brand-independent. Timestamps distinguish UTC recording time, monotonic elapsed time, elapsed session time and active time. UTC does not determine interval duration. Preserve timezone/offset context for human calendar display; use calendar dates rather than UTC offsets for future planning.

`None`/missing, measured zero, stale, estimated and invalid are distinct. Do not encode missing power as zero. Reject non-finite floats at boundaries. Values need domain validation but protocol parsers should preserve valid wire ranges, including signed power; physical plausibility is a separate quality check. Avoid sprinkling protocol sentinel values throughout the domain.

## Measurements and recording

A measurement source is identified by device ID and channel. Core source selection chooses eligible measurements by metric. A saved sample contains an elapsed-time interval and optional power, heart rate, cadence, speed, and cumulative distance values. Metric metadata preserves coverage, source, and quality. The recording also stores events such as timer changes, source transitions, and gaps.

A recording can be idle, recording, paused, finishing, completed, or interrupted. Device connection and workout execution have their own state. A sensor disconnect can change source eligibility while recording continues.

## SQLite schema

The [migration catalog](../apps/desktop/src-tauri/src/storage/database.rs) lists the SQL files in version order. When the database opens, the loader reads SQLite’s `user_version` and applies all pending migrations in one transaction.

| Table | Contents |
| --- | --- |
| [`activities`](../apps/desktop/src-tauri/src/001_activity-schema.sql) | Activity ID, UTC start and end times, recording state, active and elapsed durations, sample and event checkpoints, and interruption reason |
| [`activity_samples`](../apps/desktop/src-tauri/src/001_activity-schema.sql) | Sequenced sample intervals, optional metrics, and JSON metadata |
| [`activity_events`](../apps/desktop/src-tauri/src/001_activity-schema.sql) | Sequenced elapsed-time events with JSON payloads |
| [`activity_sources`](../apps/desktop/src-tauri/src/001_activity-schema.sql) | Per-activity source IDs and JSON metadata |
| [`device_settings`](../apps/desktop/src-tauri/src/002_device-settings-schema.sql) | Explicit wheel circumference in millimeters per device |
| [`athlete_settings`](../apps/desktop/src-tauri/src/003_athlete-settings-schema.sql) | Immutable settings revisions with IDs, effective UTC times, and JSON documents |
| [`workout_revisions`](../apps/desktop/src-tauri/src/004_workout-schema.sql) | Immutable authored workout documents indexed by ID |
| [`workout_contexts`](../apps/desktop/src-tauri/src/005_workout-context-schema.sql) | Prepared execution snapshots with execution, activity, and workout IDs and preparation time |
| [`control_procedures`](../apps/desktop/src-tauri/src/006_control-history-schema.sql) | Trainer procedure evidence keyed by activity ID, control generation, and operation ID |
| [`hidden_dashboard_sections`](../apps/desktop/src-tauri/src/007_dashboard-sections-schema.sql) | Dashboard sections hidden by the rider |
| [`dashboard_tiles`](../apps/desktop/src-tauri/src/008_dashboard-tiles-schema.sql) | Selected dashboard metrics and their display positions |
| [`deleted_workouts`](../apps/desktop/src-tauri/src/009_deleted-workouts-schema.sql) | Deleted workout IDs and UTC deletion times |

## Source transitions

See the [source-selection contract](source-selection.md) for freshness, fallback, recovery, provenance, and distance baselines. The recording actor applies those rules during [capture and checkpoints](recording-persistence.md). Riders set preferences on the [desktop dashboard](desktop-dashboard.md).

## Workout representation

[ADR-005](decisions/005-workout-and-formats.md) records the approved workout model, validation limits, and execution rules.

- `Workout` contains a header, ordered nodes, and a table of authored steps.
- `Step` contains a stable ID, label, notes, prescription, optional cadence range, and cues.
- `Node::Repeat` has a finite count and bounded child nodes. A step node refers to the authored step table.
- `Prescription` holds a constant target with an end condition, or a timed power ramp with explicit endpoints.
- `EndCondition` supports elapsed time, distance, and manual advance. Distance uses a valid reported source or labeled speed-time integration.
- `Target` supports open, power, and heart rate. Power can use watts, FTP basis points, or a zone. Heart rate can use beats per minute, maximum-HR basis points, or a zone.

The prepared execution context saves the resolved targets and athlete settings used for the ride. See the [ERG selection and rounding rules](decisions/005-workout-and-formats.md#erg-range-selection).

## Format mapping and limits

| Concept | FIT Workout | ZWO proposed subset | Conversion rule |
| --- | --- | --- | --- |
| Duration | Typed duration/value, including time/distance/open constructs | Common timed workout elements | Convert units explicitly; warn/reject unsupported end conditions |
| Power | Absolute and relative encoding conventions; zones/ranges | Common relative-FTP power attributes | Preserve authored target basis; absolute-to-relative needs explicit FTP snapshot |
| HR | Absolute/relative/zone targets | Coverage not assumed | Reject unsupported ZWO HR export rather than drop it |
| Cadence | Target/additional representation depends on profile/receiver | Cadence cues on supported elements to verify | Receiver capability and semantic loss must be surfaced |
| Repeat | Index-referencing repeat steps | Finite interval blocks | Bounded transformation, retain ordered semantics |
| Ramp | No general continuous curve assumed | Warmup/cooldown/ramp elements to verify | FIT may need explicit approximating steps; disclose precision/step limits |
| Workout cues | Export omits timed text with a notice | Nested `textevent` carries interval-relative timing and text | Preserve offsets to the millisecond in ZWO |

[Garmin's workout reference](https://developer.garmin.com/fit/articles/file-types/workout.html) supports typed durations/targets and index-based repeats; those encodings belong in the FIT adapter. [Zwift's official guidance](https://support.zwift.com/it/custom-workouts-ryGOTVEPs) confirms custom file import but does not settle a complete schema. Stage 2 must record a tested conversion matrix, unsupported constructs and receiver limits before advertising import/export parity.

Future calendar: `PlannedSession` references a workout revision and local date, while `Activity` holds actual facts. Completion/matching is explicit, not inferred by workout name. Planner/adaptation decisions contain input IDs, algorithm version, constraints, explanation and reversible plan edits. Vendor IDs live in integration mappings, not these types.

## Athlete-setting revisions

The native `athlete_settings` table stores immutable revision IDs, effective UTC milliseconds and a versioned JSON settings document. The existing writer selects the latest effective revision at or before the requested time; insertion sequence breaks equal-time ties. Exact identity lookup remains available for prepared/history contexts. Identical retries are no-ops; a revision cannot be updated through the application API.

Core validation owns FTP/HR bounds, zone identity/order/basis and missing-threshold behavior. Native decoding adds document version/size and strict unknown-field checks. UTC milliseconds use decimal strings on the wire to preserve i64 precision through JavaScript. Indexed metadata must match the validated document. No inferred athlete defaults or cloud account are introduced. Schema v1/v2 migrations add an empty revision table and preserve activity/wheel data; backups validate and atomically replace the new table too.


## Authored workout revisions

`workout_revisions` stores the validated versioned document and its indexed ID. The document header ID identifies one immutable authored revision. Editing creates a new document ID while preserving authored step IDs; a logical folder/family model is not introduced. The same name can describe several revisions. Identical saves are idempotent and preserve insertion order; changing content under an existing ID fails. Lookup returns the exact revision. Listing returns up to twenty names/IDs in newest-insertion order and validates documents one at a time.

The existing ActivityStore writer owns saves and their maintenance permit until completion, including when an awaiting caller is cancelled. Schema-v1/v2/v3 migration adds an empty table. Backup validation checks the exact schema, bounded documents, core semantics and agreement with the indexed ID. Restore copies the table in the existing atomic transaction and keeps the previous library in the recovery backup. Older backups replace the library with an empty one.

Stored authoring values retain their original units and references. The prepared execution context holds the resolved targets and the settings used to prepare them.


## Prepared execution contexts

`workout_contexts` stores the self-contained versioned context, indexed execution/activity/workout IDs and preparation time. It includes the saved athlete snapshot, numeric resolved targets, occurrence order, execution mode and any device-bound accepted ERG preview. History decoding validates these fields against the saved inputs under the supported resolution version. Current athlete settings are never substituted. A context snapshot does not create or alter the current profile.

The single writer commits a new activity reservation or explicit association with an existing active/paused activity, the immutable authored revision and the context in one transaction. All failures roll back the group. Identical retries preserve insertion order; changed execution/source identities conflict. The writer releases maintenance admission before acknowledging. Its non-cloneable commit receipt is separate from ordinary historical readback, which cannot provide that receipt. Receipt alone does not establish current trainer readiness or authorize an old lifecycle intent. The recording actor checks current trainer readiness before starting a trainer-bound execution.

Context rows cascade with explicit activity deletion; the saved workout library remains independent. Schemas 1–4 gain an empty context table. Backup validation checks the exact schema, bounded codec and indexed metadata; restore copies contexts after their activity parents within the existing replacement transaction. Older backups contain no contexts and replace that history with an empty set while retaining a complete pre-restore recovery copy. No active execution is restored automatically.
