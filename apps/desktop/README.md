# Desktop development

React + TypeScript + Vite UI and Tauri 2 native host. Local recording, structured workouts, trainer control and optional remote input.

The host will own OS BLE access, task scheduling, local persistence, credentials, file dialogs, and lifecycle. The UI consumes typed snapshots and submits commands. Both use the independent `training-core` library; React does not parse device bytes or drive ERG timing.

Host source lives under `src-tauri/`; UI source lives under `src/`. BLE and bindings begin as host modules. See [architecture](../../docs/architecture.md).

Install the toolchain and platform prerequisites in the [root development guide](../../README.md#development). Keep the Rustup proxies on your PATH so Cargo selects the repository toolchain.

From the repository root:

```sh
corepack enable
pnpm --dir apps/desktop install --frozen-lockfile
pnpm --dir apps/desktop build
cargo build -p training-desktop
```

The Vite build produces the frontend assets for packaged builds. From `apps/desktop`, use `pnpm tauri dev -- --simulate` for the live development app or `pnpm tauri build --debug` for a packaged debug build. Use the [root checks](../../README.md#development) to verify changes.

The root Cargo lockfile pins native dependencies. The desktop pnpm lockfile pins frontend dependencies. `pnpm-workspace.yaml` contains pnpm's release-age configuration for the explicitly reviewed Vite release; it declares no additional JS packages. The application display name/bundle identity live in `src-tauri/tauri.conf.json`; technical crate/package names remain generic. The bundle identifier is provisional before distribution.

Windows needs the MSVC build tools and WebView2; Linux needs the Tauri WebKitGTK/native dependencies. Later BLE adds platform prerequisites. Native builds and actual device support are checked separately.

Debug builds accept `--simulate` (for example `pnpm tauri dev -- --simulate`, or run the packaged debug executable with that argument). This selects an in-process **synthetic** trainer and never initializes Bluetooth. To keep test recordings in a separate directory, pass `--recording-directory /absolute/path/to/test-data` alongside `--simulate`. With recording storage available (the normal case) it reports continuously, accepts trainer control and stays connected until you disconnect it or trigger a loss. The read-only replay without trainer control plays zero/183 W, a malformed packet, a speed-only value, a stale gap, recovered 240 W, a split 200 W record, then connection loss after nine seconds. Reconnect restarts that script. The native adapter remains the default, and release builds ignore this flag. Deterministic replay tests inject timestamps without sleeping and additionally cover permission denial and callbacks from an old connection.

To exercise automatic reconnect, launch the desktop app in debug simulator mode and connect **Simulated FTMS trainer (synthetic)** in **Equipment**. Right-click the app, choose **Inspect** or **Inspect Element**, and open the WebView developer tools **Console**. Run one of these commands with the trainer connected.

```js
// Drop and let the trainer reconnect automatically.
await window.__TAURI_INTERNALS__.invoke("simulate_trainer_loss", { allowReturn: true })

// Drop and refuse connections for 35 seconds.
await window.__TAURI_INTERNALS__.invoke("simulate_trainer_loss", { allowReturn: false })
```

In the first case, the reconnect notice clears when telemetry returns. If the app controlled the trainer before the loss, confirm control again before sending a new target. In the second case, the reconnect notice reports expiry after 30 seconds. Once the 35 seconds have passed, reconnect manually in **Equipment**. This command is registered only in desktop debug builds and rejects calls without `--simulate`; it cannot disconnect real Bluetooth devices and is absent from release builds.

The explicit debug diagnostic `--inspect-ftms <local-report-path>` performs read-only FTMS and Cycling Power subscriptions for a 60-second first capture and five-second reconnect. Each local stream is capped at 512 retained payloads. The normal app subscribes only to FTMS; no production Cycling Power fallback is enabled. Never commit the raw diagnostic time series.

## Phone debug builds

Run these commands from `apps/desktop` after installing the frontend dependencies.

- Android arm64 APK (Android 8.0 or later, API 26): install JDK 17, the Android SDK (platform 37, Build Tools 37), an NDK and the `aarch64-linux-android` Rust target. Set `JAVA_HOME`, `ANDROID_HOME` and `NDK_HOME`, then run `pnpm tauri android build --debug --apk --target aarch64`.
- Apple Silicon iOS simulator: install the iOS simulator runtime in Xcode, then run `rustup target add aarch64-apple-ios-sim` and `rustup component add llvm-tools`. Xcode 27 needs the LLVM tools to link Tauri’s Swift bridge. Run `TAURI_SPINBERT_SIMULATE=1 pnpm tauri ios build --debug --target aarch64-sim --no-sign --archive-only`.
- Leave `TAURI_SPINBERT_SIMULATE` and `SPINBERT_SIMULATE` unset for native sensor testing. An iPhone build also needs the `aarch64-apple-ios` Rust target and development signing.

### Signed Android test APK

Debug APKs are debuggable and allow cleartext traffic. Sideload a signed release APK on test phones instead. The signing key stays on your machine. Never commit it or add it to GitHub secrets.

1. Create a keystore once, outside the repository, and keep a backup. Android only installs updates signed with the same key.

   ```sh
   keytool -genkeypair -v -keystore ~/.android/spinbert-release.jks -alias spinbert -keyalg RSA -keysize 4096 -validity 10000
   ```

2. Create `src-tauri/gen/android/keystore.properties`. Git ignores this file. Use the absolute keystore path and the password you entered for keytool.

   ```properties
   storeFile=/Users/<you>/.android/spinbert-release.jks
   keyAlias=spinbert
   password=<keystore password>
   ```

3. Run `pnpm tauri android build --apk --target aarch64`. The signed APK is `src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk`. Without `keystore.properties`, Gradle builds an unsigned release APK that Android will not install.
4. Run `apksigner verify --print-certs <apk>` from the Android Build Tools to check the signature. The SHA-256 certificate digest is also the value Android App Links need.

### Strava in mobile builds

Set `TAURI_SPINBERT_STRAVA_URL` in the environment that launches the Tauri CLI. Tauri forwards this build-time setting to Xcode and Gradle. For official mobile builds, use the service origin from [the desktop release configuration](../../scripts/build-downloads.mjs). For self-hosted builds, use your own HTTPS service origin.

```sh
TAURI_SPINBERT_STRAVA_URL=https://strava.example.org/ pnpm tauri ios build --target aarch64
TAURI_SPINBERT_STRAVA_URL=https://strava.example.org/ pnpm tauri android build --apk --target aarch64
```

## Opt-in Stage 0 latency diagnostic

Run the packaged **debug** executable with `--measure-latency /absolute/local/report.json`, scan/connect normally and keep the training window visible. The flag is ignored in release builds. The report contains aggregates only, never watts, device IDs or raw packets. It updates until 120 unique fresh samples have been confirmed; `complete: true` is required for a finished run. At the D100's roughly 4 Hz allow about 30–60 seconds. Disconnect/quit normally afterward.

Method: the existing monotonic Rust receipt timestamp is retained through parsing/snapshot delivery. After React commits the snapshot, an effect waits for two animation-frame callbacks and reports that snapshot's sequence through the existing acknowledgement command. Rust measures the elapsed receipt-to-return time on the same clock. Immediate channel-delivery acknowledgement remains unchanged; the presentation probe cannot block normal sensor ingest. Only known offered sequences for the active subscription count; duplicates/stale callback reports are ignored and storage is bounded.

This is a **conservative rendering-latency proxy**, including the 250 ms publication/coalescing interval, React scheduling, two frame callbacks and the returning IPC call. It is not a calibrated physical-pixel measurement, does not measure the trainer's internal latency, and samples only unique fresh power values selected for presentation. Hidden/minimized windows may throttle frame callbacks and invalidate comparison with a visible-window run. Preserve these qualifications when publishing min/median/p95/max. Reproduce with the same build, platform, visible-window condition and real FTMS mode; simulator runs must be identified separately.

## Click controller compatibility diagnostic

A packaged debug executable accepts `--inspect-input /absolute/local/report.json`. Wake the Click, Play or Ride controllers you want to inspect. The diagnostic does not initialize the activity store or construct a trainer control writer. It reads controller firmware/services, subscribes and performs the documented controller activation, then captures for at most ten minutes before disconnecting, retaining at most 512 packet summaries and 512 press edges. Only bounded keypad frames retain bytes; challenge contents and device serials/addresses are excluded. Keep the raw report local. See [the compatibility record](../../docs/protocols/click-v2.md) for the verified firmware, observed buttons and remaining gates.

For a controlled multi-button capture, create the report path with extension `.stop` when finished, for example `/tmp/click.stop` for `/tmp/click.json`. The probe checks this local stop request and performs normal cleanup. Use a fresh path with no existing stop file. The report records actual duration, omitted counts and original notification times.

## Remote control

Open Settings → Remote control, wake both Click V2 controllers and connect them. The first valid press/release on each controller arms that controller. Arrows select a card; A enters, arrows navigate its controls, A confirms, and B returns/cancels. The selected card/control has a visible focus frame. Selection menus remain inside an app dialog. Native OS dialogs and text entry use the normal keyboard/mouse.

Plus/Minus default to exact 5 W ERG adjustments after an initial target is set. Y defaults to Pause/Resume, Z to Next interval. These four shortcuts can be remapped and are saved locally; arrows/A/B remain fixed. Input acts only while the app window is focused. After controller loss or system sleep, reconnect the controller pair. Trainer control and recording remain independent. Full physical UI acceptance is tracked in [the compatibility record](../../docs/protocols/click-v2.md).
