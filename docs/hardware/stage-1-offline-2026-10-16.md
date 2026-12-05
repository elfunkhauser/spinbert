# Physical offline workflow on 2026-10-16

The owner completed the offline test in the packaged macOS app containing `94b15cc`: disable internet while keeping Bluetooth enabled, disconnect/scan/reconnect D100 and H10, start, pause/resume, finish, open saved history and export FIT, then restore internet. The owner reported completion after that handoff. The agent did not change network settings or operate the app during the offline interval. Offline network state and UI actions are owner-reported; saved recording and export facts below were independently inspected after connectivity returned.

## Saved recording

The new activity started at 19:34:15.522 Europe/Vienna and is completed. Relative to the captured pre-test baseline, activity count increased from ten to eleven, with no unfinished rows remaining.

| Fact | Verified value |
| --- | ---: |
| Elapsed | 142,616 ms |
| Active | 123,550 ms |
| Paused | 19,066 ms |
| Sample fragments | 237 |
| Timer events | 5 |

Timer boundaries are Started at 0, Paused at 61,301, Resumed at 73,884, Paused at 136,133 and FinishRequested at 142,616 ms. The second pause before Finish is valid. The two active intervals are [0, 61,301) and [73,884, 136,133); their durations sum to active time.

Read-only SQLite inspection confirmed contiguous fragment sequences, positive non-overlapping spans of at most 1,000 ms, every span inside an active interval and no samples in either pause. Fragment durations sum to active time. Every fragment contains finite power, HR and estimated speed. Cadence and distance remain absent. SQLite quick_check returned ok.

## Independent FIT verification

The owner saved `spinbert-offline-2026-10-16.fit` locally. The independent fitparser-based reader accepted CRC/messages and matched saved durations, coverage-weighted power/HR summaries and absent distance: 126 FIT records, 142.616 seconds elapsed and 123.550 seconds active.

```sh
target/debug/examples/verify_fit '<repo>'/spinbert-offline-2026-10-16.fit '<activities.sqlite>'
```

This passes the owner-operated short offline workflow with independently verified persistence and export. The separate 66-minute physical recording remains the long-run evidence; this was not a 60-minute network-disabled recording. Display-only sleep, recording-time permission/adapter loss and longer sleep with both devices already connected remain open. Personal values, identities, raw samples and exported files remain local.
