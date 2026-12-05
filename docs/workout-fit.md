# FIT Workout adapter

Status: local implementation under #42. Receiving-device compatibility remains open.

## Installed codec

The installed `rustyfit` 0.10.3 is already used for the owner-authorized private FIT Activity implementation. The owner's subsequent authorization to finish Stage 2 includes the planned Workout adapter. This extension uses the same pinned package and retained BSD-3-Clause notice. It adds no official SDK, spreadsheet, generated profile copy or SDK fixture to this repository. The installed README identifies the library grant separately from SDK generation inputs/fixtures and applicable FIT terms. The [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05) resolves the generated-profile distribution gate (#24). No upstream question, agreement acceptance, API application or account integration is performed.

Inspection of the exact installed source confirms `mesgdef::Workout` and `WorkoutStep` conversions into generic messages, typed duration/target constants, custom target bounds, labels/notes and secondary target fields. The existing encoder accepts generic FIT messages. Code existence is not proof of the field's receiving-device behavior. Secondary cadence remains either an explicit proposed omission or a rejection until receiver evidence exists.

The [official workout reference](https://developer.garmin.com/fit/articles/file-types/workout.html) is the mapping reference. Fresh review confirms the required File Id → Workout → Workout Step sequence, zero-based step indices, typed duration values and custom target offsets. Protocol field identifiers are used through the installed package API; no SDK examples or vendor workout catalog are copied. Original fixtures and independent decoder checks are required before support claims.

## Initial conversion contract

The encoder preserves time, representable distance and manual ends; absolute/relative power and HR bounds; bounded repeat order; and supported UTF-8 labels/notes. Exact unit limits are checked before encoding. Zones require a resolved immutable athlete context and become custom bounds. Range export preserves bounds rather than silently replacing them with a point. Cadence/cue omission, repeat flattening, numeric quantization and any ramp staircase produce explicit per-source-step/occurrence notices before a file can be written.

A ramp proposal uses the core's own trajectory sampling, bounded time slices and a reported trajectory-plus-quantization error bound. It is not represented as an exact continuous ramp. Unsupported output sizes, ambiguous zero/offset cases and unrepresentable strings/units must fail clearly. Receiver step limits and actual execution remain separate acceptance gates. File identity is provided explicitly; hardware serial numbers are not harvested for export identity.


## Encoding limits and evidence

Time uses integer milliseconds. Distance uses centimetres and rejects millimetre values that cannot be represented exactly. Absolute power uses the FIT 1000 offset and HR the 100 offset; relative targets remain relative to the receiver's FTP/maximum HR. Both bounds are preserved. Relative fractions and resolved zone bounds round to the nearest whole percent/watt/bpm with explicit notices. Absolute zero watts and resolved HR bounds rounding to zero are rejected because their encoded offset boundary is ambiguous. Workout/step labels and notes reject NUL or more than 254 UTF-8 bytes rather than truncating.

Finite repeats flatten through the existing core occurrence sequence. Ramp export requires a resolved plan, samples the core trajectory at integer midpoint times, and produces constant target steps. The default interval is 1000 ms; callers can explicitly choose a coarser interval. Actual maximum slice length and the power error bound appear in the notice. Odd millisecond slices use the ceiling of half the slice length in that bound. Files exceeding 2048 output steps or 1 MiB fail. These are adapter budgets, not receiving-device capacity claims. Cadence guidance and timed/entry cues produce explicit omission notices.

Eight original-fixture tests decode actual output with the independent fitparser package. They verify required message order, CRC rejection after corruption, target offsets and bounds, exact time/distance units, relative power/HR rounding, UTF-8 text limits, finite repeat order and zero-based indices, immutable zone resolution, invalid identities and unsupported precision. Ramp tests preserve total duration, check decoded targets against trajectory endpoints and enforce the step budget. A regression first reproduced an understated bound for a 1001 ms ramp; the corrected bound covers the actual integer midpoint and whole-watt rounding.

The codec has no file, database or hardware effects. Its bytes and notices are a proposal only. Native file previews, consent and atomic export now use the shared desktop file workflow described below. No FIT file has been sent to a Garmin or other receiver, and no physical trainer test was performed for this slice.


## Strict import subset

FIT workout export omits workout cues and identifies the affected intervals in the conversion preview. A FIT step note has no interval-relative display time. Saved workout revisions retain the complete cue schedule.

Import consumes exactly one checksum-verified FIT Workout file of at most 1 MiB. The streaming decoder retains at most 16 active definitions and 2048 step messages, then validates the resulting recipe through the existing core. It requires one leading workout File Id, one cycling Workout summary and sequential unflagged step indices matching its step count. A single File Creator metadata message may precede the steps. Other message types, chained files and trailing bytes are rejected.

Time, centimetre distance and open duration become time, millimetre distance and manual ends. Custom absolute/relative power and HR preserve both bounds and their basis. Receiving-device zone numbers cannot be resolved without their zone definitions and are rejected. A cadence primary or secondary custom range becomes the core cadence advisory, without inventing an ERG target. Unsupported secondary targets, conditional repeats, mixed target bases, exercise/equipment instructions and unknown semantic fields are rejected.

Finite indexed repeat messages become bounded core repeat nodes. Back references must address an available whole block; forward, self and crossing references fail. Core validation enforces repeat count/depth, expansion, duration and target limits. Repeat labels/notes or extra target instructions are rejected rather than discarded.

File identity and encoder metadata, workout description/subtype/capabilities/source index and step intensity classifications generate explicit omission notices. Step labels/notes remain exact. The installed decoder normalizes string data, so import additionally requires valid UTF-8 without replacement characters and exactly one terminating NUL at the declared field boundary. Padded, unterminated or internally terminated strings are rejected conservatively, including a literal U+FFFD. Duplicate fields, numeric arrays, noncanonical scalar widths/types, compressed timestamp messages and developer fields are also rejected. These restrictions are import limits, not claims that all such FIT files are invalid.

Seven import tests construct original raw protocol messages independently of the application mapping. They verify literal target/end units and bounds, labels/notes, cadence, nested repeat order, omission notices, all truncated prefixes, CRC corruption, chained/trailing bytes, summary/index/order/sport failures, byte/step/expansion budgets and unsupported semantics. Strict field tests cover duplicates, unknown fields, hidden text, replacement characters, arrays and wrong types. One supplemental encode/import check verifies constant recipes; it is not the sole mapping evidence and establishes no receiver acceptance. Driving packaged native file dialogs and receiving-device execution remain open gates.


## Desktop file workflow

The workout library selects FIT or ZWO and uses the same frozen preview, consent, immutable library writer and atomic export path for both. Only native dialogs provide paths. IPC carries the requested format, revision/preview identities and consent. FIT export options carry the sampling interval; ZWO accepts no FIT-only option. The default FIT ramp interval is 1000 ms and the UI offers explicit coarser choices through 60 seconds. The conversion notice gives the actual slice length, count and error; the file is not written before required approval.

Import checks the selected extension, regular-file status and a bounded 1 MiB-plus-one-byte read before decoding. The reviewed recipe is frozen independently of source-file changes and saved only after approval. A storage failure retains the exact revision for retry. Export tries profile-free conversion first, resolving a saved athlete snapshot only when required for zones or ramps. It independently decodes the proposed bytes for the displayed target/end/sequence preview. The native host generates an opaque file serial and current FIT creation time once per preview; it does not use a trainer or athlete identifier. Retry writes exactly the same bytes and identity. Cancellation keeps the preview; errors preserve an existing destination. A mismatched filename extension fails rather than switching formats.

Native tests use disposable files/SQLite to verify FIT source replacement and storage retry, missing consent/stale identity, profile-free custom range export, exact frozen bytes, extension/write failure preservation and a ramp whose frozen FTP survives later profile changes. The independent decoder reads the written file. A message-boundary test rejects missing/misspelled FIT options and extra FIT options on ZWO. Browser checks in an isolated In-App Browser fixture cover the actual components/hooks with mocked IPC: FIT import review/approval/failure/retry/library refresh, coarser ramp selection, FIT export cancellation/retry, ZWO selection/export and visible keyboard focus. Those checks do not exercise an OS file dialog or receiver. No installed app, owner database or physical device was opened.

## Native acceptance update, 2026-10-18

The representative packaged open/save, notice-approval and actual exported-file checks now pass in an isolated app copy with disposable storage. The [native acceptance record](stage-2-native-acceptance.md) describes the exact fixture, cancellation/retry, independent output comparison and native Guidance/history run. Earlier entries describing packaged dialogs as untested are historical. External receiver acceptance and physical trainer acceptance remain open; this does not establish compatibility with Garmin, Zwift or another receiver.
