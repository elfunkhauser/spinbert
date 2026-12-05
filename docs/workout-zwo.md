# ZWO workout adapter

Status: private engineering implementation with desktop import/export previews, explicit notice acceptance and atomic file export. Actual receiver acceptance and driving the packaged native file dialogs remain open under #41. The codec itself has no file/dialog, storage or trainer effects.

## Supported mapping

The adapter lives in the existing desktop Rust library. `training-core` remains independent of XML and dependencies. `quick-xml` 0.42.0 was already resolved transitively; the adapter now pins it directly. Its MIT notice is retained in the [installer notices](../licenses/THIRD-PARTY-NOTICES.txt).

Import requires UTF-8, one `workout_file`, an explicit `sportType` of `bike`, a name and one workout container. It accepts these timed elements:

| Element | Internal meaning |
| --- | --- |
| `SteadyState` with `Duration`, `Power` | Timed FTP-relative power point |
| `FreeRide` with `Duration` | Timed open step, never manual-ended |
| `Warmup`, `Cooldown`, `Ramp` with `Duration`, `PowerLow`, `PowerHigh` | Linear ramp from `PowerLow` to `PowerHigh`, including descending endpoints |
| `IntervalsT` with `Repeat`, `OnDuration`, `OffDuration`, `OnPower`, `OffPower` | Finite repeat of two timed FTP-relative points |

`Cadence` is accepted as an integer point on single steps. The meaning of on/rest cadence combinations on `IntervalsT` is not established here, so those attributes are rejected. `author` and `description` are recognized metadata and returned as omission notices when nonempty. They are never silently persisted into another field. XML comments carry no workout instructions and are ignored.

The [pinned community reference](https://github.com/h4l/zwift-workout-file-reference/blob/5856ea772f74611aea642fa99b32e358a3c2b7c0/zwift_workout_file_tag_reference.md) is an observed format reference, not an official complete schema or receiver specification. It was inspected through GitHub's contents API when browser retrieval failed. No vendor workout catalog or reference text is copied. All fixtures are original project material. Tag/intensity display categories outside the internal model are not a promise of visual round trips.

## Workout cues

A timed interval can contain a child such as `<textevent timeoffset="5.125" message="Relax your shoulders"/>`. The offset is measured in seconds from interval start, with millisecond precision. Zero means interval entry. The offset must precede the end of the interval. Cue text must contain a non-whitespace character and fit within 512 Unicode characters. The core permits 16 cues per step, 256 authored cues per workout, and 8,192 cue firings after repeat expansion.

On an `IntervalsT` block, the offset runs from the start of the entire block. For two repetitions of 20 seconds on and 40 seconds off, an offset of 65 seconds belongs five seconds into the second work interval. A cue on a boundary belongs to the interval beginning there. Import expands a block containing cues into individual intervals and reports that change in the preview. Blocks without cues retain their editable repeat structure. During export, a cue authored on a repeated step is written once per occurrence.

In the workout builder, open **More options** on an interval to add a cue, edit its text or timing, or remove it. Choose **On interval start** or enter an offset in seconds for a timed interval. Saving the workout and restoring a backup preserve these values in the existing workout revision.

On Ride, each fired cue appears in a silent banner for ten seconds of active workout time, including across interval changes. Pausing freezes the timer. The banner clears when the workout ends, allows clicks through to the underlying controls, and remains available when the workout progress panel is hidden. An optional ZWO `duration` that differs from ten seconds generates an import notice.

## Precision and rejection

Seconds map exactly to integer milliseconds. FTP fractions map exactly to integer basis points, with 1.0 representing 100% FTP. Trailing decimal zeroes are accepted; excess meaningful precision, signs, scientific notation, nonfinite values and overflow are rejected. Import does not silently approximate common higher-precision floats. A future approximate import requires its own preview and approval path.

The XML input is limited to the core's 1 MiB document budget. Streaming parsing allows only the declared structure, bounds cue and node counts, and uses the core repeat-count limit before expanding a block with cues. The resulting recipe goes through core validation. Invalid UTF-8/XML characters, bad closing tags/comments, duplicate attributes, duplicate containers/metadata, unsupported namespaces/attributes/elements and unknown nested step instructions fail. DTDs, custom/external entities and processing instructions are rejected. Only predefined/numeric references are decoded in text. There is no external resolver or network/file access in the codec.

HR, distance ends, manual advance, conditional controls, FTP overrides, arbitrary scripts and distance-based cue offsets are outside the import subset and fail explicitly. An unrecognized attribute can change execution, so the decoder never discards it as harmless metadata.

## Export proposals

`encode` accepts an authored recipe for exact relative/open steps, or an immutable resolved plan when power conversion needs fixed athlete values and a selected point. It returns proposed XML plus notices. The desktop shows every notice and requires explicit acceptance before applying changes. Portable fixed relative targets and ramps need no FTP setting and do not receive an invented athlete snapshot.

Timed relative power points and relative ramp endpoints preserve their basis. Finite repeats flatten into ordered occurrences, with a notice about lost editable repeat structure. The output is bounded to the core authored-node ceiling and 1 MiB so it stays within this decoder's declared subset. This is an adapter bound, not a claimed receiver capacity.

Absolute/zone/range power requires the saved FTP and becomes a relative point or ramp. A range uses the resolved, explicitly selected setpoint. Its notice identifies the authored step, expanded occurrence and power field, reports a numeric error bound at the selected FTP, and warns that a different receiving FTP changes the watts. Point error is the ceiling of the exact rational milliwatt difference. Absolute ramps report the larger endpoint bound plus one milliwatt for interpolation. No value is clamped into the supported relative target range.

The exporter writes workout cue text, offsets, and a ten-second display duration on each interval, escaping XML attribute characters and whitespace. Export fails if flattening would exceed the 256 authored cues accepted on reimport. Labels and notes produce separate omission notices per occurrence. Cadence points are preserved; cadence ranges, HR targets and distance/manual ends are rejected rather than weakened. The original workout stays unchanged locally. The preview separates the resolved band and selected point, removed permitted range, and numeric conversion error. These changes are not marked lossless and cannot be written without explicit notice acceptance.

## Desktop file workflow

Only native open/save dialogs provide paths. IPC carries preview/revision IDs, workout identity and acceptance flags, never frontend filesystem paths. Import reads at most the document budget plus one byte on a blocking worker, rejects nonregular/malformed/oversized inputs, validates the internal JSON size, and stores only a transient immutable preview. No workout is saved before approval. Import commits through the existing workout writer; a failed storage attempt retains the exact revision/document for retry even if the original file later changes.

Export displays the proposed file units, targets and ordered repeat description. Conversion requiring athlete values reuses the same native resolver as workout preparation. The frozen XML and notices are held together in one transient native slot. Applying an export first verifies identity and consent, opens a native save dialog, checks the current preview again after selection, and uses the existing atomic file writer. Cancelling the save dialog retains the preview. Wrong IDs, missing approval, extension errors and write failures do not replace an existing destination. A profile edit after review does not change the frozen file bytes. Library import completion reloads the latest page. No transfer request acquires a trainer or activates a workout.

## Evidence and remaining gates

Native tests pin original intervals, repeated occurrence order, relative basis, ascending/descending ramps, cadence, timed FreeRide, XML escapes, metadata notices, unsupported semantic attributes, malformed/XXE input, UTF-8, number precision/overflow and byte/node/repeat boundaries. Export tests assert literal XML and numeric conversion bounds instead of relying only on the inverse decoder. An independently parsed original XML fixture is byte-equal to actual encoder output in the native test. Python's standard ElementTree parser independently verifies that fixture's cycling sport, escaped name, duration and endpoints. Python is not a runtime dependency or shipped infrastructure.

This is syntax and declared-mapping evidence. It is not proof that Zwift or another receiver executes an imported/exported workout as intended. #41 remains open for packaged native-dialog verification and declared receiver checks. Pure/native-helper tests and isolated UI fixtures do not establish those gates. FIT Workout is separate work under #42 and follows the [official workout reference](https://developer.garmin.com/fit/articles/file-types/workout.html); no FIT functionality is inferred from this ZWO adapter.

## Native acceptance update, 2026-10-18

The representative packaged open/save, notice-approval and actual exported-file checks now pass in an isolated app copy with disposable storage. The [native acceptance record](stage-2-native-acceptance.md) describes the exact fixture, cancellation/retry, independent output comparison and native Guidance/history run. Earlier entries describing packaged dialogs as untested are historical. External receiver acceptance and physical trainer acceptance remain open; this does not establish compatibility with Garmin, Zwift or another receiver.
