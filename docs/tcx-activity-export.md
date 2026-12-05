# Export a saved ride as TCX

Select **TCX** under **Export format** in a saved ride and choose **Export as TCX**. The app writes a TrainingCenterDatabase v2 document with one Biking activity and one lap. Lap time is the saved active duration. Each active timer segment with samples gets its own track, using UTC sample-start timestamps with millisecond precision. Pauses have no trackpoints.

| TCX field | Saved data |
| --- | --- |
| Trackpoint Time | Ride start UTC plus the sample start offset |
| HeartRateBpm, Cadence | Beats per minute and revolutions per minute, rounded to integers |
| Trackpoint DistanceMeters | Cumulative valid-segment distance in meters, which can include estimates |
| TPX Speed, Watts | Canonical meters per second and rounded watts in ActivityExtension v2 |
| Lap DistanceMeters | Last available distance, or `0` when the ride has no recorded distance |

Missing trackpoint metrics are omitted. Measured zero is retained where TCX allows it. Signed negative power and integer metrics outside TCX field ranges are omitted, including zero heart rate. Calories are unavailable and the mandatory lap Calories field uses zero. GPS positions, workout cues and targets, raw trainer speed, source identity, exact metric coverage and estimate flags are absent. An interrupted ride contains only its confirmed saved portion. The native save dialog and complete-file write are shared with FIT export.

## Schema and importers

Checked on 2026-12-02. Generated files validate against Garmin's [TrainingCenterDatabase v2](https://www8.garmin.com/xmlschemas/TrainingCenterDatabasev2.xsd) and [ActivityExtension v2](https://www8.garmin.com/xmlschemas/ActivityExtensionv2.xsd) schemas.

- **Strava** supports TCX version 2 and maps `Activity Sport="Biking"` to a ride. From trackpoint extensions it names only `Watts`, mapped to power. From the lap it uses only `Track`, `TotalTimeSeconds`, `DistanceMeters` and `Calories`. Strava can therefore show zero calories for a TCX upload, because Spinbert has no calorie value. Files without positions are marked stationary. See [Uploading to Strava](https://developers.strava.com/docs/uploads/).
- **Garmin Connect** imports `.tcx` files up to 25 MB with fewer than 99,999 data points, and `.fit` files up to 50 MB. See [How to Manually Upload Activities to Garmin Connect](https://support.garmin.com/en-US/?faq=Ht3ZP52Kju075uKvqTqu99). Spinbert writes one trackpoint per stored sample, roughly one per second.

Neither import has been tried with a real account. For Strava and Garmin Connect, FIT remains the default and preferred format; it carries sport and sub-sport and no calorie field.
