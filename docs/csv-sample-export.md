# Export saved ride samples as CSV

Choose **CSV** under **Export format** in a saved ride. The UTF-8 file starts with a header row and uses commas and CRLF line endings. Each subsequent row is one stored canonical sample in sequence order. Samples follow one-second recording bins and can be shorter at boundaries. Rows are exported without averaging, interpolation or gap filling. Pauses have no sample rows, so elapsed time jumps. A jump alone cannot distinguish a pause from another recording gap.

## Schema version 1

| Column | Meaning and unit |
| --- | --- |
| `schema_version` | Integer `1` on every data row |
| `elapsed_s` | Sample start in seconds since recording start, including elapsed pause time |
| `duration_s` | Stored sample span in seconds |
| `timestamp_utc` | ISO 8601 UTC sample-start timestamp with milliseconds and a `Z` suffix |
| `power_w` | Signed watts |
| `heart_rate_bpm` | Beats per minute |
| `cadence_rpm` | Revolutions per minute |
| `speed_mps` | Canonical speed in meters per second |
| `trainer_speed_mps` | Original selected trainer or wheel speed retained alongside virtual speed, in meters per second |
| `distance_m` | Cumulative valid-segment distance in meters |
| `power_quality`, `heart_rate_quality`, `cadence_quality`, `speed_quality`, `trainer_speed_quality`, `distance_quality` | Stored quality for the corresponding value, either `measured`, `estimated` or empty |

Missing values and their quality fields are empty. Measured zero is `0`. Numbers use a decimal point regardless of locale. Text cells with comma, quote or line break are quoted per RFC 4180, with embedded quotes doubled. Text starting with `=`, `+`, `-`, `@`, tab or carriage return receives a leading apostrophe before quoting. Signed numeric readings retain their sign.

The file contains sample values and quality. Exact metric coverage, source and device IDs, timer and workout events, cues, and summary statistics stay in the local activity. Interrupted rides export their confirmed saved samples.
