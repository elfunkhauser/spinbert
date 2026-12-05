# Physical Bluetooth adapter loss on 2026-10-16

The owner switched macOS Bluetooth off and on during a new D100/H10 recording in the packaged app containing `94b15cc`. The agent operated Spinbert only. WLAN, permissions, sensor power, and the app process were not changed as part of recovery.

## Observed behavior

Before adapter loss, the recording contained both power and HR. With Bluetooth off, both devices became Disconnected and affected metrics showed Missing. Recording and confirmed checkpoints continued. Scan displayed `Turn Bluetooth on, then retry.` without pausing or ending the activity.

After the owner restored Bluetooth, a scan found D100. Its connection took roughly thirty seconds before fresh positive power and estimated speed appeared. H10 was absent from the first scan, appeared in a later scan, but its first connection failed with `The selected device is no longer available. Scan again.` Another scan and connection succeeded and produced fresh HR in the same activity. The owner also observed H10 connected in the macOS Bluetooth menu. That OS status alone is not measurement evidence; Spinbert notifications and saved samples establish recovery here.

Both devices recovered without an app restart, another radio toggle, or sensor reactivation. Recovery was manual and required an H10 retry. This passes adapter-loss recording continuity and eventual recovery, not immediate or automatic reconnection. The delayed connection and first H10 failure remain reliability observations with no diagnosed cause.

## Saved facts and export

The activity started at 19:40:25 Europe/Vienna and completed normally with 317,623 ms elapsed and active time, 605 fragments, and only Started and FinishRequested timer events. There was no pause or duplicate recording.

Read-only SQLite checks passed: contiguous fragment sequences, positive spans of at most 1,000 ms, contiguous non-overlapping coverage summing to active time, finite present measurements, and quick_check ok. Both power and HR are absent across 354 fragments from 34,748 to 222,713 ms. Both fields have measured fragments before and after that interval. Power and speed coverage are each 128,505 ms; HR coverage is 59,352 ms. Missing values remain absent rather than fabricated zeros. Cadence and distance remain absent throughout.

The packaged history showed matching missing-time summaries. Export to the local `spinbert-adapter-loss-2026-10-16.fit` succeeded. The existing independent reader validated CRC/messages and compared durations, power/HR summaries, and absent distance against SQLite: 318 FIT records, 317.623 seconds elapsed and active.

```sh
target/debug/examples/verify_fit '<repo>'/spinbert-adapter-loss-2026-10-16.fit '<activities.sqlite>'
```

Raw samples, sensor identities, and the export remain local. Permission revocation during recording and longer intentional sleep with both devices already connected remain separate pending gates. Display-only sleep was explicitly skipped by the owner.
