# Physical process-crash recovery on 2026-10-16

The packaged macOS build containing `f3a98ee` recorded real D100 power and H10 heart rate into the owner’s local store. The agent started a separate test activity at 18:56:42 Europe/Vienna, observed advancing confirmed checkpoints, and selected only the Spinbert main process in Activity Monitor. Force Quit terminated that process without the normal application save/close path. The app inventory confirmed it was no longer running before restart. Other applications and existing activities were preserved.

## Durable facts and restart

After termination and before restart, read-only SQLite inspection found the test activity still marked recording, with 138,671 ms elapsed and active time, 262 fragments and one event. This is the last committed checkpoint, not the exact termination instant.

Restarting Spinbert displayed one interrupted activity recovered and explicitly stated that nothing resumed automatically. The same activity became interrupted with reason process_recovery. Its checkpoint, duration and all 262 fragments remained unchanged; exactly one recovery event was appended. The total activity count remained unchanged. No samples or elapsed time were added for the offline interval. Final UTC remains unknown, as required for an interrupted activity rather than a normal Finish.

Fragment sequence numbers are contiguous. Spans are positive, non-overlapping and at most 1,000 ms. Their sum and the final span end equal 138,671 ms. Every fragment contains power and HR. SQLite quick_check passed. The saved interrupted summary opened through the app and explained the recovery reason.

## Independent export check

The native save dialog exported the interrupted activity. The app warned that only the confirmed saved portion is exported. The existing independent reader passed CRC/message validation and compared the export with saved facts: 139 FIT records, 138.671 seconds elapsed and active, matching power/HR summaries, and absent distance.

```sh
target/debug/examples/verify_fit /private/tmp/spinbert-crash-recovery-2026-10-16.fit '<activities.sqlite>'
```

## Limits

This passes physical process-termination recovery and export of the confirmed portion. It does not prove hardware power-loss durability. UI and inspection delays do not provide an exact force-quit timestamp, so this run does not independently measure the ten-second maximum crash-loss budget; that bound retains its separate automated process/checkpoint coverage. No source values, identities, raw samples, SQLite or FIT files are committed.

Offline long-run operation, display-only sleep, longer suspend with both devices already connected, and recording-time permission/adapter-loss acceptance remain separate. Stage 1 remains open.
