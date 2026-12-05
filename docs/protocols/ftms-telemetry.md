# Stage 0 FTMS telemetry contract

The core decoder and assembler read FTMS Indoor Bike Data. The supported fields are instantaneous power, instantaneous speed, instantaneous cadence, and total distance.

## Pinned primary references

- **FTMS v1.0.1, revision date 2024-10-01:** [catalog](https://www.bluetooth.com/specifications/specs/fitness-machine-service-1-0-1/) and [full HTML](https://www.bluetooth.com/specifications/specs/html/?src=ftms-v1-0-1_1756429637%2FFTMS_v1.0.1%2Fout%2Fen%2Findex-en.html). Read the full document through its public HTML page. Relevant sections: 1.7 (byte order), 4/Table 4.1 (properties), 4.1 (records), 4.3 (features), 4.9/Table 4.10 (Indoor Bike Data), 4.18 (time-sensitive data), 4.19 and Appendix 1 (multi-notification records). Its version history incorporates errata 9555, 10187, 10194, 16264, 16265, 18751, 18972, 22596 and 23316. The reviewed catalog did not list a separate mandatory erratum; this is not a claim that every future errata publication has been checked.
- **GATT Specification Supplement, version date 2026-09-09:** [official PDF](https://btprodspecificationrefs.blob.core.windows.net/gatt-specification-supplement/GATT_Specification_Supplement.pdf), section 3.139, Tables 3.231–3.232, printed pages 125–127. Retrieved PDF SHA-256: `34ad6b5f2e48c29759c2ef17f01502cb60080aff5d213712a6f581c56c9150b8`. The URL is mutable: check the version/checksum before assuming a later download is identical.
- **Official GSS YAML cross-check:** [Indoor Bike Data at immutable SIG repository revision](https://bitbucket.org/bluetooth-SIG/public/src/df10f6ce54e088c3410960f5436e4eac3e6895a2/gss/org.bluetooth.characteristic.indoor_bike_data.yaml). File SHA-256: `997d4a37f0e103d777bda3573ac4dd229fcc230f37794ba28304cc776a2d14d3`. Its field sizes agree with the reviewed PDF. This defines the initial wire layout rather than an unpinned third-party parser.
- **Assigned Numbers, version date 2023-12-27:** [official snapshot](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Assigned_Numbers/out/en/index-en.html), sections 3.4 and 3.8. Used to confirm the established UUIDs below; not presented as the newest complete registry.
- **FTMS.TS.p6, revision date 2024-10-08:** [official test suite](https://files.bluetooth.com/wp-content/uploads/dlm_uploads/2024/10/FTMS.TS_.p6.pdf), complete-record case FTMS/SR/CN/BV-55-C, power case BV-60-C, elapsed/link-loss case BV-65-C and section 4.6.6. These inform our own tests; this work is not Bluetooth qualification.

Source files were read outside the repository and are not vendored or relicensed as MIT. Tables below summarize wire facts and project behavior in our own words. Synthetic bytes are independently authored examples, not copied SIG tests or trainer captures. Refresh the sources at the implementation/release gate if their content changes.

## Discovery and feature checks

| Identity | UUID | Stage 0 behavior |
| --- | --- | --- |
| Fitness Machine Service | `0x1826` | Discover the actual service; product name is not a protocol discriminator |
| Fitness Machine Feature | `0x2ACC` | Read the two little-endian 32-bit feature bitfields, eight bytes total |
| Indoor Bike Data | `0x2AD2` | Require Notify and subscribe using the platform API |
| Client Characteristic Configuration | `0x2902` | Notification configuration handled by the platform adapter |
| Fitness Machine Control Point | `0x2AD9` | No command writes in Stage 0 |
| Fitness Machine Status | `0x2ADA` | Optional inventory; not required for live watts |
| Supported Power Range | `0x2AD8` | Optional inventory for later control; not required for power measurement |

The first feature bitfield's bit 14 (`0x00004000`) advertises power measurement. Target-power support is a different bitfield and is not a telemetry prerequisite. Flags inside each notification govern actual field presence; an advertised capability does not make a missing field present. Report feature/payload contradictions as diagnostics rather than guessing offsets. An absent or unreadable feature characteristic is a device-conformance diagnostic.

Notification setup may write the CCCD through the platform API. The Stage 0 ban on trainer writes means no Control Point commands, resistance changes or ERG requests; it does not forbid the subscription configuration needed to receive telemetry.

## Indoor Bike Data field matrix

All multibyte fields use little endian. Fields occur in the following order, with no padding. Flags occupy two bytes. Bits 1–12 include their associated fields when set; bit 0 has the opposite presence rule for speed.

| Order / flag | Field | Wire type / bytes when present | Interpretation for the initial subset |
| --- | --- | --- | --- |
| First, always | Flags | 16 bits / 2 | Bit 0 = More Data; bits 13–15 are reserved |
| Bit 0 **clear** | Instantaneous speed | unsigned 16 / 2 | Raw × 0.01 km/h; divide km/h by 3.6 for m/s |
| Bit 1 | Average speed | unsigned 16 / 2 | Raw × 0.01 km/h; separate from current speed |
| Bit 2 | Instantaneous cadence | unsigned 16 / 2 | Raw × 0.5 rpm; retain half revolutions |
| Bit 3 | Average cadence | unsigned 16 / 2 | Raw × 0.5 rpm; separate from current cadence |
| Bit 4 | Total distance | unsigned 24 / 3 | Meters; widen safely before assembling bytes |
| Bit 5 | Resistance level | unsigned 8 / **1** | Skip one byte; do not expose a normalized resistance value in Stage 0 |
| Bit 6 | Instantaneous power | signed 16 / 2 | Watts, scale 1; this is the required PoC value |
| Bit 7 | Average power | signed 16 / 2 | Watts, scale 1; never substitute for instantaneous power |
| Bit 8 | Energy group | unsigned 16 + unsigned 16 + unsigned 8 / **5** | Total kcal, kcal/hour, kcal/minute; all three travel together |
| Bit 9 | Heart rate | unsigned 8 / 1 | bpm; this is not the separate BLE Heart Rate Service |
| Bit 10 | Metabolic equivalent | unsigned 8 / 1 | Raw × 0.1 MET |
| Bit 11 | Elapsed time | unsigned 16 / 2 | Device session seconds; not our authoritative clock |
| Bit 12 | Remaining time | unsigned 16 / 2 | Device session seconds remaining |

Basis: FTMS Table 4.10 supplies presence/capability relationships; GSS Tables 3.231–3.232 supply sizes, signedness and units. Optional fields before **and after** power must be walked and bounds-checked. A valid power field followed by a truncated energy group is still a malformed notification.

The reviewed GSS specifies one-byte resistance in both PDF and YAML; checked SIG YAML snapshots from January 2024 and January 2025 also use that size. Do not infer a two-byte field from the separately defined resistance-control command. The resistance description's decimal exponent and its stated unit are inconsistent; Stage 0 needs only the agreed byte length and will not normalize this value. A different observed device layout requires a narrowly evidenced compatibility rule and regression fixtures, never heuristic shifting until the watts look plausible.

The instantaneous-power sections define no special unavailable sentinel. Preserve signed values, including negative values and the signed limits, at the wire boundary. Do not import a sentinel rule from another characteristic. Missing bit 6 means absent power, not zero. Energy explicitly uses unavailable values `0xFFFF`, `0xFFFF`, `0xFF` for its three respective fields; this does not change its five-byte width or make adjacent power unavailable.

## Notification parsing and record assembly

**Specification facts:** a record contains data from the same sampling period (FTMS 4.1). A single-notification record has More Data clear. A split record has More Data set in every non-final notification and clear in its final notification (4.19/Appendix 1). Each notification has its own Flags and selected fields. Instantaneous speed appears only in the final notification (4.9.1.2). Power may appear in an earlier notification. FTMS supplies neither a record sequence number nor an absolute measurement timestamp (4.18). Its typical one-second notification interval is guidance, not a guaranteed device rate.

**Record assembly policy**

1. Parse each notification independently using its own flags; validate its complete declared payload before accepting any field. Return typed optional values and More Data. Never concatenate notification byte arrays or carry a partial field into the next notification.
2. A small core-owned pending record combines valid field updates until More Data is clear. Retain each field's native receive timestamp. Publish instantaneous power from the completed record only if that record supplied it; a later speed-only record must not renew the freshness of earlier power.
3. Initially bound a pending record to 16 notifications and three seconds from its first notification, using the injected monotonic clock. These are application safeguards, not SIG limits; validate against the D100 and adjust with evidence. A bound exceeded discards pending fields and emits a diagnostic. After discard, ignore remaining continuation notifications through the next terminator so an orphan tail is not published as a complete record.
4. On malformed data within a pending record, invalidate the record and drain through a valid terminator; on disconnect, subscription disposal or generation change, discard pending state. An old-generation terminator cannot complete a new connection's record. A duplicate field within a pending record is diagnosed; reject that record rather than silently inventing a merge rule. This is a conservative initial subset, not a claim that the standard explicitly prohibits duplication.
5. For the pinned layout, length must exactly equal the flags-derived length. Initial policy rejects unknown reserved flags as an unsupported layout and extra bytes as a layout mismatch. These are deliberately strict subset policies, not blanket claims about what future Bluetooth receivers must reject. Any relaxed compatibility policy needs a documented fixture and cannot guess field sizes.
6. Freshness and physical plausibility remain separate from syntax. A valid signed watt value is not automatically realistic riding data. Preserve source values and report quality concerns without clamping or substituting old values. No sequence number means undetected notification loss cannot be ruled out; do not claim record assembly proves every expected field arrived.

BLE discovery, subscription, scheduling and receipt timestamps remain outside the protocol parser. The core consumes explicit bytes/events/time; React receives normalized values/status and does not reimplement the byte layout.

## Independently authored fixture plan

Hex is a complete characteristic value, excluding ATT headers. The fixtures document the power-subset decoder and field offsets. Normal speed is 30 km/h (`3000` on wire); reference power is 183 W.

| ID | Notification hex | Expected result |
| --- | --- | --- |
| P01 | `40 00 B8 0B B7 00` | Final record; speed 30 km/h; instantaneous power 183 W |
| P02 | `00 00 B8 0B` | Final record; instantaneous power absent |
| P03 | `40 00 B8 0B 00 00` | Measured zero watts, distinct from P02 |
| P04 | `40 00 B8 0B EC FF` | Signed power −20 W |
| P05 | `40 00 B8 0B 00 80` | Signed power −32768 W; syntax valid, physical quality assessed separately |
| P06 | `40 00 B8 0B FF 7F` | Signed power 32767 W; no invented power-unavailable sentinel |
| P07 | `80 00 B8 0B B7 00` | Average power 183 W, instantaneous power absent |
| P08 | `54 00 B8 0B B1 00 56 34 12 B7 00` | Cadence 88.5 rpm, distance 1193046 m, instantaneous power 183 W; verifies shifted offset and unsigned 24-bit width |
| P09 | `60 00 B8 0B 07 B7 00` | One-byte raw resistance 7 skipped; power remains 183 W |
| P10 | `40 1F B8 0B B7 00 FF FF FF FF FF 8E 23 12 00 3C 00` | Power 183 W; full energy-unavailable group skipped; HR 142, MET 3.5, elapsed 18 s, remaining 60 s |
| P11 | `41 00 B7 00` | Valid non-final notification with power 183 W and no speed; do not publish a completed record yet |
| P12 | empty, then `40` | Separate notifications both fail: incomplete two-byte flags; never join them |
| P13 | `40 00 B8` | Truncated mandatory speed; no values accepted |
| P14 | `40 00 B8 0B B7` | Truncated power; structured error, no panic |
| P15 | `50 00 B8 0B 56 34` | Declared distance and power truncated; reject rather than treating distance bytes as watts |
| P16 | `40 01 B8 0B B7 00 01 00` | Power itself is present, but energy group is truncated: reject entire notification |
| P17 | `40 00 B8 0B B7 00 00` | Extra byte: layout mismatch under the initial strict policy |
| P18 | `40 20 B8 0B B7 00` | Reserved bit 13: unsupported-layout diagnostic under the initial policy |
| P19 | `60 00 B8 0B 07 00 B7 00` | Two-byte-resistance-shaped payload has an extra byte under the pinned layout; no heuristic watt extraction |

Additional systematic coverage when implementing: each optional flag alone, combinations of fields before power, all fields with suitable negotiated MTU, every truncation boundary, every reserved flag, and arbitrary byte arrays. Test generation must derive cases from the reviewed field matrix, while hand-authored expected values above provide independent checks.

| Scenario | Inputs / events | Required behavior |
| --- | --- | --- |
| Two-part record | `45 00 B1 00 B7 00`, then `10 08 B8 0B 56 34 12 12 00` | First part holds cadence 88.5/power 183; final part adds speed/distance/elapsed; publish one record with power timestamp from the first part |
| Power in final part | `05 00 B1 00`, then P01 | Publish one completed record; no speed expected in first part |
| Abandoned partial | P11, then three seconds pass without a terminator | Discard pending fields and report timeout; no completed record |
| Lost link / late callback | P11 in generation A; disconnect; reconnect as B; final part tagged A | Discard A state and ignore the late callback; no cross-connection assembly |
| Malformed continuation | P11; malformed notification; valid final part | Discard/drain record, including its otherwise valid earlier power |
| Lost freshness | Complete P01; later complete P02 | Earlier power is not re-timestamped; eventually show stale/missing according to the freshness policy |
| Repeated power | P11, another P11, final part | Duplicate-field diagnostic; record rejected under the initial policy |
| Resource bound | More than 16 continuation notifications, or a pending record beyond three seconds | Bounded state, diagnostic and drain through terminator; next new record recovers |
| Clock determinism | Same payloads/generations/times replayed twice | Identical record outputs and quality transitions without OS Bluetooth or wall-clock dependencies |

## Evidenced declared-prefix compatibility (Stage 0 implementation)

The default standalone decoder remains strict. An explicit generic `NotificationLayout::DeclaredPrefix { flags, packet_length }` permits only the validated standard prefix for that exact flag/total-length pair; it does not reinterpret offsets, relax truncation/reserved-bit checks, or decode undeclared fields. The assembler receives this immutable policy for a connection. The host reselects it from read-only manufacturer/model/firmware on every connection; unknown identities or versions use `Standard`.

The first profile is DECATHLON / model 355194 / firmware 0.108, flags `0x0040`, length 16. [Physical evidence](../hardware/d100.md) correlates all 260 declared FTMS power fields with the same trainer's separate Cycling Power measurement path. This establishes the field interpretation, not calibrated accuracy. Production values continue through FTMS, not a Cycling Power fallback.

Regression fixture P20 is **synthetic**, derived only from the observed frame shape: `40 00 B8 0B B7 00 66 08 00 00 00 00 1C 00 E8 03`. Standard decoding rejects its length; the exact opted-in policy yields 183 W. Tests cover all shorter lengths (only a conforming six-byte notification is also valid), a seventeenth byte, mismatched flags, RFU bits, signed boundaries and reset/reconnect to a strict peer. No raw personal ride series is included.

## Declared secondary telemetry

Implemented 2026-10-08. Re-fetched the pinned official Indoor Bike Data YAML above; SHA-256 remains `997d4a37f0e103d777bda3573ac4dd229fcc230f37794ba28304cc776a2d14d3`. The public FTMS HTML wrapper now redirects to a generic page; implementation uses the already reviewed field/assembly contract and the verified immutable YAML, not a replacement third-party definition.

The existing decoder now exposes optional speed (m/s, raw / 360), cadence (rpm, raw / 2) and cumulative device distance (u24 widened to u32 meters). Average fields are validated/skipped and never substituted. No unavailability sentinel is invented for these fields. Zero remains a reported value; absent flags remain missing. The declared-prefix compatibility path exposes only those fields actually declared by flags: D100's undeclared tail supplies neither cadence nor distance.

`RecordOutcome::Complete` now returns an `IndoorBikeRecord` containing power and the three secondary fields. Each field retains the timestamp of its own notification. Secondary `MetricSample` uses the existing domain `Quality`: trainer speed/distance are indoor estimates; declared cadence is a device measurement, with source eligibility handled by core source selection. Its freshness check expires at three seconds and rejects queries before receipt. A later complete record omitting a field does not contain or refresh the old field. The core power session uses the power field. Capture uses the decoded record for source selection.

Multipart validation also rejects clocks moving backwards relative to the previous part, including a regression that remains later than the first part. Duplicate fields, malformed continuation, timeout and resource-limit handling still reject/drain the entire record. Session reconnect resets assembly as before. Core source selection applies distance baselines before accumulating distance into the recording.

Three added tests cover scale/boundary/all-field layouts, distinct timestamps/freshness and missing subsequent values, plus secondary-record rejection/recovery. Existing 8,192 flag combinations now verify secondary-field presence as well as lengths/truncation, and D100-prefix fixtures assert unknown-tail exclusion. Total 55 workspace Rust tests pass. This is protocol implementation evidence; real trainer/sensor support and live dashboard display remain separate acceptance gates.
