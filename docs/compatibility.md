# Will my trainer work with Spinbert?

Wake the trainer by pedalling. Open **Settings → Equipment → Scan Bluetooth** and choose the trainer under **Trainer · Bluetooth FTMS**. A connected trainer can send watts even when it cannot change resistance. Spinbert records the watts the device sends, including its own power estimate. For a meter or a trainer that broadcasts only Cycling Power, choose **Power meter** and ride a guided workout.

| Capability | Tested (physical evidence) | Standard expected to work | Not supported |
| --- | --- | --- | --- |
| Watts | Van Rysel D100, firmware 0.108, private macOS build. [Recording](hardware/stage-1-2026-10-12.md) | FTMS Indoor Bike Data with power, or a BLE Cycling Power meter (0x1818). Select a single source if both report watts. | ANT+-only meters, combining independent left and right transmitters. Pair the meter's combined output. |
| ERG, Start and Stop | D100 0.108 on macOS, including automatic ownership and Stop. [Build and results](stage-2-acceptance.md) | FTMS (0x1826), a target-power feature, a readable watt range, working control/status subscriptions and acknowledged control. | Trainers with passive resistance or only proprietary control. |
| Resistance | D100 0.108 advertises resistance. Awaiting a physical test. | Target-resistance bit and a usable 3- or 6-byte range. The rider chooses levels on the displayed grid. | Missing feature, invalid range or no two usable levels. |
| Incline and simulated grade | D100 0.108 advertises simulation. Awaiting a physical test. | Incline needs the direct-inclination bit and range. Simulated grade needs the simulation bit. The range must include zero on its grid and fit within ±25%. Only simulation-only trainers with no incline range use −10% to +10%. Opening either tab leaves the trainer at its current setting. | D100 direct inclination (feature absent), unreadable advertised ranges and proprietary lift commands. |
| Heart rate | Polar H10 on the private macOS build, recorded alongside D100 for 66 minutes. H10 firmware was not recorded. [Recording](hardware/stage-1-2026-10-12.md) | BLE Heart Rate Service (0x180D) from a worn strap or a device in HR broadcast mode. | ANT+-only HR or a watch that does not broadcast BLE HR. |
| Cadence and wheel speed | No external sensor qualified | BLE CSC (0x1816) or Cycling Power revolution counters. Enter measured wheel circumference for wheel-derived speed. FTMS cadence works when the trainer sends it. | Cadence inferred from watts. D100 0.108 has no cadence sensor. |
| Remote buttons | Paired Click V2, firmware 1.1.0, macOS. Physical keypad and navigation checks only. The right-only fallback still needs a hardware test with the left pod asleep, several minutes idle, reconnect and a next-day retry. [Buttons and outstanding cases](protocols/click-v2.md) | Ordinary foreground navigation for keys the OS delivers. Each HID remote needs a test. | Virtual shifting, steering, private or encrypted remotes and dedicated generic HID workout bindings. |

## Check the model and firmware

- For FTMS, use KICKR v4 **3.5.1** or later, v5 **4.2.3** or later, or original CORE **1.1.1** or later. Wahoo also mentions FTMS in the v5 4.2.1 notes. Check the generation and installed version in the Wahoo app and close it before pairing. These models are expected to work on qualifying firmware. [v4 notes](https://support.wahoofitness.com/hc/en-us/articles/360000219840-KICKR-v4-2018-Firmware-Release-Notes) · [v5 notes](https://support.wahoofitness.com/hc/en-us/articles/360016826680-KICKR-v5-2020-Firmware-Release-Notes) · [CORE notes](https://support.wahoofitness.com/hc/en-us/articles/360000217839-KICKR-CORE-Firmware-Release-Notes)
- Elite Rivo advertises FTMS and estimates watts. Pair the trainer for watts and ERG. Its optional Cog and controls need separate qualification. [Elite Rivo](https://www.elite-it.com/en/home-trainers/smart-trainers/rivo)
- Garmin lists Cycling Power and CSC for Tacx NEO 2T and Flow Smart. Pair them as sensors for data only. Their documented control path uses FE-C over BLE. [Garmin model table](https://developer.garmin.com/tacx-trainer/overview/)

## If pairing stalls

1. If the list is empty, wake the trainer or sensor and scan again. Wear the HR strap with its electrodes damp. Close competing apps on the phone or head unit if they occupy the device's Bluetooth slot.
2. If access was denied, grant Bluetooth access in system settings (Nearby devices on recent Android versions), return to Spinbert and scan again. Follow any OS request to reopen the app.
3. **Data only** means measurements can continue. **Trainer control ready** means Spinbert has acquired control. Each mode shows its usable range or explains why it is unavailable. If another app owns the trainer, close it, then choose **Retry trainer control** in Trainer settings. If communication timed out, disconnect and reconnect before selecting a new target.

## Report an unlisted device

Connect the trainer or sensor and open **Settings → Diagnostics → Preview device report**. Edit the preview as needed and choose **Copy device report**. Send it to the person who supplied your build along with the app version or build hash, OS version, model revision, the action you tried, and what the trainer and app each did. If pairing failed before a report was available, send the error text instead. A physical ride qualifies only the capabilities and build actually checked. [Test protocol](hardware-acceptance.md) · [Desktop and phone build instructions](../apps/desktop/README.md)
