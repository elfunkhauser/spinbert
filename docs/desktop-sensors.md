# Desktop measurement connections — S1-05

Implemented locally, 2026-10-08. This adds host/API support; the dashboard/role picker is S1-10, source eligibility and recording aggregation are S1-07. No trainer control or new physical-device support claim.

## Boundaries and identity

The existing `BleTransport` owns one adapter and a map of active peripheral connections. Scanning advertises interest in FTMS, Heart Rate, Cycling Power and CSC; connection-time service/characteristic UUID pairs and Notify properties determine actual subscriptions. Device names do not choose parsers. A trainer may simultaneously expose FTMS/CPS/HR/CSC; each characteristic remains a distinct measurement channel, never summed or silently merged.

`SensorHub` owns native u64 generations per opaque host device ID, closed-generation callback rejection, bounded parsed latest measurements, device status and protocol diagnostics. At most eight accepting/pending devices and 128 remembered IDs are allowed per app runtime. Native device IDs are opaque and stable across launches on the same installation while the platform peripheral identifier stays the same. The host retains up to 128 known device selections across scans, but returns only current observations as scan results. On macOS, current observations include peripherals retrieved from the system-connected list by a supported service, even without advertisements. Retrieval supplies a discovery hint and native handle; service discovery and notification subscription still determine connection success. A newly discovered handle is consumed by its first connect without another scan; disconnect or a failed attempt requires rediscovery. Retaining a selection does not establish that an absent or sleeping sensor is currently reachable. Source IDs stored in an activity distinguish device, channel and connection generation.

The existing core Session still owns the selected trainer's FTMS assembly and power projection. Its legacy UI generation is separate from per-device transport generations; device ID plus transport generation gate callbacks before mapping into that projection. Completed FTMS records enter the hub without a second parse. HRS/CPS/CSC call their existing pure Rust parsers directly; packet receive timestamps and optional fields remain intact. No DB work or Bluetooth await occurs under the synchronous measurement-state lock.

A malformed measurement increments only its device protocol diagnostics and never refreshes the previous channel timestamp. Omitted fields are not manufactured. `reportedRoles` is diagnostic capability evidence from parsed channels, not selected or necessarily fresh/eligible metrics. Wheel-derived speed/distance still require circumference and baselines in S1-07. `lastReceivedAtMs` is a per-device diagnostic aggregate, not the freshness timestamp of every field.

## Commands and disposal

The existing typed TypeScript client now exposes `connectSensor(deviceId)`, `disconnectSensor(deviceId)` and `sensorStatuses()`. Status includes connecting/connected state, generation, subscribed protocols, observed roles, latest receipt and safe Bluetooth/protocol diagnostics. Numeric clock/generation/diagnostic counters cross IPC as strings. Errors from a failed request are returned to that caller; connection/loss errors carry the affected device identity in host events.

`connect_device` selects/replaces one FTMS trainer while preserving additional sensor links; additional `connect_sensor` subscriptions cover HRS/CPS/CSC and reject the current trainer identity. One physical peer is connected once and can supply several channels. `disconnect_device` targets the selected trainer; `disconnect_sensor` targets its explicit ID (also usable for the primary). App shutdown's existing runtime disconnect cleans up all peers. A rider-initiated disconnect clears the device’s remembered metric choices.

Each active connection owns its notification/lifecycle task and subscription list. Explicit disconnect invalidates delivery, aborts the producer, requests unsubscribe/disconnect and verifies disconnection; failed native cleanup is returned as an error with its handle retained for retry. Dropping the transport aborts remaining producers; async radio cleanup requires the normal shutdown path. Adapter loss closes each affected connection; loss of one peripheral closes only its channels. Pending/late Connected, measurement and disconnect callbacks cannot resurrect a closed generation. A bounded-queue overflow ends the affected producer/generation with an explicit loss error; closed consumers stop producers.

Subscriptions deduplicate characteristic identities from the backend and reject observable ambiguity (multiple matching service/characteristic entries with distinct metadata). The btleplug API uses UUID pairs and may collapse identical duplicate service instances; no claim of comprehensive instance-handle discrimination is made. Such devices need physical evidence before support. Missing/unsupported Notify capabilities fail explicitly, and partially failed setup requests a disconnect. No Control Point writes; CCCD subscription configuration is permitted telemetry setup.

## Unexpected link loss

After a connected sensor or trainer drops off Bluetooth, the native runtime retries its installation-local device ID for 30 seconds. The waits start at one second, double after each failed attempt, and top out at eight seconds. The ride screen names each device during recovery and shows a manual connection notice when its window expires. A late native connection is discarded. Other sensors keep reporting throughout.

Each attempt gets a fresh connection generation. An explicit connection or disconnect supersedes pending retries. Shutdown and system sleep cancel them. On mobile, backgrounding hands lost links to foreground recovery. A trainer returning through either recovery path supplies telemetry immediately and waits for **Retry trainer control** before requesting ownership. The rider’s confirmation runs the existing control handshake with no starting or previous target. The recording’s pause and resume rules still apply.

## Verification and remaining gates

Seven new Rust host tests cover real parser routing for simultaneous representative FTMS/HRS/CPS/CSC streams, multi-role devices, per-device loss/permission category, old generation/closed callback rejection, backwards channel time, bounded pending devices, exact UUID/Notify selection and observable duplication, queue overflow/consumer disposal, equal generation numbers across different trainer IDs, and individual/all-device disconnect scope. Existing simulator and IPC tests remain green, including native sensor-status IPC. One new JavaScript test checks the typed sensor command contract and preserves existing watcher behavior. Total: 62 workspace Rust tests and five JavaScript tests; workspace Clippy -D warnings, formatting, TypeScript, core isolation and diff checks pass.

Primary backend evidence: [btleplug 0.13.4 source/README](https://docs.rs/crate/btleplug/0.13.4/source/README.md), [changelog](https://docs.rs/crate/btleplug/0.13.4/source/CHANGELOG.md), and the exact local 0.13.4 API inspected for `Characteristic`, `ValueNotification`, Notify and service UUID behavior. Protocol provenance remains in the linked FTMS/HR/CPS/CSC contracts. Automated tests inject host events; they do not emulate the OS Bluetooth stack or prove radio cleanup/capacity.

Pending physical work (S1-16/dashboard integration):

- Scan and connect D100 plus a standard HR strap and available CPS/CSC sensors together; inventory actual advertised/discovered capabilities and native subscriptions.
- Confirm each source's live fields and cadence/speed unit accuracy, with no invented D100 tail values.
- Power off/revoke access to one sensor, confirm trainer/other streams continue, then reconnect without accepting old callbacks.
- Repeat scans and connection changes; verify native producer disposal, unsubscribe and cleanup retry behavior.
- Validate 60-minute recording, source priority/fallback and distance continuity after S1-07/S1-09/S1-10. Windows/Linux native evidence remains separate.
