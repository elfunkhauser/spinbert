# Heart Rate Service measurement contract

The core decoder reads Heart Rate Measurement bytes.

Pinned primary source: [Bluetooth SIG Heart Rate Service 1.0](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/HRS_v1.0/out/en/index-en.html), sections 3.1.1.1–3.1.1.4. RR scale is cross-checked against the [official GATT Specification Supplement](https://btprodspecificationrefs.blob.core.windows.net/gatt-specification-supplement/GATT_Specification_Supplement.pdf) Heart Rate Measurement entry: uint16 in 1/1024 s. Specifications are linked, not vendored; fixture bytes are hand-authored for these field rules.

0x2A37: one flags byte, unsigned 8/16-bit bpm (bit 0), optional little-endian uint16 accumulated energy in kJ (bit 3), then one or more little-endian RR values (bit 4). Contact support is bit 2; detected status is bit 1 and only meaningful when supported. Unsupported contact remains distinct from detected/not detected. Preserve raw bpm, including zero and uint16 extremes; eligibility/physical plausibility are separate core source-selection rules. Poor contact never fabricates a zero value.

Reserved bits 5–7, unexplained trailing fields, truncated mandatory/optional fields and partial RR words are explicit errors. Maximum accepted input is an application bound of 512 bytes, limiting allocation to at most 255 RR words; no old 23-byte MTU assumption. Parsing is stateless: optional metadata missing from the next notification is absent, never retained. Unknown future layouts require reviewed support, not offset guessing.

Four tests cover reference 8/16-bit/contact combinations; energy saturation and RR ordering/scales; strict malformed/length/limit behavior; all 32 current flag combinations with prefix probes and arbitrary-byte safety. Energy reset/body sensor location/medical or HRV analysis are excluded. See [desktop sensor subscriptions](../desktop-sensors.md) and [source selection](../source-selection.md).
