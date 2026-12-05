# Physical Bluetooth permission change on 2026-10-16

The owner revoked only Spinbert Bluetooth permission during a new D100/H10 recording in the packaged app containing `94b15cc`. Both streams were confirmed in saved fragments before the change. The macOS dialog explicitly stated that Spinbert retained Bluetooth access until quit and offered Quit & Reopen or Later. This OS behavior prevents treating the toggle alone as immediate permission loss in the running process.

## Restart and denied access

At the next app observation, Spinbert had already restarted. The agent did not observe the quit action or perform a normal Finish before that restart. Spinbert recovered the same test activity as interrupted with reason `process_recovery`, 92,679 ms elapsed and active, 177 fragments, and two stored events. The recording did not resume automatically. There is no claim of a graceful finish, exact physical crash-loss measurement, or same-process permission recovery.

Scan with permission denied displayed `Allow Bluetooth access in system settings, then retry.` No live sensor values were shown. Saved history remained accessible and FIT export worked without Bluetooth permission.

Read-only SQLite validation confirmed the same interrupted activity, contiguous fragment sequence numbers, positive contiguous spans of at most 1,000 ms, fragment duration sum equal to active time, and finite power, HR and speed throughout the saved portion. Cadence and distance remained absent. SQLite quick_check passed. Independent FIT CRC/message and saved-fact comparison passed: 93 records, 92.679 seconds elapsed and active, matching power/HR summaries and absent distance. The local file is `spinbert-permission-recovery-2026-10-16.fit`; raw data is not committed.

## Restored permission

The owner re-enabled permission and reported Spinbert open again. The first scan found both D100 and H10. Sequential Connect actions restored fresh power, estimated speed and HR without changing the Bluetooth radio or sensor power. No recording remained active during this recovery check.

This passes the macOS permission-change workflow observed here: restart-mediated revocation, interrupted-activity recovery and export, actionable denied-access feedback, and successful device use after permission restoration. Immediate revocation while the process remains alive was not exercised because macOS deferred the change. The existing `permission_or_adapter_loss_does_not_end_recording` integration test covers an injected runtime PermissionDenied event, not this OS restart path.
