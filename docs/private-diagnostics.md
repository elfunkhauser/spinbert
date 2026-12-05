# Private diagnostic export

S1-24 / #103, implemented on 2026-10-10.

Open Settings → Private diagnostics → Preview diagnostics. Review the JSON, then choose Save preview as JSON and a local destination. Cancel preview closes it without writing; cancelling the save dialog also writes nothing. Refresh preview replaces the frozen snapshot.

The native host retains one preview, limited to 16 KiB. Export accepts only the exact native-generated preview and writes those bytes without collecting a newer snapshot. A stale or edited preview is rejected. The existing atomic exporter now serves both FIT and JSON files, preserving FIT extension validation and existing failure checks. No filesystem access or path choice is delegated to frontend code.

## Included fields

Schema/app version, platform family, CPU architecture and debug-build flag describe the build. Typed error categories describe current Bluetooth, protocol, storage or internal failures. Trainer status and aggregate sensor counts expose connection/freshness, packet/parser-error counters and observed connection generations. Recording status exposes storage health, pending fragments/events, sleep-prevention status and recovered-activity count.

Connection generations count retained device connection attempts in this process, including failed attempts. They are not successful reconnect or disconnect totals. This report is a current status snapshot, not a historical error log. Counter scope and reset behavior follow the existing runtime; no extra telemetry framework or persistent diagnostic buffer was introduced.

## Excluded fields

The exporter uses an allowlist, not regex redaction of arbitrary messages. It never serializes error text, device names/addresses/IDs, firmware/model/serial strings, activity IDs, absolute paths, tokens, raw notifications, timestamps, ride durations, live metric values or time series. Unknown recording/storage/sleep status strings become the fixed value `unknown`.

Diagnostics are plaintext. Spinbert performs no upload or support messaging. Saving to a cloud-synced folder can let that folder's provider sync the file. The owner decides whether to share the reviewed file. One bounded frozen preview remains in process memory until replaced or the app exits.

## Verification

Rust checks project adversarial multi-megabyte messages and private device metadata into bounded safe categories. Shared exporter checks verify exact JSON bytes and preserved destinations on extension/path failure; existing FIT interoperability/export tests remain in the workspace suite. Binding checks verify native command permissions, preview identity and save cancellation. Strict Clippy, formatting, TypeScript/Vite and core isolation are required.

The packaged macOS checks covered preview, cancellation, and saving a 706-byte local report that matched the expected pretty JSON byte for byte. 120 Rust tests and 15 binding/presentation tests pass, alongside strict checks and the macOS bundle. No physical radio acceptance, automatic telemetry, historical incident capture or new Windows/Linux package acceptance is implied.
