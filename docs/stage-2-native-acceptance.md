# Stage 2 native file and guidance acceptance

Verified on 2026-10-18 against commit `a7e666e`, using its debug macOS app bundle. This is native application evidence, not mocked browser IPC or physical trainer acceptance.

## Isolation

Copied the built bundle to a temporary `Spinbert Stage2 Test.app`, changed only its test display/bundle identity and signed that local copy ad hoc. Started its existing debug simulator mode with `--simulate --recording-directory /private/tmp/spinbert-stage2-native-acceptance/data`. The test database was initially empty. The owner's already running Spinbert process was not closed, restarted or used. No real scan, trainer command, account, OS permission or network change was performed. The test copy was closed after saving; its process exited successfully while the original process remained running.

## Original fixture

Save the following project-authored material as `native-dialog.zwo`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<workout_file>
  <author>Original acceptance fixture</author>
  <name>Native dialog acceptance</name>
  <sportType>bike</sportType>
  <workout>
    <SteadyState Duration="10" Power="0.65"/>
    <IntervalsT Repeat="2" OnDuration="5" OffDuration="5" OnPower="0.9" OffPower="0.45"/>
  </workout>
</workout_file>
```

Expected execution order is 10 seconds at 65% FTP, then 5 seconds each at 90%, 45%, 90%, 45%. Total duration is 30 seconds.

## Observed file workflow

1. Selected ZWO and opened the genuine macOS file-selection dialog. Chose the original fixture using Go to Folder. The native preview showed five intervals and 30 seconds. The author omission notice disabled Import until explicitly accepted.
2. Accepted the notice and imported. The local library reloaded with the saved workout.
3. Prepared ZWO export. The repeat-flattening notice disabled Export until explicitly accepted. Opened the genuine macOS save dialog, cancelled it and observed that both preview and approval remained. Retried and saved `native-export.zwo` in the disposable test directory.
4. Selected FIT and prepared export of the same stored workout. Accepted the repeat-flattening notice and saved `native-export.fit` through the native dialog.
5. Imported that actual FIT file through the native open dialog. Its preview retained the five durations/relative targets. After accepting the metadata omission notice, a second immutable workout revision appeared in the library.

The actual ZWO output was parsed independently with Python's standard XML parser. Literal assertions confirmed five ordered SteadyState elements with durations `[10,5,5,5,5]` and FTP fractions `[0.65,0.9,0.45,0.9,0.45]`. This local check adds no Python client dependency.

The actual FIT output was decoded with the already pinned independent `fitparser` package through the local acceptance tool:

```sh
cargo run -p training-desktop --example verify_workout_fit --locked -- /path/to/native-export.fit
```

The tool checks CRC, workout File Id, cycling Workout, declared step count and sequential step indices, then prints decoded step fields for comparison. Literal comparisons against the original fixture confirmed durations `[10,5,5,5,5]` and both relative target bounds `[65,90,45,90,45]`. Flipping the final CRC byte produced a nonzero exit with `InvalidCrc`. An initial tool assertion incorrectly expected unsigned message indices; the independent decoder represents those composite fields as signed values. Correcting that verifier assertion required no encoder change. Focused strict Clippy and formatting pass for the tool.

## Native guidance and history

Saved FTP 240 W in the disposable profile. Prepared the imported FIT workout in Guidance mode. Native preview showed targets `[156,216,108,216,108]` W. Explicit Start began the recording and workout without trainer ownership or a connected device. The UI progressed through the intervals and reported completion at 30 seconds while recording continued. Explicit Finish saved the ride with 37,879 ms active/elapsed time.

The actual SQLite event stream contains exactly one Started, five Advanced and one Completed workout fact. The prescribed completion boundary is 30,000 ms; observed completion is 30,002 ms. Read-only activity history displayed those facts, no trainer-start observation and no issued procedures. Selecting its saved plan displayed recorded activation, the original FTP 240 W and the authored/resolved targets. No old context was used to reactivate a workout.

## Evidence limits

Local screenshots, accessibility snapshots, decoded fields, the output files and disposable database are retained under `/private/tmp/spinbert-stage2-native-acceptance`. They may be removed by temporary-directory cleanup. The repository records the fixture, procedure and expected results so this check can be repeated.

This run verifies the listed native file dialogs and one timed Guidance workflow. It does not establish every format mapping, ramp receiver behavior, physical ERG/resistance/slope, distance-ended hardware progression or D100 sleep/loss recovery. No external FIT/ZWO receiver was available or exercised. #41/#42 receiver acceptance and #44 physical acceptance remain open. Public distribution and its separate rights review remain outside this run. Stage 2 is not complete.

## Native simulated distance, ramp and override, 2026-10-18

A second run used the same isolated copy/database. The actual editor created `Native distance ERG acceptance`: 75 metres at 100 W, a ten-second 100→130 W ramp, then manual advance at 90 W. The existing synthetic FTMS source supplies 27 km/h and independent 183 W; no wheel circumference was entered. Reviewed ERG preparation disclosed ramp rounding up to 0.5 W. After explicit rounding consent and simulated ownership acquisition, Start committed the context and began execution.

The SQLite Advanced fact records exactly 75,000 mm at active time 10,000 ms, reason distance, calculated true. The ramp ends at 20,000 ms, observed 20,001 ms. A manual 120 W request arrived at 20,033 ms in the final manual interval. Workout time continued, the temporary override remained visible, and actual measured power stayed at the independent synthetic 183 W. Explicit Next at 42,583 ms ended the override and workout, with a confirmed simulator Stop. Recording continued until Finish at 47,981 ms. Native history retained the accepted override, issued/acknowledged targets and Stop separately from measurements.

The canonical saved ride distance is 359.8575 m, exactly 7.5 m/s × 47.981 active seconds. Native UI/history and FIT export diagnostics disclose speed-derived distance. The exported Activity FIT has 48 records and total/last-record distance 359.86 m. The independent `verify_fit` tool now compares positive distance against SQLite within centimetre quantization, in addition to its existing missing-distance checks. Its actual-file check and focused strict Clippy pass.

This run exposed a display defect: the workout's 75-metre prescription appeared as 0.08 km, and small progress could appear as zero. A failing rendered-component regression reproduced both. One shared workout-distance formatter now retains up to six fractional kilometre digits, the model's millimetre precision, across interval targets, progress, editor summaries and file previews. Default ride-dashboard formatting is unchanged. All 32 frontend tests and TypeScript/Vite pass after the correction. No distance accumulation or trainer-control policy changed. Physical acceptance remains open.

The corrected debug macOS bundle builds successfully. The separately identified simulator copy was restarted against the disposable store and its native preparation UI now shows the 75-metre prescription as 0.075 km. It was closed without starting another recording. The owner process remained untouched.
