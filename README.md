<div align="center">
  <img src="docs/images/brand-mark.svg" width="96" alt="Spinbert logo">
  <h1>Spinbert</h1>
  <p><strong>Your watts. Nothing else.</strong></p>
  <p>A local-first indoor cycling app: smart trainers over Bluetooth FTMS, structured workouts, and local ride history. No account needed.</p>
  <p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="License: MIT"></a>
    <img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows-555" alt="Platforms: macOS and Windows">
    <img src="https://img.shields.io/badge/status-active%20development-orange" alt="Status: active development">
    <img src="https://img.shields.io/badge/built%20with-Tauri%20%2B%20Rust-24c8db" alt="Built with Tauri and Rust">
  </p>
  <p><a href="#download">Download</a> · <a href="docs/compatibility.md">Compatibility</a> · <a href="#docs">Docs</a> · <a href="docs/roadmap.md">Roadmap</a></p>
  <img src="docs/images/desktop-ride-workout.webp" width="100%" alt="Spinbert live workout with power, interval progress, heart rate and cadence; simulated preview data">
</div>

> [!NOTE]
> Spinbert is under active development and already works: it records real rides with smart trainers and heart-rate sensors, runs structured workouts and analyzes saved rides. Try it with the installers below, or build and test it in your own development environment (see [Development](#development)). Expect rough edges, and check the [hardware support limits](docs/compatibility.md) before connecting your equipment. Screenshots use simulated preview data.

## Download

| Platform | Installer |
| --- | --- |
| macOS | [Download DMG](https://github.com/elfunkhauser/spinbert/releases/latest/download/Spinbert-macOS.dmg) |
| Windows | [Download setup EXE](https://github.com/elfunkhauser/spinbert/releases/latest/download/Spinbert-Windows-setup.exe) |

See [GitHub Releases](https://github.com/elfunkhauser/spinbert/releases) and the [changelog](CHANGELOG.md). These builds are unsigned for OS distribution: macOS Gatekeeper or Windows SmartScreen may warn or block installation. The macOS and iOS apps will soon be signed and notarized with an Apple Developer account. Windows has [native simulator QA](docs/windows-qa-2026-12-01.md); physical trainer acceptance is currently on macOS.

iOS and Android are in development toward sideloadable test builds. Physical-device acceptance and store releases are still ahead.

## Features

- **Trainer control:** ERG, resistance and simulated grade over Bluetooth FTMS, where the trainer exposes the required capabilities and usable ranges.
- **Structured workouts:** built-in sessions, a workout builder, and ZWO/FIT workout import and export. Timed workout cues guide each interval; ZWO preserves supported cues, while FIT export reports their omission in its conversion preview.
- **FTP tests:** a Ramp test and a 20-minute test suggest an FTP you can accept or ignore.
- **Readable ride data:** power, heart rate and cadence, with 3 s power smoothing or an instant display.
- **Virtual speed:** calculated from power, body weight and gradient; trainer speed is also available.
- **Local history:** ride charts, side-by-side comparisons, and weekly ride, time and distance totals, with gaps and estimated distance identified.
- **Export and share:** FIT activity export and optional [Strava upload](docs/stage-3-strava.md). Strava requires a connected account. Strava currently allows up to 10 connected athletes for Spinbert; more need Strava's approval.
- **Remote controls:** Click V2 input with [partial hardware qualification](docs/protocols/click-v2.md), plus a [phone remote over local Wi-Fi](docs/protocols.md#phone-remote-over-wi-fi).
- **Offline by default:** ride, build workouts, review history and export locally without an account or internet connection.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/images/desktop-history-ride-detail.webp" alt="Saved ride detail with metric charts"><br><strong>Ride analysis</strong></td>
    <td width="50%"><img src="docs/images/desktop-workouts-library.webp" alt="Workout library with interval profiles"><br><strong>Workout library</strong></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/tablet-landscape-ride-workout.webp" alt="Tablet layout preview of a workout"><br><strong>Tablet layout preview</strong></td>
    <td align="center"><img src="docs/images/phone-ride-workout.webp" height="320" alt="Phone layout preview of a workout"><br><strong>Phone layout preview</strong></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><img src="docs/images/phone-remote-control.webp" height="320" alt="Phone connected to the desktop during a ramp test, showing live metrics and ride controls"><br><strong>Phone remote control</strong></td>
  </tr>
</table>

All images show simulated data. Mobile layouts are previews, not evidence of physical-device support.

## Compatibility

| Equipment | Current evidence |
| --- | --- |
| Van Rysel D100, firmware 0.108 | Power, ERG, Start and Stop tested on macOS. Resistance and simulated grade still need physical verification; no direct inclination support. |
| Polar H10 | Heart rate recorded alongside the D100 for 66 minutes on macOS. |
| Click V2, firmware 1.1.0 | Partial macOS keypad/navigation checks. Right-only fallback and reconnect qualification remain open; no virtual shifting. |
| Other FTMS trainers | Expected to work when their features, ranges and control acknowledgements qualify. Includes Wahoo KICKR v4/v5/CORE on qualifying firmware and Elite Rivo; not hardware-tested here. |
| BLE heart-rate, Cycling Power and CSC sensors | Standards-based support expected to work; external power meters and cadence/wheel sensors are not hardware-qualified. |
| Tacx NEO 2T / Flow Smart | Expected sensor data only through Cycling Power/CSC; trainer control is not supported. |
| ANT+-only equipment | Not supported. |

Read the [compatibility guide](docs/compatibility.md) for firmware requirements, per-mode limits and pairing help. A Bluetooth connection alone does not establish trainer control.

## Project status & roadmap

Spinbert already records rides, runs workouts and analyzes saved activities. Qualification continues alongside feature development:

| Area | Status |
| --- | --- |
| Live telemetry, offline recording, workouts and ERG (Stages 0–2) | Accepted for the documented private macOS scope: [telemetry](docs/stage-0-follow-up.md), [recording](docs/stage-1-acceptance.md), [workouts](docs/stage-2-acceptance.md). External FIT/ZWO receiver execution remains unverified. |
| Integrations (Stage 3) | [Strava pilot upload and reconnection verified](docs/stage-3-strava.md); broader integrations remain follow-up work. |
| Mobile (Stage 4) | Work toward Android APK and iOS development builds, reusing Tauri 2, React and the Rust core. Physical-device acceptance remains open. |
| Ride analysis (Stage 5) | [Offline macOS simulator acceptance passed](docs/stage-5-acceptance.md). Physical and third-party reference comparisons remain open. |
| Cycling analytics (next) | Planned: FIT import of rides, FTP and zones with effective dates, per-ride metrics, aerobic decoupling, load and best-effort trends, and an optional fitness and form chart. Cycling only. |

See the [roadmap](docs/roadmap.md) for scope and remaining milestones.

## Docs

[Compatibility](docs/compatibility.md) · [Architecture](docs/architecture.md) · [Testing](docs/testing.md) · [Privacy](docs/privacy-security.md) · [Desktop updates](docs/desktop-updates.md) · [Glossary](GLOSSARY.md)

## Development

Use **Node 24.21.0 or a newer Node 24 release**, **Corepack** to run pnpm 11.19.0, and **Rustup** to install Rust 1.99.0 and its components from [rust-toolchain.toml](rust-toolchain.toml). Install Corepack separately if your Node distribution does not provide it. Native prerequisites: Xcode command-line tools on macOS; MSVC build tools and WebView2 on Windows. See the [desktop development guide](apps/desktop/README.md) for platform setup.

From the repository root:

```sh
corepack enable
pnpm --dir apps/desktop install --frozen-lockfile
pnpm --dir apps/desktop tauri dev
```

<details>
<summary>Simulate a trainer and test reconnect</summary>

Start a debug app without Bluetooth hardware:

```sh
pnpm --dir apps/desktop tauri dev -- --simulate
```

Connect **Simulated FTMS trainer (synthetic)** in **Equipment**. Open the app's WebView developer tools via **Inspect**, then run in its console:

```js
// Drop the synthetic trainer and allow automatic reconnect.
await window.__TAURI_INTERNALS__.invoke("simulate_trainer_loss", { allowReturn: true })

// Refuse connections for 35 seconds to exercise the 30-second retry timeout.
await window.__TAURI_INTERNALS__.invoke("simulate_trainer_loss", { allowReturn: false })
```

Telemetry reconnect does not restore an old trainer target: confirm trainer control before sending a new one. The trigger is available only in desktop debug builds with `--simulate`. Release builds ignore the simulator flag.

</details>

Run checks from the repository root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
node scripts/check-core-isolation.mjs
npm --prefix apps/desktop test
node --test services/strava/*.test.mjs
```

The [verification workflow](.github/workflows/verify.yml) includes formatting, lint and build checks. `pnpm release` publishes the desktop installers to GitHub Releases; see [desktop release instructions](docs/desktop-updates.md).

## Contributing

Contributions and device reports are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) for contribution scope, checks and privacy requirements, and the [compatibility guide](docs/compatibility.md#report-an-unlisted-device) for useful device reports.

## License & acknowledgements

Project-owned code and documentation are [MIT licensed](LICENSE). Dependencies and third-party material retain their own terms; see [licensing notes](docs/licensing.md).

The interface uses Inter, Barlow Condensed and Nunito under the SIL Open Font License 1.1. Preview images were captured from Spinbert's simulated preview. The logo comes from this repository. See [image provenance](docs/images/README.md).
