# Local backup and restore

S1-23 / #102, implemented on 2026-10-10.

## Use

Open Settings → Local data. Create backup opens a native save dialog for a single `.sqlite` file. It includes committed activities, samples, source metadata, events, wheel settings and immutable athlete-setting revisions. It excludes queued recording changes, exported files and the webview's color preference. An active ride can continue while the snapshot is copied.

Restore backup opens a native file picker and validates a private staged copy. The replacement warning lists its scope. Keep current data is the default; only Replace from backup permits replacement. Finish saving the current ride first. Recording, paused, finishing, in-flight writes and unsaved fragments/events prevent replacement in the recording actor, even if the frontend status is old. The storage worker independently rejects active saved rows.

Restored unfinished rides become interrupted without auto-resume. History reloads, capture counters reset, and sensor links disconnect. Reconnect sensors to load restored wheel settings. An `activities-before-restore-*.sqlite` file in the `restore-recovery/` folder beside the live database contains the previous committed data. Its path appears after success. Select that file through Restore backup to undo the replacement. A successful restore keeps its own recovery copy and attempts to delete older copies. A failed replacement leaves its recovery copy if the snapshot was saved before the failure.

## Storage guarantees

The existing SQLite worker creates a pinned read transaction. SQLite's online backup API copies that snapshot outside the recording actor and writer thread. Backup uses a private temporary file, file sync, atomic destination replacement, and directory sync on Unix. It never copies just the live WAL main file.

Restore accepts schemas v1 through v13 and migrates older supported versions to v13 in a private copy. It compares the exact known schema before migration, rejecting added triggers/views/tables and unsupported versions. Integrity and foreign-key checks precede migration and canonical history/domain validation. Live database, WAL/SHM, lock paths and existing filesystem aliases are rejected. Special files and symlinks are rejected before open. Input files with WAL/SHM companions are rejected; choose a completed single-file backup.

Before replacement, the worker retains a synced online snapshot of the original. It attaches the private, validated candidate and replaces canonical table contents in one immediate transaction. Failure before commit rolls back. Process termination releases the SQLite transaction and the process lease; startup reads the original committed state. Post-commit cleanup cannot turn successful replacement into a reported failure.

A held sibling `.lock` file permits one cooperating Spinbert writer per configured database path. A second app instance can show live telemetry but cannot record against that database. The OS releases the lease after termination; do not delete the lock file while Spinbert is open. Arbitrary external SQLite editors do not honor this lease and are unsupported while the app is using the database.

## Limits and privacy

Backup/restore is local and plaintext. On Unix the private staged and recovery files use owner-only access. User-selected backup destinations may belong to synced folders; Spinbert does not upload them. Copies can contain biometric training records, device identifiers and timestamps. Activity deletion does not erase existing backups or recovery copies. These files need their own retention policy.

Maintenance is bounded to one operation. Limits are 1 GiB per SQLite file, 100,000 activities, 100,000 samples and 4,096 source rows per activity, and 4,096 bytes per metadata/event cell. Per-activity collections are bounded before reusing the canonical history validator. Athlete settings are bounded to 100,000 revisions and 64 KiB per JSON document; their core validation and revision/effective-time consistency checks run on every staged row. Restoring an older backup with no athlete settings clears current settings rather than retaining unrelated live values. Larger backups are rejected without replacing existing data; a future streaming validator can raise this ceiling without duplicating domain rules.

Copy loops and SQL work have a cooperative 60-second limit per phase. Filesystem calls, native dialogs and OS flushes can take longer; this is not a hard wall-clock timeout. This maintenance limit is separate from the ten-second recording-loss budget. No archive extraction, cloud sync, merge, encryption, automatic backup schedule, or byte-identical file swapping is included.

## Verification

Real temporary SQLite tests cover consistent WAL snapshots while the writer advances, bounded maintenance, competing writers, restored restart state, v1 migration, gap/clock events, device settings, active/paused/failed-finish guards, corrupt/new-schema/trigger/domain rejection, live hard-link aliases and WAL companions. Injected delete failure and actual SQLite disk-full rollback preserve the original. An owned subprocess is killed during the real replacement transaction; reopening verifies original data, the retained recovery copy and lease release.

Packaged macOS testing with isolated synthetic storage verifies native save/open dialogs, backup during recording, restore disabled during recording, the parented replacement warning and safe default, completed replacement, refreshed interrupted history, recovery-path feedback, reset recording state and persistence after a full process restart. The active snapshot held 21 samples at 11.128 seconds; its retained original held the completed ride with 29 samples at 15.621 seconds. The initial unparented message dialog closed without a choice; binding it to the main window corrected that behavior.

Workspace Rust tests, strict Clippy, formatting, 14 binding/presentation tests, TypeScript/Vite, core isolation and the debug macOS bundle pass. No new physical BLE, long-run, Windows/Linux, full accessibility or power-loss acceptance is claimed. The owner's activity database was not used for restore tests.

## Stage 2 athlete settings

Schema v3 adds immutable effective-dated FTP/HR/zone revisions on the same writer. Backup/restore includes their insertion order for deterministic equal-effective-time selection. A matching retry does not reorder a revision; conflicting reuse of its identity fails. The replacement warning explicitly includes athlete settings. Preparation uses exact revision snapshots; no default FTP or HR is invented after an older backup is restored.

Temporary SQLite tests cover old-version migration, reopened revisions, semantic corruption and column/document mismatches, maintenance exclusion after caller cancellation, insert failure/retry, staged restore validation and rollback of settings and activities after a late settings-copy failure. No owner database was used.


## Optional backup and device sync

The options below cover off-device recovery and access to a library across devices. Spinbert currently implements local backup and restore.

| Option | Trust and cost |
| --- | --- |
| Local backup | Available today. The rider manages the unencrypted file and keeps a copy on a separate disk or another device. There is no service to operate. A copy on the same Mac does not cover loss of that Mac. |
| Encrypted backup to rider-selected storage | A later candidate. Reuse the existing snapshot and restore paths. The storage operator can see ciphertext size and upload times and can delete or withhold backups. The rider manages storage access and the recovery key. |
| Spinbert-hosted backup or device sync | Adds ongoing storage, account support, retention and deletion operations. Device sync also adds device enrollment and conflict handling. Keep these options deferred until there is a demonstrated need and owner approval. |

For encrypted backup, ask for explicit consent before the first transfer or any recurring uploads. Use a reviewed authenticated encryption format with a versioned manifest. Keep credentials, provider tokens, and the Strava queue out of snapshots. Use the OS credential store for the device copy of the encryption key and offer a separate recovery key for a new device. Losing every copy of that key prevents restore. A missing network or key must leave training, local export, and local restore available.

Restore validates and authenticates the archive before opening its database, then uses the existing transactional replacement with a local recovery snapshot. A damaged or incomplete download, wrong key, unsupported schema, or insufficient disk space must preserve the current library. Show the snapshot date before replacement so the rider can recognize an older copy. Removing a ride from the live library does not remove older snapshots. Define backup retention and let the rider delete remote copies before enabling recurring uploads.

If device sync is later approved, deduplicate completed rides by stable activity ID. Flag divergent data for the same ID. Preserve both revisions of concurrently edited workouts for resolution and keep hardware preferences device-local. Sync deletions as tombstones. If a device reconnects after tombstone retention expires, require a fresh state download before it can upload changes. Restoring an old backup must not automatically republish its activities or resurrect deletions.

**Stage 3 recommendation.** Keep local backup and restore. Revisit encrypted backup first if riders need off-device recovery. Confirm the owner decision before creating implementation tickets for hosted backup or device sync.
