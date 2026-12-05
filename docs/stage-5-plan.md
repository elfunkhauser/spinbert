# Stage 5 plan: recorded ride analysis

The owner authorized Stage 5 on 2026-11-20. Scope and acceptance come from [the roadmap](roadmap.md#stage-5--recorded-ride-analysis). This plan fixes the decisions and the ticket order. Each ticket is one verified commit on branch `stage-5/analysis`.

## Decisions

- **Data source.** Analysis reads only what is already stored: `activity_samples` fragments, timer events in `activity_events`, distance-method events and `workout_contexts`. No schema migration and no new recording data.
- **No athlete settings.** No calculation reads FTP, maximum heart rate or zones. This makes "same ride, same analysis after a settings change" true by construction. Zones, NP, TSS, IF and other FTP-based values are out of scope for Stage 5.
- **Core owns the calculations.** A new `training-core` module `analysis` holds series bucketing, ride comparison and weekly totals. The desktop reads rows, calls core and serializes. The frontend only formats and draws.
- **Time axis.** Charts use elapsed time. Pauses come from timer events and are drawn as shaded spans. A bucket without coverage for a metric is `None` and breaks the line. Measured zero stays `Some(0)`.
- **Resolution.** Bucket width = `max(1 s, ceil(elapsed / 600))`, so at most 600 points per ride. Each bucket holds, per metric, the coverage-weighted mean (the same weighting as `activity::summarize`) and its coverage in ms. Comparison uses the bucket width of the longer ride for both rides.
- **Metrics charted.** Power, heart rate, cadence and speed. A speed bucket with any estimated contribution is flagged estimated. Distance stays a tile with its existing provenance line; no distance chart.
- **Charts.** Hand-built SVG in a new `RideChart.tsx`, no chart dependency, like the existing live `Sparkline`. One small chart per metric with data, stacked, shared x-axis, one hover line that shows all values at that time. Missing metric with no coverage at all: no chart, a "Not recorded" note.
- **Comparison.** Compare the selected ride with one other saved ride. The picker lists rides of the same workout revision first (label "Same workout"), then all other rides. Show a two-column summary with the difference, and overlay both rides in the charts (selected ride solid, other ride in the same color at reduced opacity; dashes stay reserved for estimated values). Coverage and missing time stay beside each value. No threshold hides values.
- **Weekly totals.** ISO weeks, Monday start, in the computer's local time zone at each ride's start. Per week: ride count, active time and distance. Distance sums only rides with a distance total and says "includes estimated" if any contributing ride is calculated or mixed. Show the last 12 weeks, including empty ones.
- **Pagination and volume.** About 3,600 fragments per active hour. Series are computed on request per ride, not cached.

## Tickets

| Ticket | Content | Done when |
|---|---|---|
| S5-01 | Core `analysis::series`: fragments + timer events → buckets per metric (mean, coverage, estimated flag) and pause spans. | Core unit tests cover bucketing, measured zero vs missing, gaps, pauses, estimated speed, ride shorter than 600 s, bucket width override for comparison. |
| S5-02 | Desktop `saved_activity_series(activityId, bucketMs?)` IPC: reads samples and timer events, calls core. | Storage test on a saved ride after reopen; serialization test. |
| S5-03 | `RideChart.tsx` in the History detail under the stat tiles. | Rendered test for gaps, measured zero, pause span, "Not recorded"; preview screenshots. |
| S5-04 | Core `analysis::compare` for two summaries plus the workout revision on `SavedRide` (from a started workout context). | Core tests for deltas with missing values and differing coverage; storage test for the revision on the list. |
| S5-05 | Compare picker and comparison view (summary columns, overlaid charts). | Rendered tests; preview screenshots. |
| S5-06 | Core `analysis::weekly_totals` and desktop `weekly_totals(weeks)` IPC with local-time week boundaries. | Core tests for ISO week edges, empty weeks, estimated distance, rides across midnight on Sunday; IPC test. |
| S5-07 | Weekly block above the ride list in History. | Rendered test; preview screenshots. |
| S5-08 | Acceptance record `docs/stage-5-acceptance.md`: two rides open and compare after restart offline, displayed values match `saved_activity` and FIT export, an athlete settings change leaves the analysis unchanged. | Packaged app run with simulator rides; evidence recorded. |

## Out of scope

Activity import, manual entries, running, a training calendar, recommendations, fitness or fatigue scores, FTP-based metrics, cloud, mobile UI, caching of series.
