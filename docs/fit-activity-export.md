# Export saved indoor activities as FIT

Open a completed or interrupted ride under **Saved rides**, then click **Export as FIT**. Choose a local `.fit` destination in the native save dialog. Cancelling creates no output. The app reports the saved filename and any conversion limitations. FIT is selected by default. You can also choose [TCX](tcx-activity-export.md) or [CSV](csv-sample-export.md).

## Implementation contract

The existing SQLite worker reads one selected saved activity, its samples and timer events. History and export share the validated activity loader; history is not required by the native export command. The portable Rust adapter uses RustyFIT 0.10.3, with serde disabled, and the existing core coverage-weighted summarizer. The Rust core remains dependency-free. Tauri owns the save dialog and file operation; React only invokes the command and displays its result.

The file contains file identity, generic source descriptors, records, timer events, one lap, one indoor-cycling session and an activity message. Development manufacturer identity is used for the software creator; no Garmin hardware identity, device serial or GPS is fabricated. Lap/session indices and triggers explicitly describe a single session-ending lap. Sensor descriptors use the stored session device/channel labels, without claiming a hardware manufacturer that was not recorded.

Timestamp mapping is start UTC plus canonical elapsed time, floored to whole FIT seconds. Millisecond session/lap elapsed and active totals are retained in scaled FIT duration fields. Samples split within a canonical session-second bin are combined using valid-coverage weighting; empty bins are not filled. Timer start/stop order is validated against active time. An interrupted recording closes a running timer at its last confirmed saved position and is identified in conversion notices.

Missing measurements remain absent, and measured zero stays zero. Values round to the nearest representable FIT unit. Negative power or an out-of-range metric is omitted with a diagnostic rather than wrapped or clamped. Speed uses enhanced speed fields with millimeters-per-second scaling; distance comes only from recorded cumulative valid-segment facts, scaled to centimeters. Lap/session averages share canonical summaries, not notification averages. Exact fractional coverage, measurement quality and per-field source/gap transitions remain in SQLite; the standard FIT subset cannot preserve all those details. The UI reports this limitation and marks indoor speed/distance as estimates. Importers may recompute different averages when measurements are missing.

Encoding and saved-data validation happen before file selection. The selected path must end in `.fit`. The host writes a private temporary file in the destination directory, flushes/syncs it and atomically replaces the target only after a complete write. Failure before replacement preserves the destination; exporting never modifies the original activity. This is an atomic complete-file guarantee, not a claim of directory-entry durability across every power failure or filesystem.

## Verification on 2026-10-09

Three Rust export tests use a separate decoder, fitparser 0.10.0, with CRC validation enabled. They cover synthetic partial-bin weighting, measured zero, absent fields, negative power, pause/resume order, speed scaling, cadence rounding, estimated-value notices, lap/session/activity messages and indices, totals, damaged CRC rejection, invalid input, atomic replacement and destination preservation. A real temporary SQLite test exports both completed and recovered recordings after restart and confirms stored facts remain unchanged.

The packaged macOS app opened the owner's previously saved D100/H10 activity. **Export as FIT** opened the native save dialog, cancellation returned a recoverable status, and a second attempt saved the file in a temporary local folder. The independent reader accepted 89 records, 101.157 seconds elapsed and 86.631 seconds active. Read-only SQLite comparison confirmed the power/HR summaries and absence of fabricated distance. Personal readings, raw series, device identifiers and the real FIT file are excluded from repository evidence.

All 103 workspace Rust tests, warnings-denied Clippy, formatting, ten JS tests, TypeScript/Vite, core isolation and the locked macOS debug build pass. Dependency notices are bundled under the application resources. fitparser is test/tooling-only, not a production runtime dependency.

A repeatable local check is available:

```sh
cargo run -p training-desktop --example verify_fit --locked -- /absolute/path/activity.fit
# Optional read-only comparison with its saved activity:
cargo run -p training-desktop --example verify_fit --locked -- /absolute/path/activity.fit /absolute/path/activities.sqlite
```

The tool prints counts and durations, not physiological values or sensor identities. The optional lookup uses session start time; use files originating from the indicated database, with an unambiguous start second.

## Remaining acceptance

Strava accepted FIT uploads through its API in the [Stage 3 live pilot](stage-3-strava.md). Garmin Connect import and other consumer applications have not been exercised. Reader acceptance does not prove Garmin upload acceptance. Windows/Linux save-dialog and replacement behavior, mobile compilation and the full Stage 1 long-run/offline gate remain separate checks. The [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05) resolves the generated-profile gate. Release dependency notices are reviewed separately. No maintainer outreach was performed.
