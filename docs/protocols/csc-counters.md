# CSC and Cycling Power counter derivation

Core code parses counters and derives metrics. The desktop stores wheel circumference per device.

Primary references: [CSC 1.0 catalog](https://www.bluetooth.com/specifications/specs/cycling-speed-and-cadence-service-1-0/), [adopted CSC 1.0 HTML](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/CSCS_v1.0/out/en/index-en.html), sections 3.1.1.2–3 (2012-08-21), and [CPS 1.1 PDF](https://www.bluetooth.org/DocMan/handlers/DownloadDoc.ashx?doc_id=412770), sections 3.2.1.5–6. Mandatory erratum 23224 concerns conformance, not these encodings. No qualification claim.

CSC 0x2A5B field layout cross-checked against [official SIG YAML at immutable revision df10f6ce54e088c3410960f5436e4eac3e6895a2](https://bitbucket.org/bluetooth-SIG/public/src/df10f6ce54e088c3410960f5436e4eac3e6895a2/gss/org.bluetooth.characteristic.csc_measurement.yaml), SHA-256 `c8ab23334e4a378cf5aaad8c9f7f3dbe141de36fdd3dc388c85e916716f42d85`. No specification or third-party parser is vendored; fixtures are hand-authored.

| Input | Count | Event time |
| --- | --- | --- |
| CSC wheel | u32; may decrease when reversing; must not roll over | u16, 1/1024 s; wraps at 64 s |
| CPS wheel | u32; may decrease when reversing; must not roll over | u16, 1/2048 s; wraps at 32 s |
| Either crank | u16; intended to roll over | u16, 1/1024 s; wraps at 64 s |

CSC flags select wheel (6 bytes) and crank (4 bytes); bits 2–7 are reserved. Exact length is checked before indexing. Missing optional fields are absent, not zero. The host must route only present readings to their own source/channel tracker and preserve native receive time and connection generation.

One shared `CounterTracker` derives revolutions/second from count delta divided by sensor event-time delta. Cadence is multiplied by 60; wheel speed/distance require explicitly configured millimeters. CSC and CPS wheel time scales differ. Reverse/decreasing wheel counts, zero time with changed counters, implausible rates or a native elapsed interval spanning a full sensor timer period create a gap and new baseline. Application safety limits are 300 rpm crank and 50 wheel revolutions/second; these are conservative implementation bounds, not Bluetooth limits. Crank resets indistinguishable from plausible modular wrap cannot always be detected from these fields alone.

Native receive silence of at least three seconds yields missing values and the next packet establishes a gap baseline. Fresh identical counters retain the last rate until three seconds since change, then indicate `Stopped` with zero; this is an estimate of no observed revolution, not proof of instantaneous physical stillness. A gap remains unavailable until a valid changed pair arrives. Low cadence may temporarily produce the observational zero. Derived wheel speed/distance are estimates based on circumference, not road speed or GPS distance. Repeated packets/snapshots never replay distance deltas. The [source selector](../source-selection.md) applies distance baselines at pauses, gaps, and source changes.

One tracker per channel/source/generation; reconnect clears baseline and rejects old-generation packets. Host timestamps must be monotonic. Circumference accepts 1–10,000 mm (application bound), has no default, and changing it clears the baseline. Earlier returned distance deltas are immutable. The SQLite writer stores and removes the preference in `device_settings`.

Verification: two CSC tests exercise all flag layouts/lengths/reserved flags and byte offsets; six shared-counter tests cover units, duplicate distance, wrap/decrease, silence/stop, invalid deltas/reset, reconnect, missing/changed circumference and full-period ambiguity. One host test upgrades a real schema-1 file, preserves its activity, reopens the stored circumference and removes it persistently. This does not establish real-device cadence/speed accuracy.
