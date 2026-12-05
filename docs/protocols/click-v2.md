# Click V2 remote compatibility

Current evidence establishes firmware, GATT and multiple keypad states. The paired desktop adapter and configurable card/control navigation are implemented. End-to-end physical UI and lifecycle acceptance remain open.

## Scope and boundaries

Connect to the controller's own BLE service. Do not enable a proprietary trainer relay or open another trainer-control session. Controller activation/notification subscription is distinct from FTMS trainer control. Initial inventory must issue no trainer Control Point commands and must not update firmware, reboot the controller or respond to cloud-unlock challenges.

Keep OS connections and subscriptions in the desktop host. Parse protocol bytes independently of OS APIs and normalize them to generic button inputs. Reuse existing recording/workout/control admission and generation fencing. Buttons are not measurements. Do not add Click to `MeasurementProtocol`, create a separate remote crate, or implement a second workout/trainer engine.

Pause/Resume controls the ride. A workout paused by the ride or system sleep resumes with it once the workout's inputs and trainer control are ready. Workout safety pauses and an explicit trainer Stop or Pause require Resume workout. Next interval is valid only where the existing workout UI permits it. The initial target action is a bounded power nudge through the same native admission used by manual controls, not a direct write from a BLE callback. No virtual gears or spindown are included.

## Reference and license review

- The [BikeControl maintainer's Click V2 guide](https://bikecontrol.app/blog/zwift-click-v2-with-other-trainer-apps/) describes right-side-only operation without a daily unlock, and paired-controller operation with additional unlock restrictions. These are third-party hardware reports, not verified behavior of this owner's firmware.
- BikeControl's [current license](https://github.com/OpenBikeControl/bikecontrol/blob/main/LICENSE) is a custom Non-Commercial License; the notice retains GPL-3.0 for older releases. No implementation code from that repository is imported. Its app being source-available does not make it an MIT dependency.
- The separate [OpenBikeControl protocol specification](https://github.com/OpenBikeControl/openbikecontrol-protocol) is MIT-licensed. A bridge is an alternative route only if explicitly selected, not an additional required component.
- Independent direct-BLE reference: [zwiftboard at commit 9c48ebba8ffbe65f1fb9d9899795d7a6b50bf291](https://github.com/thomaschampagne/zwiftboard/tree/9c48ebba8ffbe65f1fb9d9899795d7a6b50bf291), with its [MIT license](https://github.com/thomaschampagne/zwiftboard/blob/9c48ebba8ffbe65f1fb9d9899795d7a6b50bf291/LICENSE) and [`internal/zwift/protocol.go`](https://github.com/thomaschampagne/zwiftboard/blob/9c48ebba8ffbe65f1fb9d9899795d7a6b50bf291/internal/zwift/protocol.go). It is a Windows implementation; its platform behavior is not assumed to hold on macOS. Its own README requires both pods connected while mapping right-pod buttons. Do not infer independent right-pod operation from the product name.
- [Official Zwift firmware notes](https://forums.zwift.com/t/zwift-click-v2-firmware-release-notes/650169) identify published versions. The installed firmware must be read from the actual controller; no update is part of this work.

Protocol facts can guide an independent bounded Rust parser. Retain upstream MIT attribution if implementation material is adapted. This is an engineering provenance decision, not a trademark, patent or general legal clearance.

## Candidate wire contract to verify

| Item | Referenced value, not yet confirmed locally |
| --- | --- |
| Service | `00000001-19ca-4651-86e5-fa29dcdd09d1` |
| Async notification | `00000002-19ca-4651-86e5-fa29dcdd09d1` |
| Sync RX write | `00000003-19ca-4651-86e5-fa29dcdd09d1` |
| Sync TX indication | `00000004-19ca-4651-86e5-fa29dcdd09d1` |
| Manufacturer classification | Company `0x094a`; first device-type byte `0x0a` right / `0x0b` left. Do not retain the remaining advertisement bytes. |
| Controller activation | `RideOn` followed by `02 03`, then `00 08 00`, then `00 08 10`, with bounded spacing. No trainer Control Point writes. |
| Button frame | `0x23` followed by protobuf; field 1 is an active-low uint32 button bitmap. Unknown/malformed traffic must not become an action. |

Cloud challenges, reset/reboot commands and trainer `FC82` relays are excluded from the initial route. Raw challenge contents, device addresses, serials and private identity fields must not enter committed fixtures. Reports may retain sanitized service/characteristic UUIDs, firmware/model, controller side, elapsed times, bounded button packets and explicit missing/error results.

## Hardware acceptance still required

Record exact firmware and a side/button matrix. Verify a fresh connection, neutral baseline, each supported press/release, duplicate and held events, idle behavior, disconnect/reconnect, and next-day behavior. Mirrored events from both pods must not produce duplicate actions. Reconnect must not turn a held button into an automatic action.

The initial no-go must remain visible if useful buttons cannot be read reliably without an account or recurring reset. No supported mode is selected before the first physical inventory.

## Initial local inventory

2026-10-26: the right controller reports firmware `1.1.0`, manufacturer `Zwift Inc`, and the expected Async/RX/TX characteristics under service `0000fc82-0000-1000-8000-00805f9b34fb`. The reference service UUID alone is insufficient. Accept the observed service only on a controller classified by its manufacturer advertisement; never enable a trainer relay. This first attempt performed no activation writes and confirmed disconnect. Button capture and left-side inventory remain pending.

## Implementation decision

Reuse `BleTransport` connection cleanup and the recording actor. A second remote actor would duplicate lifecycle ownership. Keep controller discovery separate from measurement eligibility and primary trainer selection. A companion left connection may be necessary; only the verified action source may dispatch inputs.

The owner-selected card interaction is UI context, so the adapter delivers generic button events to the existing frontend actions instead of introducing another native training-action processor. Events retain native receipt time; a connection-scoped callback token rejects retired connections. Native disconnect also checks the registration ID, so old UI cleanup cannot close a replacement. The frontend rejects events older than 500 ms, unfocused input and events preceding focus/view/manual-input changes. Training shortcuts additionally reject input preceding workout/recording/trainer-generation or binding changes. Existing Rust command admission remains authoritative for training transitions, trainer generations, dispatch revisions and workout cursors. Require release before arming; held/repeated/mirrored frames cannot repeat an action.

Paired navigation and the right-only fallback use the owner-approved mappings below. UI and remote nudges must share one native policy and the existing manual-control/history path. Require a valid initial ERG target before nudging; do not derive resistance from measured watts. Direct numeric entry remains available. No auto-repeat or chord actions in the first version.

### Capture a Play, Ride or Click report

1. Close other apps connected to the controllers, wake each controller and enable Bluetooth. Use a packaged Spinbert debug build. Choose an absolute report path in a writable folder and make sure its sibling `.stop` file is absent.
2. Launch the debug executable with `--inspect-input` and the report path. For example, from a Windows debug build directory run `.\training-desktop.exe --inspect-input "$env:TEMP\controllers.json"`.
3. After the capture-ready message, press and release one button at a time and note their order. The capture ends after ten minutes. To finish early, create the sibling file (for the Windows example, `New-Item "$env:TEMP\controllers.stop" -ItemType File`). Wait for the process to finish cleanup and write the JSON.
4. Review the report and share it privately with the build provider along with the controller model, buttons tried and app build. Keep raw reports out of the repository.

Inspection includes every fresh advertisement with company `0x094a`. Each entry in `pods` records the first manufacturer byte as `deviceType` (decimal, or null if absent). Packet and press records use a zero-based `podIndex` so identical types stay distinguishable. Normal pairing remains limited to Click V2.

The diagnostic attempts the documented Click activation only on the controller RX characteristic. A decoded keypad response after activation starts is `accepted`. A `0xff` response is `challenge` and takes precedence over keypad traffic. Successful writes without a recognized reply are `no_response`. A setup or write failure is `error` for that device. Setup responses count toward the result but do not produce captured presses. These outcomes describe this probe and do not establish Play or Ride compatibility.

The diagnostic reads only public firmware, model and manufacturer fields. It retains up to 512 packet summaries and 512 press edges. Only a bare, decoded keypad bitmap retains bytes. The diagnostic sends no challenge replies, trainer writes, firmware or reset commands. Cleanup unsubscribes and checks disconnection.

## Paired capture, 2026-10-26

Both classified pods connected and reported firmware `1.1.0`. Both accepted the three documented controller activation writes under service `fc82`. Neither connection constructed a trainer writer. Cleanup unsubscribed and confirmed disconnect; the diagnostic process exited successfully.

The 90-second capture retained 386 bounded packet summaries. Right emitted 58 keypad frames containing Plus and released states. Left emitted 300 keypad frames containing Minus, Plus and released states. Repeated held/released states occur. Left also emitted challenge-type notifications; their contents were not retained and no response was sent. A/B/Y/Z and arrow presses were not observed. These results establish parsing evidence for Plus/Minus only; they do not establish physical labels for any other bit.

Use right-origin Plus and left-origin Minus only if this limited route is selected. Ignore mirrored left-origin Plus rather than deduplicating independent actions by an arbitrary timeout. The capture does not establish standalone right operation, the reason for the last right frame at 45 seconds, idle reconnection or later-day reliability. Those remain open compatibility tests, alongside explicit button-by-button confirmation and actual action execution. No full-support or completed-ticket claim follows from this capture.

The owner confirmed pressing all requested buttons individually during this capture. Despite that sequence, no A/B/Y/Z or arrow states arrived. The initial direct route is therefore limited to Plus/Minus. Do not advertise the additional controls or silently invent a mapping for absent events.

## Parser implementation

`training-core::input::click::decode` independently decodes the bounded protobuf keypad frame. It validates the entire message, uint32 overflow, field identity, duplicate bitmap fields, wire types and unknown-field lengths. Reserved pressed bits reject the frame. Unit fixtures retain only the three identifier-free captured states: released, Plus and Minus.

`training-core::input::ButtonEdges` has no controller or training policy. A valid released state arms it; one single-button state emits once. Held states, chords, malformed input and explicit reset require another valid release. The diagnostic uses separate trackers per pod and reports decoded bits and edges. It does not dispatch training actions.

## Follow-up capture limits

The next capture reached its 512-packet bound after 74,829 ms. Both pods were still connected at that point. It contained further pressed, released and chord states, so it is active-session evidence, not a 90-second idle pass. The edge tracker emitted single-button transitions and suppressed held/chord transitions. Physical-label correlation still needs a controlled single-button sequence before selecting a production mapping. The full Rust workspace passes 503 tests, including four new parser/edge tests; strict workspace-target Clippy, formatting and core isolation checks pass. These checks do not constitute trainer-action hardware acceptance.

## Corrected button evidence and capture duration

A later paired capture contains right-pod bitmap states `0x10`, `0x20`, `0x40` and `0x80`, as well as mirrored states and arrow bits on the left. Therefore the earlier absence of these states is not a permanent firmware limitation. Their physical-label correlation is still unconfirmed: this capture filled the old 512-packet budget in 17,508 ms, so it cannot safely correlate the subsequent individual prompts. Do not claim the requested controlled Plus/A test passed.

The diagnostic now retains at most 512 raw packet summaries while continuing for the full 90 seconds. It separately retains at most 512 single-press edges with original pod and capture-relative timestamp, reports omitted counts and prints edges as they arrive. Saturation of raw examples cannot silently shorten the hardware test. Omitted edge records mean the mapping capture is incomplete. Both bounds remain independent of controller traffic rate.

Receipt timestamps are now captured in the notification-forwarding task, before queueing. Pre-ready setup notifications are excluded from the controlled capture, so activation backlog cannot be mistaken for a later user button press.

A notification queue overflow is now an explicit incomplete-capture error, separate from bounded report retention. Cleanup tracks a candidate before attempting connection, including timed-out setup.

## Controlled Plus correlation

The corrected 90,005 ms capture received the owner's single right Plus press at 82.7 seconds. Right and left both reported `0x1000`, followed by released state `0`. Both pods were still connected at the end, and no queue/report overflow occurred. The first press produced no action edge because no valid released baseline had yet armed either tracker. This is intentional reconnect safety, not a failed decoder. The first press/release arms input; subsequent presses can emit actions. No trainer action was dispatched.

For interactive correlation the diagnostic now allows at most ten minutes. Create a local sibling file with extension `.stop` to end early through normal unsubscribe/disconnect cleanup. The stop file must not exist at launch. This avoids another connection cycle between each physical-button prompt. Reports include the actual duration and whether the caller requested an early end. A stopped or button-active capture is not an idle test.

## Selected route after controlled correlation

Use direct BLE with both pods connected, firmware `1.1.0`, observed service `fc82`, and right-origin actions only. The 223,570 ms controlled session ended on its stop file with both pods still connected, no transport/edge overflow and confirmed disconnect cleanup. Raw retention omitted 247 repeated summaries; all 27 retained press edges remained available. It is not a full 90-second idle pass: only about 44 seconds followed the final button press. Right-only operation, extended idle, left arrows and later-day reconnection remain explicitly pending. No cloud unlock, reset loop, trainer relay or bridge is selected.

| Physical button | Verified bitmap | Observed origin | Initial application action |
| --- | --- | --- | --- |
| Right Plus | `0x1000` | Right, mirrored left | +5 W |
| Right A | `0x0010` | Right, mirrored left | Enter card / confirm control |
| Right B | `0x0020` | Right, mirrored left | Back / cancel |
| Right Y | `0x0040` | Right, mirrored left | Configurable; default pause/resume |
| Right Z | `0x0080` | Right, mirrored left | Configurable; default next interval |
| Left Minus | `0x0100` | Left only | Configurable; default -5 W |

B, Y and Z each produced one right and one mirrored left edge following their individual prompts. A produced the expected dedicated bit, although that phase also contained other presses, so it is weaker isolated-correlation evidence than B/Y/Z. Plus has its separate isolated capture above. Production must ignore the companion left action stream and must not infer a second action from mirrored input.

## Owner-approved navigation and settings, 2026-10-26

Left arrows select visible cards spatially. A enters a card and focuses its first enabled control; arrows then navigate controls. A confirms the focused action. B cancels a choice or returns to card navigation. Disabled/hidden controls are excluded; an open app dialog keeps navigation inside itself. Native OS dialogs still use their ordinary OS interaction. Text entry still uses the keyboard; watt shortcuts work through the shared native target command. Focus is visible on the selected card and control.

Settings → Remote control connects/disconnects the controller pair and configures Plus, Minus, Y and Z. Arrows/A/B remain fixed to preserve navigation. Defaults are +5 W, -5 W, Pause/Resume and Next interval. Alternatives include opening Ride/Workouts or no action. Preferences are versioned local UI storage, with validation, reset and an explicit persistence-error state. No account or cloud sync is required.

UI confirmations reuse existing enabled buttons and handlers. On Ride, power shortcuts also use the existing +/- handlers, synchronously cancelling any pending numeric draft; outside Ride the editor is unmounted and the shortcut calls the same Rust nudge API directly. The Pause/Resume shortcut calls the same ride actions as the on-screen controls. Power shortcuts and on-screen +/- use one typed `PowerNudge` rule in Rust. The recording actor resolves queued/pending/acknowledged power immediately before ordinary manual-command admission. A rejected requested target is never a base. An initial ERG target is required. Exact steps outside the trainer's validated range/grid are rejected, with no implicit rounding, clamping, measured-power fallback or trainer Start.

Both pods use the existing BLE connection owner and cleanup. Buffered setup notifications are drained only after both pods finish setup, before Ready; the scheduling-gap baseline is captured at that boundary rather than at eventual task startup. Only the left stream supplies arrows/Minus; only the right supplies Plus/A/B/Y/Z. Disconnect retires the pair's input channel; trainer/recording connections remain independent. Sleep or a native scheduling gap longer than two seconds retires input and requires reconnect, without replaying buffered input or trainer targets. The normal app does not log raw keypad/challenge frames.

## Right controller only

With firmware `1.1.0`, Spinbert can connect to the right pod alone. Settings shows **Right controller only** until a connected left pod produces an arrow or Minus. Mirrored right buttons and neutral frames on the left do not enable navigation. A left challenge or lost left connection returns the right pod to its fixed shortcuts. A challenge receives no reply. A connected left pod can restore paired mode by sending usable left input. If the left pod was asleep during discovery, wake it and reconnect both pods.

| Right button | Right-only action |
| --- | --- |
| Plus | +5 W |
| B | −5 W |
| Y | Pause or resume the ride |
| Z | Next interval |
| A | Unassigned |

Paired preferences apply again when left input is available. The fallback uses the same ride commands, power limits and release-to-arm rule. **Untested on hardware.** Check with the left pod asleep, after several minutes idle, after reconnect, and again the next day.

## Verification and remaining acceptance

The Rust suite covers parsing, neutral rearming, source selection/mirroring, exact range/grid handling, rejected-target exclusion, concurrent 135→140→145 W simulator nudges and stale trainer generations. Frontend tests cover configuration validation, two-level navigation, disabled/hidden controls, modal boundaries and hidden active subpanels. Strict Clippy, formatting, core isolation, TypeScript/Vite and the macOS debug bundle pass.

Native App Control verified the settings section, changing Y, persistence after quitting/reopening the isolated simulator, restoring defaults and the simulator's explicit refusal to connect physical controllers. The owner's real app/trainer were left open; no trainer target was written during this UI QA.

On 2026-10-26, the app displayed Ready with both physical controllers connected. The owner confirmed card selection, visible focus, A entry, arrow navigation inside a card, and B return to card selection.

The app now displays feedback when a watt, pause/resume, or next interval shortcut cannot run. On 2026-11-11, an isolated browser test delivered synthetic Click events through the desktop IPC channel. Plus, Y, and Z showed the expected messages and sent no training commands while unavailable. Y then sent the existing recording Pause command when the fixture reported an active recording.

Physical checks remain open for A confirmation and B cancellation in a selection menu, ±5 W, configured Y and Z, disconnect and reconnect, sleep, longer idle, and later-day reconnect.
