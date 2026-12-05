# Stage 5 acceptance

S5-08 passed on 2026-11-20 using the packaged macOS debug build from `4e373c6`.
The simulator reopened the same two saved rides after restart with networking blocked and a separate SQLite store.

## Saved rides

| Ride | Elapsed | Active | Paused | Estimated distance |
| --- | --- | --- | --- | --- |
| A | 180.897 s | 153.282 s | 27.615 s | 1,149.615 m |
| B | 180.816 s | 180.816 s | 0 s | 1,356.120 m |

- The chart headers, comparison table, and coverage-weighted averages table agreed with `saved_activity` at display precision. Both rides showed 183 W, 120 bpm, and 27 km/h estimated speed. Cadence was missing on both rides. The weekly block showed 2 rides, `00:05:34` active, and 2.51 km including estimated distance.
- The comparison drew both traces on shared scales. At `00:01:30`, hover showed both rides' values on all three charts. Ride A's pause was shaded. The table showed `+00:00:27` active and `+0.21 km` distance, with unsigned zeros for elapsed time, power, heart rate, and speed.
- Ride B's simulated strap disconnect broke the heart-rate trace. IPC returned 13 empty one-second HR buckets starting at `00:00:44`. Power continued through the gap. The averages table displayed 166.847 s of HR coverage as `00:02:46` and 13.969 s missing as `00:00:13`.
- The FIT export of ride A decoded with `fitparser` 0.10.0, the decoder used by the repository's FIT tests. The session contained 180.897 s elapsed, 153.282 s active, 1,149.62 m, 183 W, 120 bpm, and 7.5 m/s. Cadence was absent. The results agreed with the saved ride within FIT precision.
- `saved_activity_series(A)` and `saved_comparison(A, B)` returned identical JSON before and after saving 260 W FTP and 185 bpm maximum heart rate. The isolated store initially had no athlete settings. The test revision was removed after shutdown, and the settings screen confirmed the original empty state after restart.

## Display fixes

- `d2808d2` reserved space above the chart traces so near-constant values clear the scale labels.
- `4e373c6` removed signs from differences that display as zero. The −81 ms elapsed difference now displays as `00:00:00`.

## Open evidence

The run used synthetic trainer and strap data. Physical hardware and comparison against a third-party reference recording remain unverified.
