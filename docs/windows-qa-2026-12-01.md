# Windows simulator QA — 2026-12-01

Scope: the TIW-151 audit fixes and features (TIW-157 to TIW-176) on the local Windows x64 debug executable with `--simulate`. Base commit `3893411`. No physical Bluetooth devices, real suspend, cloud accounts, signing or installer acceptance. Simulator success is not hardware success.

## Automated evidence

| Check | Result |
| --- | --- |
| `cargo test --workspace --locked` | Passed (479 desktop tests) |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Passed |
| `cargo fmt --all -- --check` | Passed |
| `node scripts/check-core-isolation.mjs` | Passed |
| `tsc --noEmit`, `npm test` in `apps/desktop` | Passed (132 tests) |
| `pnpm tauri build --debug --no-bundle --ci -- --locked` (run from `apps/desktop`) | Passed |

## Native app checks

Windows 11 Pro x64, build 26200. The real WebView2 was driven with Playwright over a local debugging port. Each run used its own recording directory and WebView2 profile under `%LOCALAPPDATA%\SpinbertQA\2026-12-01-A` and `-B`; evidence stays there and is not committed.

| Feature | Result |
| --- | --- |
| Power display: 3 s default, Instant persists after restart | Pass. 3 s showed 172 → 168 → 164 W while Instant stepped 177 → 144 → 120 W. |
| Manual ERG override in a workout | Pass. +10 W showed a 160 W target and −3 W at 157 W; Next interval restored the 200 W target. |
| Workout cue banner | Pass. Appeared at 10.4 s, let clicks through, held during pause, cleared 10.1 s after resuming. |
| ZWO export/import of cues | Export preview only. Native file dialogs block automation; the round trip is covered by unit tests. |
| Hidden Activity recording and Workout progress | Pass. Pause, Resume, Finish & save, Ride saved and View in History stayed available. |
| 20-minute test | Pass. Listed after the Ramp test; Guidance with block average and remaining time; finishing early showed “No FTP estimate. The 20-minute test block was not completed.” |
| Weekly distance coverage | Pass. “2 rides · 0.2 km · 1 ride without distance”. |
| Rider-initiated disconnect | Pass. No reconnect attempt over 32 s. |
| Per-metric source memory | Pass. A pinned trainer cadence restored after restart; with the trainer absent, cadence showed a gap and the picker; disconnecting the trainer cleared the pin. |
| Normal shutdown with owned ERG | Pass. Clean exit, code 0. |
| Updater notice | Pass as documented. The feed returns 404 while the repository is private, so the notice appears on every launch until TIW-169. |

No application JavaScript errors or uncaught exceptions were captured.

## Reconnect follow-up — 2026-12-02

Rebuilt debug executable with the simulated-loss trigger (TIW-179), isolated under `%LOCALAPPDATA%\SpinbertQA\2026-12-02`. The trainer held ERG at 145 W before each loss.

| Check | Result |
| --- | --- |
| `simulate_trainer_loss { allowReturn: true }` | Pass. “Reconnecting…” after 0.3 s; telemetry back after 1.3 s with “Trainer telemetry reconnected. Retry trainer control when ready.” ERG 145 W was not re-acquired; **Retry trainer control** was offered. |
| `simulate_trainer_loss { allowReturn: false }` | Pass. “Reconnecting…”, then after 30.2 s “Couldn’t reconnect to Simulated FTMS trainer (synthetic). Wake the device and connect it in Equipment.” |

## Virtual speed follow-up — 2026-12-02

Same isolated setup, ERG 200 W, synthetic trainer.

| Check | Result |
| --- | --- |
| No body weight | Pass. Speed showed Trainer speed (24.8 km/h); Settings → Dashboard showed “Enter your weight for virtual speed. Using Trainer speed.” |
| Body weight 75 kg, Virtual (default) | Pass. 34.1 km/h at 200 W, 33.9 km/h after restart. The model reference is 33.7 km/h for 200 W/75 kg on the flat. |
| Switch to Trainer and back | Pass. Trainer 25.1 km/h, Virtual 33.6 km/h at about 200 W. |

## Not verified

- Reconnect with physical devices and real Bluetooth link loss.
- Virtual speed with simulated grade on a trainer, and saved virtual distance in History/FIT in the native app (covered by automated tests).
- The failed-reset shutdown dialog (Retry reset, Quit anyway, Stay). Reset rejection exists only in test scenarios. TIW-177 tracks a related Stay edge case.
- Device-limit message: the simulator offers four devices.
- Click V2 right-only mode, Zwift diagnostics, physical trainers and sensors.
