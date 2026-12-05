# Local activity history

S1-11 adds an on-demand list of completed and interrupted recordings and a selected activity summary. Reads run on the existing SQLite worker through `saved_rides` and `saved_activity`; the BLE/session lock is released before awaiting storage. The list contains at most 50 rides per page, ordered by start timestamp and ID. History is not included in live snapshots.

The summary reuses `training_core::activity::summarize`. Each average uses only that metric's valid coverage. Measured zero contributes to the average; absent measurements contribute no coverage. Rust derives paused time from elapsed minus active time and missing metric time from active minus coverage. Distance is the last stored cumulative valid-segment total, not an average or speed integration. Source labels use stored session device/channel metadata, falling back to the stored source ID. These are session identities, not marketing names or persistent hardware identities.

React formats the native result with existing duration/unit helpers. It does not calculate training metrics. Lists refresh after completion or through **Refresh rides**. Detail requests ignore superseded responses. Errors leave other rides accessible and provide a retry path; reads do not repair or delete saved data.

## Verification on 2026-10-09

- Real temporary SQLite tests cover restart, completed/interrupted records, measured zero, partial coverage, gaps, empty records, source labels, pagination, missing/damaged samples and unsupported activity versions. The hand-calculated power example is 0 W for 250 ms and 200 W for 500 ms, giving 133⅓ W over 750 ms, with 750 ms missing active coverage and 500 ms pause.
- Workspace Rust tests, warnings-denied Clippy, formatting, ten JS binding/presentation tests, TypeScript/Vite, core isolation and the locked debug macOS package build pass. The existing permission test includes both history commands.
- The rebuilt native app listed and opened the owner's previously recorded D100/H10 ride after restart. Active, elapsed and paused time matched the stored activity. Sources and missing cadence/distance appeared correctly. The summary table was inspected visually. Personal readings and device identifiers are excluded from this evidence.
- An isolated packaged simulator run verified the empty state, damaged-record message, subsequent opening of a valid zero-power ride, and unsupported-version message. Test records were synthetic; the owner's database was not modified for error injection.

## Limits

A selected activity's samples are loaded into native memory for the existing core summarizer. Only summaries cross IPC. This is not a long-history memory benchmark or a proof of uninterrupted recording under extreme history reads. List pagination uses offsets; newly saved rides can shift pages, and **Refresh rides** reloads the requested page.

No history charts, calendar, edits/deletion, FIT export or new sensor-loss acceptance are included. Bluetooth scan timeouts and S1-16 long-run/offline/FIT gates remain open. Stored millisecond durations are displayed as whole seconds using the existing formatter.
