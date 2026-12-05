# Device protocols and interoperability

## Support policy

Support is described by protocol, capabilities, firmware, platform and tested behavior. Never equate a device brand with support for every service. D100 is the first acceptance fixture, not the only intended vendor. A watch must actively broadcast standard BLE HR to be a live HR source; vendor cloud availability does not imply Bluetooth broadcasting.

| Protocol | Planned stage | Purpose | Limitations to test |
| --- | --- | --- | --- |
| FTMS | 0 telemetry; 2 control | Smart-trainer telemetry; planned capability-gated power/resistance/slope control | Optional fields, feature/range discovery, indication subscriptions, ownership and procedure failures |
| Heart Rate Service | 1 | HR and optional contact/RR information | 8/16-bit HR, optional fields, missing/contact state; not proprietary watch streaming |
| Cycling Power Service | 1 | External power and optional crank/wheel data | Signed power, flags, optional data, sensor resets and duplicate trainer streams |
| Cycling Speed/Cadence | 1 | Revolution/event counters | Counter wrap, sensor reset, no movement, event time, wheel circumference |
| ANT+ FE-C | [Stage 3 research](licensing.md#ant-fe-c-feasibility) | Alternative trainer transport and control | Requires a compatible ANT radio, an FE-C trainer, and confirmed profile and key licensing |

Primary references: [FTMS service](https://www.bluetooth.com/specifications/specs/fitness-machine-service-1-0-1/), [HR profile](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/HRP_v1.0/out/en/index-en.html), [CSC service](https://www.bluetooth.com/specifications/specs/cycling-speed-and-cadence-service/), [SIG assigned numbers](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Assigned_Numbers/out/en/index-en.html), [ANT+ program notice](https://www.thisisant.com/developer/ant-plus/developer/).

The desktop subscribes to supported sensor measurements. Core decoders cover [Heart Rate](protocols/heart-rate.md), [Cycling Power](protocols/cycling-power.md), and [Cycling Speed and Cadence](protocols/csc-counters.md). See [desktop sensors](desktop-sensors.md) for the host boundary and [source selection](source-selection.md) for eligibility and fallback.

## FTMS design checklist

The [FTMS control contract](protocols/ftms-control.md) separates read-only capability discovery, pure procedure state, native effect dispatch and manual control.

- Stage 0 research and pure power-subset parser are complete: [pinned FTMS rules and fixtures](protocols/ftms-telemetry.md). The [physical D100 inventory](hardware/d100.md) records the original trailing-byte discrepancy on firmware 0.108 and the later confirmed narrow telemetry profile. Live power and Stage 1 recording are verified within the [accepted macOS scope](stage-1-acceptance.md).
- Confirmed GATT identities: service `0x1826`, Indoor Bike Data `0x2AD2`, Fitness Machine Feature `0x2ACC`, Control Point `0x2AD9`, Status `0x2ADA`, Supported Power Range `0x2AD8`.
- Read/observe capabilities instead of assuming a fixed packet layout. Decode optional fields by flags, signedness, scale and length. Each More Data notification has its own flags; speed occurs only in the final part. Follow the linked field matrix and bounded record policy, without concatenating raw notification bytes.
- Stage 0 only needs valid instantaneous power plus freshness. Secondary cadence/speed/distance are optional; absent is not zero and not a failed PoC.
- Control is an explicit Stage 2 workflow: check target-power support/range, enable indications, request control, perform start/target/pause/stop as supported, correlate response and machine status. Read-only telemetry is independent.
- Separate GATT write completion, procedure response and observed physical response. Keep one outstanding procedure and bounded deadlines. Unexpected/late indications, control rejection/reset and disconnect need regression tests.
- Do not assume the trainer reaches a requested power at every cadence or that its firmware safely reduces resistance on connection loss. Test its behavior and describe the limitation. User stop/override supersedes queued targets.
- Capability quirks must be narrowly scoped and evidenced by fixtures. Do not add a vendor exception based on guessed product names.

## Sensor normalization

Normalize watts, bpm, rpm, m/s, meters and durations with explicit units. A parser extracts transmitted values/counters; stateful code derives cadence/speed from counter deltas and the explicit clock. Handle modular wrap, identical events, impossible deltas, reset and reconnect. Wheel-derived distance needs an explicit circumference; indoor trainer speed/distance are estimates and must not be portrayed as outdoor GPS measurements.

Each metric carries sample time, source, quality and freshness. Different fields in one transport update may have different last-valid times. Do not extend HR/power indefinitely into gaps. Keep duplicated services/sources distinct while selecting one canonical channel for recording/analytics.

## Hardware verification record

The Stage 0 issue must capture: D100 variant/cassette or Cog configuration, firmware, native OS/app build, advertised/discovered services, characteristic properties, feature/range values, cadence availability, notification rate and timing, reconnect behavior, conflicting-app behavior and timestamped power observations. Sanitize addresses and do not publish personal captures.

Later control verification adds: ownership, power-range increments, ERG target acceptance, physical response, low-cadence behavior, pause/stop, connection loss, control loss and resume policy. A power value on a dashboard alone proves none of these.

[Decathlon support](https://support.decathlon.fr/van-rysel-d100-notice-reparation) is the manufacturer reference for ERG/connection troubleshooting. See the [hardware inventory](hardware/d100.md) for device evidence and the [Click V2 contract](protocols/click-v2.md) for remote input.

## FIT/ZWO policy

FIT Activity and FIT Workout are different file types with different semantics. FIT framing/CRC, invalid values, units, timestamps, timers/laps and manufacturer identifiers need tests. Never fabricate Garmin device identity. Use the appropriate developer/manufacturer identification allowed by the reviewed profile.

ZWO is treated as an interchange subset with declared supported tags, units and target behavior, not as a universal schema. Official [custom workout guidance](https://support.zwift.com/it/custom-workouts-ryGOTVEPs) confirms import workflows; it does not establish a complete schema. Review legally usable user-created examples in the Stage 2 format issue. Do not redistribute Zwift's workout catalog.

FIT/ZWO export cannot preserve every internal or device-specific behavior. Reject impossible conversions or provide explicit opt-in conversion diagnostics. Trainer commands are produced by workout execution, not by pretending FTMS is a workout-file format.

## Phone remote over Wi-Fi

Enable **Phone remote** in Settings → Remote or in the ride header's remote menu. The laptop shows its listening address and a single-use pairing QR code. An unused code expires after five minutes. Select **Create new code** to display a fresh one. One phone can control pause, resume, the next interval and ERG adjustments of 5 or 10 W in either direction. The laptop checks that Pause and Resume still refer to the displayed ride, power adjustments to the displayed trainer target, and Next interval to the displayed workout interval. Only the laptop can finish and save a ride.

Use a trusted private Wi-Fi network. The protocol authenticates both peers. After the handshake it encrypts and authenticates every message with ChaCha20-Poly1305, using a separate key per direction and the message sequence number as nonce. The handshake itself, including the phone name, is sent in cleartext. Anyone who sees an unused, unexpired QR code can enroll, including someone who actively intercepts pairing. **Pair another phone** creates a fresh code. If the connection drops just after the laptop saves the pairing, press **Pair another phone** because the previous code is already used. Successful enrollment replaces the previous phone. **Forget phone** revokes the key and disconnects the phone. Activity backups include pairing metadata. The installation keeps its key in a separate private file and retains its own pairing when restoring a backup.

Protocol version 5 requires a fresh ephemeral X25519 public key in the laptop Challenge and the phone Hello for both enrollment and reconnect. HMAC-SHA-256 combines the QR secret or stored pairing key with the shared X25519 secret, protocol version, handshake mode, both nonces, both public keys and the phone name. The phone proves possession of the session key in Hello and the laptop proves it in Welcome. Later disclosure of the pairing secret leaves recorded version 5 sessions protected. The [wire implementation](../apps/desktop/src-tauri/src/phone_remote/wire.rs) and [mobile client](../apps/desktop/src-tauri/src/phone_remote/client.rs) define the handshake and frame encoding.

Update both apps to use version 5. Mixed versions show the existing update message. Version 3 and 4 pairings reuse the stored key after both apps update. Version 2 pairings require scanning a fresh code. The phone discards unconfirmed commands on disconnect. The laptop and phone use monotonic clocks to track status age.

The laptop listener admits at most two concurrent unauthenticated handshakes, one per source IP, and up to 24 starts in any ten-second window. A failed pre-authentication attempt, including a timeout, delays that source IP's next admission by one second. Repeated failures double the delay up to 30 seconds. A valid proof or 60 seconds without a failure resets that IP's backoff. The listener tracks up to 128 source IPs with failures and evicts the oldest record when full.

On the phone, open **Control a laptop** in Settings → Remote or the ride header. Finish saving any local ride first. Scan the laptop code on the same Wi-Fi. New codes include the computer name when available. Older codes display the Wi-Fi address. Remote mode remembers the laptop and suspends local Bluetooth. The header back button returns to local training. **Forget laptop** also removes the installation key.

The phone authenticates again when reconnecting after the laptop unlocks. macOS also detects wake from sleep. Windows and Linux rely on the screen-lock check and its freshness limit. The phone retries a lost connection after 1, 2, then 5 seconds. The laptop refuses commands when it cannot confirm the session is unlocked. Check the current ride before retrying an unconfirmed command. The phone dims values and disables controls when the laptop status is over three seconds old. Physical-device acceptance is tracked in TIW-155.
