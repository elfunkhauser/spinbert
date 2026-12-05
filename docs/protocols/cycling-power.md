# Cycling Power Measurement subset

The core decoder reads Cycling Power Measurement bytes.

References: [CPS 1.1 catalog](https://www.bluetooth.com/specifications/specs/cycling-power-service-1-1/), [CPS 1.1 PDF](https://www.bluetooth.org/DocMan/handlers/DownloadDoc.ashx?doc_id=412770), sections 1.7 and 3.2.1; [mandatory erratum 23224](https://www.bluetooth.org/DocMan/handlers/DownloadDoc.ashx?doc_id=572314) concerns conformance section 1.1, not field encoding. No Bluetooth qualification claim is made.

Field layout is cross-checked against [official SIG YAML at immutable revision df10f6ce54e088c3410960f5436e4eac3e6895a2](https://bitbucket.org/bluetooth-SIG/public/src/df10f6ce54e088c3410960f5436e4eac3e6895a2/gss/org.bluetooth.characteristic.cycling_power_measurement.yaml), SHA-256 `8650b2165fb8646eb13db2a96522ec1f7496e4d798c93f589de3351f44dd1d53`. The HTML entry point did not expose the document reliably; the official PDF and downloaded YAML were inspected. Neither specification nor third-party parser code is vendored. Test packets are hand-authored.

Decoded output retains flags, signed watts, optional pedal balance/reference, accumulated torque/source, wheel/crank counters, accumulated energy and offset-compensation indication. Units remain explicit: pedal balance half-percent, torque 1/32 Nm, wheel event 1/2048 s, crank event 1/1024 s, energy kJ. Negative/zero watts and full counter ranges remain wire facts; plausibility is separate. Magnitude pairs, packed angles and dead-spot angles are length-validated/skipped, not exposed or advertised as supported analytics.

Each notification has its own flags and mandatory power. Optional fields may arrive in later notifications; do not concatenate packets or retain omitted fields as newly measured. The host/source pipeline must preserve per-field timestamps, characteristic/source identity and connection generation. Never combine duplicate FTMS/CPS data or sum independent meters automatically; distributed-system feature claims require explicit source policy before representing partial readings as total power.

Strict errors cover short/extra bytes, reserved bits 13–15 and simultaneous force/torque magnitude contexts. Reference/source bits only qualify present fields and add no bytes; offset indication adds no bytes and requests no automatic calibration. See [counter derivation](csc-counters.md), [desktop sensor subscriptions](../desktop-sensors.md), and [source selection](../source-selection.md). No meter calibration, power matching or Vector/Control Point support.

Four tests cover signed extremes and zero, D100-shaped balance notification, optional counter/unit boundaries, later absent fields, skipped-field offsets/truncations, all 8,192 defined-bit flag combinations (including rejected context combinations), reserved bits and arbitrary payload safety. Source identity is never manufactured by the parser: decoded data stays associated with its host event.
