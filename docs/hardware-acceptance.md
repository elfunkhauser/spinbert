# Device acceptance session

Record the build hash or artifact version, OS version, model, hardware revision and firmware. For each step record pass, fail or untested, the expected and observed result, and the action needed to recover. Use Diagnostics → Device report and review it before sharing. Omit addresses, serials and ride or health samples. A simulator, a successful build and a protocol acknowledgment each answer a different question from the rider feeling the intended load.

## TIW-139 · Borrowed KICKR and Elite Rivo

Run this checklist separately on each trainer. Agree on two comfortable watt targets with the rider and identify the Stop action before starting.

- [ ] Install the intended build, close other training apps, wake the trainer and scan. Record OS permission prompts, trainer generation, firmware and advertised services. Check the [firmware guide](compatibility.md).
- [ ] Pair under Trainer. Pedal and coast. Record whether watts respond, including zero or a gap, and the capability shown. If the trainer exposes only Cycling Power, pair as a power meter, record a guided ride and mark ERG unavailable.
- [ ] With the trainer pedalling, select the first ERG target, Start and select the second. Record requested versus confirmed watts and the rider's observation of each change separately. Pause or Finish. Record Stop acknowledgment and whether resistance released.
- [ ] Let a second app take control. Scan and pair again. Record whether the device disappears, allows data only, or explicitly rejects control. Close the other app and retry. Expect ownership without automatic Start or target replay.
- [ ] Interrupt and restore the Bluetooth connection. Confirm that missing watts become stale, reconnect and explicitly resume. Finish, reopen the saved ride offline and check the gap and source. Keep KICKR and Rivo results separate.

### Optional sensor and trainer control checks (TIW-141 and TIW-143)

- [ ] Wear a BLE strap, pair a wheel/crank sensor and enter the measured wheel circumference. Compare BPM, cadence and speed with a reference. Stop rotation, interrupt each sensor separately and reconnect. Record missing, recovery and whether any distance jumped.
- [ ] Pair the linked dual meter as one endpoint alongside the trainer. Select each power source in turn, drop the selected device and restore it. Compare live and saved source and watts with the reference. Both sources must never be summed.
- [ ] On each donor, open the resistance, incline and simulated grade tabs. Confirm that opening a tab sends no command. Record the advertised features, range bytes, usable levels or grade range, and the reason for each unavailable mode. With active ERG, change mode and request a setting. Wait for confirmed Stop before applying the new load. Try two rider-approved settings and one off-grid or out-of-range value. Record requested and confirmed values, felt load and Stop. Reconnect and verify ownership without replay. Leave physical response unqualified until observed.

## TIW-142 · Install and ride on each physical platform

Repeat on a physical iPhone (signed development build), Android phone (sideloaded APK), Mac, Windows BLE PC and Linux BLE host. Record signing/install instructions used, BLE adapter, actual artifact and host. Use the same qualified trainer and strap where possible. [Build instructions](../apps/desktop/README.md#phone-debug-builds)

- [ ] Use a clean app installation. Launch offline, deny Bluetooth, scan and record the feedback. Grant permission in OS settings, reopen when required and pair both devices.
- [ ] Ride offline. Check watts and HR, start ERG at an approved target, pause, finish and reopen the saved ride. Record acknowledgments, missing samples and persistence.
- [ ] In a second ride, interrupt one link, lock or sleep the host, then unlock and recover. Relaunch with saved equipment. Record actual sleep duration, whether reconnect required a retry, and whether Stop was confirmed. Require explicit rider action before any target resumes.
- [ ] Attach a sanitized result for this artifact and host. Keep every other platform open until its physical run.

## TIW-145 · Paired Click V2

- [ ] Record both sides and firmware. Connect both pods in Remote settings, use the arrows to reach a selection menu, confirm with A and cancel with B. Record one action per press and release.
- [ ] On a rider-approved ERG target, test Plus and Minus (±5 W), then configured Y and Z. Record the chosen bindings, confirmed target or workout transition and button side. Hold each button and test mirrored input. Verify a held or mirrored press cannot apply two actions.
- [ ] Test an unavailable action and loss of trainer ownership. Disconnect one pod while holding a button. Confirm the ride continues independently and reconnecting causes no action until a fresh press.
- [ ] Leave both pods idle for at least 90 seconds, then repeat navigation after host sleep and again the next day. Record elapsed idle time, activation or reconnect needs, and buttons still working. Leave unobserved buttons or firmware versions unqualified. [Existing button evidence](protocols/click-v2.md)

## TIW-146 · One generic HID remote

- [ ] Record the requested rider action, exact remote model, mode and host OS. Pair through the OS as a keyboard. With Spinbert in front, record the keys delivered and the focused control's response.
- [ ] Try one short press, a held key, a text field, an open dialog and a paused ride. Expect normal focus and text editing, modal boundaries and at most one workout action per deliberate press. Record OS-consumed keys separately.
- [ ] Background Spinbert, press once, then wake and return to the app. No background or buffered press should change the ride. If the OS consumes every key, record unsupported on that host. Keep dedicated bindings open until a specific device and action pass.
