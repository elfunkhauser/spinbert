# Wheel circumference

Stage 1 connects the existing Rust wheel model and SQLite settings to the desktop. Connected CSC and Cycling Power sources expose a circumference form after an actual wheel measurement. Crank-only sources do not need a circumference and have no form.

## Settings and ownership

The native command validates whole-number millimeters from 1 through 10000 using `WheelCircumference::from_mm`. Clear removes the stored value. The recording actor checks source eligibility, persists the value, and applies it through the existing `SourceSelector` setter. React renders the generated status and submits settings; it calculates no wheel metrics.

Settings use the app-generated device ID for this installation. Connect and reconnect load SQLite before establishing the wheel baseline. Identifiers are not guaranteed stable across operating systems, adapter changes, or device identity changes. There is no automatic circumference inference or default circumference.

## Recording boundaries and failures

A changed or cleared circumference resets wheel speed and distance baselines. Only wheel packets received strictly after the change boundary can establish a new baseline. Delayed packets and packets with the same timestamp cannot bridge that boundary. Independent power and crank cadence remain usable. Saving the same value does not reset counters.

Previous saved samples and accumulated ride distance stay unchanged. Fresh baseline notifications enable estimated wheel speed and subsequent distance increments. Clearing the value makes wheel speed unavailable and stops further wheel distance increments.

A failed SQLite write leaves the previous stored and active value unchanged. A failed setting read disables derived wheel metrics and reports the storage error while independent metrics continue. If persistence succeeds but the recording cannot apply its boundary, the error explicitly reports that the setting was saved and asks the user to finish saving and reconnect.

## Verification on 2026-10-10

All 125 workspace Rust tests and 16 JavaScript tests pass. Strict Clippy, formatting, TypeScript, Vite, core isolation, and the debug macOS bundle pass.

Real temporary-database tests cover persistence, reconnect and restart restoration, injected write failure, crank-only rejection, and invalid native values without changing the stored or active setting. Core tests cover delayed and equal-timestamp packets, retained power and cadence, fresh wheel baselines, unchanged-value saves, and removal.

The rebuilt native app used synthetic sources and `/private/tmp/spinbert-s1-25-ui`, separate from the owner's database. Observed results:

- Saving 2100 mm produces 15.1 km/h, explicitly estimated.
- Entering 0 shows native HTML validation and retains the saved 2100 mm.
- Changing to 2200 mm during recording clears current speed until fresh readings, then produces 15.8 km/h.
- Clearing removes current speed while preserving accumulated ride distance.
- Reconnect and a full process restart restore 2100 mm for the same synthetic identity.
- A simultaneous crank-only source produces 120 rpm without a circumference form.
- Finish saves the 52-second synthetic ride; it remains in history after restart.
- Visual inspection confirms the form, status, and buttons fit the equipment section.

No physical wheel-sensor, Windows, or Linux acceptance is claimed. These checks do not replace Stage 1 long-run, offline, FIT interoperability, or physical suspend acceptance.
