# Physical macOS sleep acceptance on 2026-10-16

The packaged app at `138292d` recorded the real D100 and H10. The agent operated Spinbert. The owner requested macOS sleep, woke and unlocked the Mac, and reactivated hardware when requested. No trainer-control commands were sent. Existing activities remained intact.

## Observed behavior

Before recording, `pmset -g assertions` showed a real PreventUserIdleSystemSleep assertion tied to the Spinbert process. The same guard remained active after Finish, as required for application-wide prevention. This verifies the assertion lifetime, not a prolonged idle-timeout experiment.

macOS logged Software Sleep at 18:12:13 and FullWake at 18:13:01 Europe/Vienna, with intervening Deep Idle and DarkWake cycles. After wake, Spinbert showed Paused after system sleep. The same activity retained 30,383 ms active time while elapsed time and confirmed checkpoints advanced. Resume before reconnect returned an actionable error and kept the activity paused.

Fresh post-wake trainer and HR measurements appeared while the activity stayed paused. Explicit Resume continued the same activity; both metrics were recorded again. Finish reported Saved locally and zero pending changes. The app remained open.

## Saved facts

Read-only SQLite checks verified the following values:

| Fact | Value |
| --- | ---: |
| Final state | completed |
| Elapsed time | 383,657 ms |
| Active time | 43,406 ms |
| First pause boundary | 30,383 ms |
| Explicit Resume boundary | 370,634 ms |
| Total paused time | 340,251 ms |
| Sample fragments | 84 |
| Timer and source events | 19 |

Total paused time includes time spent restoring Bluetooth and reconnecting. It is not the system-sleep duration. Started, Paused, Gap, Resumed, and FinishRequested facts retain the lifecycle boundaries. There are no sample fragments inside the paused interval. Fragment sequences are contiguous; spans are positive, non-overlapping, and at most 1,000 ms. Their sum equals active time. Numeric measurements are finite, per-field coverage fits each fragment, and SQLite quick_check returns ok.

## FIT verification

The native dialog exported a separate local FIT file. The independent fitparser reader passed CRC and message validation with 45 records, 383.657 seconds elapsed, and 43.406 seconds active. The decoder matched saved durations and coverage-weighted power and HR summaries after format rounding; distance remained absent. Exact fractional boundaries were checked in SQLite. This does not claim preservation of every fractional boundary in FIT.

```sh
cargo run -p training-desktop --example verify_fit --locked -- /private/tmp/spinbert-sleep-pause-2026-10-16.fit '<activities.sqlite>'
```

## Bluetooth recovery limitation

Several scans after wake returned no devices, including after the owner power-cycled the D100 and reactivated the H10. Toggling macOS Bluetooth off and on restored discovery without restarting Spinbert. Both sensors then reconnected, and the paused ride resumed successfully. This proves recovery with an adapter reset. Ordinary post-wake Scan and Connect remains unaccepted. The cause of the empty scans is not established.

Follow-up work must reproduce the empty scans with both devices advertising, capture native adapter state and advertisement callbacks, and determine whether native transport reinitialization is needed. Preserve device identity, connection generations, preferences, and the paused activity. Acceptance requires discovering and reconnecting both sensors after intentional sleep without an app restart or manual Bluetooth toggle. Do not replace this investigation with a cached-device scan result.

## Remaining acceptance

Display-only sleep, recording-time permission or adapter loss, and other-platform support remain separate tests. S1-21 remains open because ordinary Bluetooth recovery is unresolved. Offline operation and physical process-crash recovery remain S1-16 work. Personal readings, device identities, raw samples, SQLite files, and FIT files stay local.

## Additional recovery investigation

Two uncommitted recovery candidates failed physical acceptance: clearing native peripheral state, and recreating the native adapter after confirmed system sleep. In the second test, a scan performed directly by the owner with Spinbert in the foreground also returned no devices. Neither candidate is a verified fix. A separate process restart during the first test restored discovery without a Bluetooth or sensor toggle.

The owner additionally observed macOS showing the Polar H10 as connected while Spinbert showed no sensor. This is an owner observation, not a captured native connection trace. It does not establish an active HR notification subscription in Spinbert. It does require investigating the discrepancy between system-level connections, application connection state, and scan visibility.

The current scan path admits only devices observed in fresh advertisement events. It does not retrieve system-connected peripherals. Investigate that omission before assuming every empty scan means a powered-off or unavailable sensor. A recovered device must still pass service discovery and notification subscription; cached identity or the macOS Connected label alone must never count as a live data stream.

### Revised premise and diagnostic census

The failed candidates assumed that stale peripheral handles or one stale native adapter instance explained the failure. Clearing handles and replacing that instance did not pass the physical test. A manual foreground scan also failed; a full process restart restored visibility in the earlier test. Later, the existing second test process showed fresh H10 measurements again. The timing and cause of that recovery are unknown. The paused test was then finished and saved with zero pending changes.

These observations separate system connection, app discovery, and active notification delivery. The next candidate queries macOS-connected devices by each supported service, using btleplug's existing retrieval API. It neither retrieves by cached identity nor marks a retrieved device connected without normal service verification and subscriptions. Non-macOS discovery remains unchanged. The unsuccessful reset candidates have been removed from source and archived locally.

Run `sh scripts/bluetooth-census.sh 5m` before and after a scan to count native Bluetooth/TCC log categories for the app. It prints counts only, without payloads or identities. macOS may omit private/debug events; zero counts do not prove zero Bluetooth operations. Compare these counts with the visible scan results, sensor connection state, and fresh measurements. This is diagnostic evidence, not hardware acceptance. Recovery after intentional sleep remains unaccepted until the new build passes a real test without radio toggles or process restart.

### Connected-device retrieval candidate verification

The retrieval candidate passed all 145 workspace Rust tests, strict workspace Clippy, formatting, core-isolation and diff checks. The locked debug macOS app bundle built successfully. The first cold-start scan timed out; the retry discovered D100, which connected and delivered fresh positive power and estimated speed. A further scan preserved that live connection. H10 was not returned in those scans; its current native availability has not been established. A new D100 recording was started for the intentional-sleep check. No new post-wake acceptance is claimed yet.

### Successful short-cycle recovery at f3a98ee

The owner requested sleep and woke/unlocked the Mac without toggling Bluetooth or D100 power. macOS recorded Software Sleep at 18:52:49 and FullWake at 18:52:51 Europe/Vienna. The actual logged system-sleep interval was about two seconds, not the requested thirty seconds. This is a genuine short sleep/wake check, not prolonged suspend acceptance.

The same app process paused the activity. Its first post-wake scan found both D100 and H10. D100 reconnected and delivered fresh power and speed; H10 connected and delivered fresh HR. H10 had not been connected before this sleep, so this run does not establish recovery of a pre-existing H10 subscription. Explicit Resume continued the same activity. Another scan with both streams active preserved both connections and fresh measurements. Finish showed Saved locally and zero pending changes.

Read-only SQLite checks verified a completed activity with 151,288 ms elapsed, 49,311 ms active and 99 sample fragments. Pause was at 21,993 ms and Resume at 123,970 ms. All sequences are contiguous; spans are positive and at most 1,000 ms. Fragment durations sum to active time. No fragment overlaps the paused interval. Post-resume fragments contain both power and HR. SQLite quick_check returned ok.

The existing independent `verify_fit` reader accepted the native UI export with CRC/message validation: 51 FIT records, 151.288 seconds elapsed and 49.311 seconds active. Stored power/HR summaries and absent distance matched. The export and activity data remain local.

This run passes ordinary D100 post-wake discovery/reconnect without process restart or radio reset. It does not establish that service retrieval is the sole explanation of earlier intermittent scans, nor universal sleep recovery. Longer sleep, a pre-connected H10, display-only sleep and recording-time permissions/adapter loss remain separate coverage. Stage 1 is not declared complete.

## Recovery with both sensors connected at 19:48

A new recording began at 19:48:40 Europe/Vienna with D100 and H10 connected and both streams independently confirmed in SQLite. The owner performed the requested sleep/wake operation without changing Bluetooth, sensor power, or the app. After wake, the same activity was Paused with 31,523 ms active time. Both devices were disconnected and affected metrics were missing. The first post-wake scan listed both devices. Sequential Connect actions restored fresh power and HR without another scan, radio reset, sensor reactivation, or app restart. The activity remained paused until explicit Resume.

Saved timers are Started at 0, Paused at 31,523, Gap at 31,594, 34,937, 53,632 and 74,140, Resumed at 169,079, and FinishRequested at 183,397 ms. The completed activity has 45,841 ms active, 137,556 ms paused, and 92 valid fragments. Read-only SQLite verification confirmed contiguous sequence numbers, positive non-overlapping spans no longer than 1,000 ms, no fragments inside the pause, fragment duration sum equal to active time, and both measured streams before and after the pause. Cadence and distance remain absent. SQLite quick_check passed.

The packaged history and export succeeded. Independent FIT CRC/message and saved-fact validation passed: 47 records, 183.397 seconds elapsed and 45.841 seconds active, matching power/HR summaries and absent distance. The local file is `spinbert-connected-sleep-2026-10-16.fit`; private raw data is not committed.

Native `pmset` evidence limits the sleep-duration claim. It records display transitions at 19:49:12, display off at 19:49:34, Clamshell Sleep at 19:49:39 for two seconds, DarkWake at 19:49:41 for thirteen seconds, and FullWake at 19:49:54. The app paused across the owner-controlled operation and recovered both previously connected sensors, but this is not proof of at least thirty seconds of continuous system sleep. The longer continuous-sleep gate remains unverified. No system power settings were changed to force a longer sleep.
