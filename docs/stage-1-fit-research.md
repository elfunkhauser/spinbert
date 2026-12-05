# S1-12 FIT candidate research

Initial candidate review on 2026-10-08. See the [owner’s release decision](#owner-distribution-decision-on-2026-12-05) for the current gate status.

| Candidate | Declared functionality and license | Remaining checks |
| --- | --- | --- |
| fit-sdk-rust 0.2.1 | Author documents Rust encoder/decoder, profile 21.200, header/file CRC and Apache-2.0. Optional chrono; smallvec/thiserror. | Inspect exact released source/profile generation provenance and dependency notices; test writing Activity from scratch rather than only round-trip examples; mobile compile/size and unsupported values. |
| rustyfit 0.10.3 | Package describes no_std encoder/decoder, protocol v2 and BSD-3-Clause; explicitly identifies Profile.xlsx and official SDK fixtures as separately licensed FIT SDK material. | Investigate how generated profile code inherits/uses restricted material, release contents and distribution obligations before use. Functional compile/encoding checks remain pending. |
| fitparse-rs | Author describes MIT parser; explicitly no writer. Generation consumes Garmin Profile.xlsx. | Only a potential independent verification decoder, not an export solution. Pin exact crate version and review generated-profile/fixture rights before incorporating it. |

Primary sources: [fit-sdk-rust 0.2.1](https://docs.rs/crate/fit-sdk-rust/0.2.1), [rustyfit package](https://docs.rs/crate/rustyfit/latest), [fitparse-rs source/README](https://github.com/stadelmanma/fitparse-rs). Package claims are not independently proven compatibility or legal clearance. The pinned rustyfit 0.10.3 documentation and GitHub page did not open reliably in the web tool; indexed package metadata is preliminary and needs direct verification.

Next: inspect exact published artifacts and applicable notices without vendoring restricted fixtures; compare candidate Activity writing, signed/missing/quantized fields, timers/laps, CRC and profile coverage; test independent decoding with reviewed tooling; review mobile compilation and binary/dependency impact. Record a distribution/provenance decision or a precise unresolved blocker. Do not substitute CSV for mandatory FIT. Unresolved FIT work does not prevent independent lifecycle/storage/sensor implementation, but still prevents Stage 1 FIT acceptance.

## Exact artifact review on 2026-10-09

The published archives were inspected in temporary storage, including normalized/original manifests, licenses, source headers and codec paths. [Artifact evidence](planning/fit-candidate-artifacts.json) records release hashes and source commits. No library was installed in the project, no candidate codec was executed, and no SDK/profile/fixture was copied into the repository. This is source inspection, not a compilation, interoperability or legal-clearance result.

### Technical comparison

| Requirement | fit-sdk-rust 0.2.1 | rustyfit 0.10.3 | fitparser 0.10.0 |
| --- | --- | --- | --- |
| Encoder / decoder | Both; typed messages can be constructed directly | Both; message model and buffered/streaming writers | Decoder only |
| Header/file CRC | Explicit implementation in encoder and integrity checker | Explicit implementation in encoder and decoder | Decoder CRC implementation |
| Profile | Generated 21.200 tables; source header names Garmin Profile.xlsx | Generated 21.214 profile; generator origin documented | Generated profile tables; README documents Profile.xlsx input |
| Activity messages | Published profile includes file/session/lap/record/event/activity definitions | Published profile contains corresponding definitions | Suitable in principle for independent message verification |
| Missing/invalid values | Invalid sentinel support; integer-valued physical fields are rounded and out-of-range/non-finite physical values can become invalid | Typed FIT base values and message validation; application must map absence and ranges explicitly | Reads invalid/profile values; not a writer |
| Portability | Uses std; default chrono feature can be disabled | no_std plus alloc, embedded-io Write/Seek; mobile host supplies allocation and I/O | std, chrono, nom and serde |
| Toolchain | Rust 1.75 minimum | Rust 1.93 minimum; below our pinned 1.99.0 | Exact artifact has no rust-version declaration |
| Runtime dependency declarations | smallvec, thiserror; optional chrono | embedded-io 0.7.1; optional serde | chrono, nom 8, serde |
| Mobile compilation / output compatibility | Not run | Not run; no_std is not physical mobile acceptance | Not run |

The declared direct runtime licenses checked separately were MIT OR Apache-2.0 for embedded-io 0.7.1 and smallvec 1.15.1. This is not a complete resolved dependency/notice audit. fit-sdk-rust's published lockfile resolves thiserror 2.0.18; its transitive procedural-macro chain still needs the actual selected lockfile review before incorporation. Package lockfiles do not determine a future consuming project's resolution.

**Technical recommendation: rustyfit 0.10.3**, with serde disabled unless a concrete need arises. It covers writing and reading, has a small default dependency surface and avoids a mobile-incompatible native runtime. Its source declares a newer profile than the alternative. The version is a candidate pin, not an added dependency. There is no benchmark, binary-size result or claim that it correctly exports our activities yet.

Primary references: [RustyFIT exact release README](https://docs.rs/crate/rustyfit/0.10.3/source/README.md), [RustyFIT exact encoder](https://docs.rs/crate/rustyfit/0.10.3/source/src/encoder/mod.rs), [fit-sdk-rust exact encoder](https://docs.rs/crate/fit-sdk-rust/0.2.1/source/src/encoder.rs), [fit-sdk-rust generated profile](https://docs.rs/crate/fit-sdk-rust/0.2.1/source/src/profile/generated/messages.rs), [fitparser release](https://docs.rs/crate/fitparser/0.10.0).

### Distribution finding

RustyFIT's release includes BSD-3-Clause and FIT SDK license files. Its README distinguishes its library from Garmin's generation input and official fixtures and explicitly directs users to applicable FIT terms. The inspected release does not ship Profile.xlsx or official SDK test fixtures, but it does ship generated Rust profile code. fit-sdk-rust includes Apache-2.0 and generated tables with a header identifying Garmin Profile.xlsx as input; omitting the spreadsheet does not by itself establish the generated tables' distribution rights. fitparser has the same generated-profile question and cannot solve encoding.

The [official Garmin SDK license](https://github.com/garmin/fit-javascript-sdk/blob/main/LICENSE.txt), retrieved on 2026-10-09 and marked October 12, 2022, grants conditional rights and contains separate distribution restrictions. Its SHA-256 was `6cc7ff94b5afc8c3a2b14aeb3e90da97a9fb6c8d40644304da94df5cf56428cf`. This document is evidence of the SDK's terms. It does not establish that every independent FIT implementation is governed by those terms, or that the candidate's author lacks redistribution rights.

### Functional checks for S1-13

S1-13 must construct an Activity from synthetic canonical saved facts, rather than only decode/re-encode an existing file. Verify file identity, cycling/indoor session, lap/session/activity totals, timer stop/start events and source metadata. Keep timestamp anchoring, partial-bin combination, missing fields, signed power not representable in an unsigned FIT field, quantization and invalid sentinels explicit in the adapter. Record conversion diagnostics; never manufacture distance or GPS. Validate header/file CRC and message values with a separately reviewed decoder. Atomic export failure must leave existing output and activity data intact.

Use portable Rust for the adapter and OS-specific file selection/writes in the host. No FIT schema enters the internal domain. Desktop tests precede actual iOS/Android compilation and compatibility tests; those future checks are not inferred from no_std.

## Owner decision on 2026-10-09

The owner authorized private Activity export with RustyFIT 0.10.3 and independent decoder tests, retaining third-party notices. The draft maintainer question was retired without being sent.

Keep the FIT adapter in portable Rust within the desktop library initially, using canonical core summaries. The core remains dependency-free; no new formats crate is created solely for this adapter. Extract for mobile reuse when the mobile binding actually needs it.

## Owner distribution decision on 2026-12-05

The owner approved distributing RustyFIT and fitparser with their generated profiles in Spinbert’s open-source releases. RustyFIT powers the app’s FIT import and export. fitparser independently decodes FIT files in tests and verification tools. Other open-source FIT projects use the same distribution approach. The published crates widely distribute the tables generated from Garmin’s Profile.xlsx, which are needed for FIT interoperability. This resolves the S1-12 distribution gate and removes it as a blocker for S1-13.

Application of Garmin’s FIT SDK terms to redistribution of the generated tables remains unclear. Revisit the decision if Garmin or a crate author objects.
