# Recording persistence — S1-09

Implemented locally on 2026-10-08. This is the native recording pipeline; the dashboard controls/history remain S1-10/S1-11. No new physical-device recording acceptance is claimed.

## Ownership and flow

The existing BLE host parses each protocol once and forwards typed device/channel/generation measurements to a bounded recording actor. `training-core::capture::Capture` owns lifecycle, source selection, weighted canonical fragments and pending events. The existing host-only SQLite writer owns transactions. React receives generated status types and commands; it performs no aggregation or database writes.

Scalar coverage is integrated over time, not notification count. Actual zero remains valid; missing/expired readings remain absent. Source/quality changes and pauses split fragments. The one-second session grid remains stable when a partial fragment is sealed at a checkpoint. Cumulative distance belongs to a fragment endpoint; a fragment submitted to the writer is immutable. Delayed notifications retain their original receipt time and cannot refresh expired data or rewrite committed history.

Start creates a row before accepting recording data. Finish freezes the timeline; one transaction commits its remaining samples, events, positions and completed state. Only the returned commit acknowledgment completes core state. The status projection is published before command success is returned, so callers cannot observe stale `finishing` after a successful finish. Duplicate finish preserves the original activity/end time.

## Bounds and failures

Healthy recording proposes a checkpoint at least once per second. Each checkpoint seals the current partial fragment before taking an immutable writer batch. Persisted-through means the transaction-confirmed elapsed/sample/event position, never queued data.

- Recording input/command queue: 128 entries, nonblocking submission; overflow interrupts recording explicitly.
- Pending canonical stream: at most ten seconds since the last confirmed checkpoint, 1,024 fragments and 256 events. The final event slot is reserved for Finish or interruption. If source changes cannot fit while advancing to Finish, the ride ends at its last accepted boundary. A rejected Pause or Resume preserves the pending recording. Source registrations are bounded at 4,096.
- One writer batch is in flight. Busy writes retry at most three times, after 250/500/1,000 ms; waits run outside the actor and BLE/session lock. SQLite's existing busy timeout is 250 ms.
- Permanent/exhausted write errors remain degraded. Active recording reaches a hard buffer limit and becomes interrupted instead of growing indefinitely. Unknown time after a large clock jump is not accepted beyond that limit.
- Finish failures return errors and remain unsaved; an explicit finish retry can persist the same activity. Live telemetry may continue independently. Disk-full/write failures preserve previously committed data.

The existing snapshot error alert exposes storage failures. The full recording state, pending counts, confirmed position and recovery count are available through generated IPC. Richer dashboard presentation follows in S1-10.

## Recovery and close

Opening the app data database explicitly recovers unfinished recording/paused/finishing rows in one transaction: insert a versioned process-recovery event and mark interrupted at the last committed position. A second recovery is a no-op; completed activities remain completed. Recovery starts the actor idle and never reconnects devices, resumes recording or controls a trainer.

Normal window close/quit awaits finish before disconnecting devices and allowing exit. Failed finalization keeps the window open and reports the storage error. S1-21 still owns sleep prevention, richer close warnings and an explicit quit-anyway choice. This change does not provide a power-loss guarantee or bypass an unavailable disk.

## Verification and limits

Tests use real disposable SQLite files and owned fixture processes, not the user's active app:

- Kill with an uncommitted transaction, after a checkpoint, before finalization and after finalization commit but before acknowledgment; recovery preserves committed rows/positions and never resumes. Synthetic accepted timelines lose less than ten seconds in these cases.
- Healthy actor checkpoint timing, queue pressure, true SQLite write locking with bounded retries, paused checkpoints/resume, finalization write-failure injection and successful retry.
- Existing SQLite-full/rollback tests preserve prior data; virtual-time core tests cover weighted coverage, zero/missing, expiry, delayed receipts, partial checkpoints, frozen fragments, invalid acknowledgments and a large clock jump.
- Native runtime integration routes a parsed HR measurement through the actor to SQLite and invokes the same finalization path used on close. Generated command arguments and main-window permissions are checked.

The accepted-data loss bound is covered by deterministic cap tests plus actual process/transaction boundaries and healthy real-time actor tests. It is not a measured 60-minute D100/H10 recording, OS power-cut/storage-controller guarantee or packaged window-close interaction. Those physical/UI/lifecycle gates remain in S1-16/S1-21 after the dashboard exists. Full-disk recovery/read-only listing UI also remains separate.

## Stage 2 nonblocking start preparation, #110

On 2026-10-16 Start creation moved to one polled preparation flight. The actor continues handling live inputs and lifecycle messages while the existing SQLite worker prepares the row. It accepts no recording samples or active time until creation is acknowledged. A concurrent Start is rejected. Restore and database-changing UI actions wait until preparation finishes. Wheel-configuration reads and other storage actions still contain inline awaits and remain #110 work before trainer actuation is enabled.

The activity's reserved UTC timestamp is finalized to the actual monotonic recording start in the first canonical batch. This excludes preparation wait from active time while keeping exported timestamps aligned. The existing append transaction updates that anchor together with samples/events. The anchor rides with the normal first checkpoint or finalization batch; it does not force an extra zero-duration commit. It accepts an anchor only while the reserved row has no committed activity position; later batches cannot rewrite the start. Failed batches roll back the anchor too. No schema migration or second recording stream was added.

Finish always reaches the actor, including when its visible capture is still idle. Finish/Pause, a disposed Start caller, input overflow or an intervening sleep prevents a late creation acknowledgement from starting training. If creation already succeeded, the same canonical Capture immediately becomes interrupted at zero elapsed/active time, and the existing writer/retry path retires the empty reserved row. No measurement samples are fabricated. Finish waits for that cleanup acknowledgement. A failed creation leaves capture idle and releases waiting Finish calls.

Tests hold the actual owned SQLite worker behind an explicit test-only barrier. They verify live HR and actor commands still progress, creation cannot finish early, cancellation and disposal cannot start a late ride, failed creation can be retried, and the UTC-anchor update is atomic and restricted to initial data. The sleep predicate is tested against the existing WakeBoundary, without putting the host to sleep. These tests do not prove physical trainer control or complete #110.

## Stage 2 nonblocking activity deletion, #110

Deleting a saved activity uses one polled database flight. Live source input, Pause and Finish continue through the recording owner while the SQLite worker is busy. A second deletion and backup restore are rejected until acknowledgement; a pending deletion also fences Start with that activity ID. Active or unsaved capture still cannot be deleted. The existing SQLite transaction remains authoritative, and a deletion failure does not change recording health or discard the saved ride. Once admitted, deletion is not cancelled by a dropped reply receiver. Shutdown may interrupt acknowledgement after a database request was accepted, so its error asks the caller to inspect saved history after restarting.

Start now uses the core's existing lifecycle/ID/clock validation before reserving its row. This prevents recreating the last capture's deleted ID and then panicking when Capture rejects its reuse. New rides continue using new IDs. The rule remains implemented once in the core and is rechecked by its mutating start method.

Real-writer barrier tests prove live HR and Finish remain responsive during deletion, restore and ID reuse are fenced, and deletion of an older ride cannot block Pause of a different recording. An injected SQL trigger proves failure preserves the saved ride and allows retry without changing the paused recording. Wheel-configuration and restore waits remain separate #110 work; no trainer commands are enabled by this slice.

## Stage 2 asynchronous wheel-configuration reads, #110

Connecting a CSC or Cycling Power source registers its generation immediately and loads saved wheel configuration in a polled task. Pending configuration leaves counter-derived speed/distance unavailable while cadence, power, HR and lifecycle commands continue. Successful completion applies through the existing capture/selection boundary at current monotonic time. It does not backfill distance for the loading interval. FTMS speed and the D100's speed-derived distance never require a wheel circumference.

There is at most one read per admitted SourceId, bounded by the existing source registry. A newer connection replaces and aborts its older read; disconnect cancels only the matching generation. Completion checks generation, current connection and the sleep boundary before applying. A successful explicit wheel-setting write aborts pending reads for that device before applying the saved setting, preventing an older read from undoing it. Restore rejects pending reads and shutdown aborts their wrappers. A failed lookup leaves derived metrics unavailable and reports the configuration error; no default circumference is guessed.

Disposable SQLite tests hold the real writer while HR input and Pause continue, exercise delayed configuration and reconnect with a stale disconnect, and verify failed reads leave speed/distance unavailable. Existing persistence tests now wait for the new connection's configuration acknowledgement rather than assuming an unrelated actor action waits for all metadata. Wheel-setting writes and backup restore still contain inline database waits and remain open #110 work before control is enabled.

## Stage 2 asynchronous wheel-configuration writes, #110

One pending wheel-setting write runs on the existing SQLite worker without suspending the recording owner. Further setting writes are rejected until it completes. Restore also rejects a pending write. The old setting stays active until storage confirms success; failure preserves it and permits retry. Same-device read results wait behind the pending write. On success those reads are retired and the setting applies at a current capture boundary to the device's currently connected source generations, including a reconnect that arrived while saving. This prevents an older lookup from undoing the saved value. Removing a setting uses the same path and leaves counter-derived speed/distance unavailable.

If system sleep intervenes, a successful database write is reported as saved but not applied, with an instruction to reconnect. An admitted write continues if its caller disappears. Shutdown aborts the wrapper but cannot retract an already accepted SQLite request, so the caller is told to reconnect after restarting to load the authoritative saved value. This changes no trainer setting and has no effect on FTMS speed.

Tests hold the actual writer while live HR, Pause, source disconnect/reconnect and duplicate-write rejection continue. They verify the new generation receives the saved value, restore is rejected while an idle actor saves configuration, and injected SQL failure preserves the prior value in both memory and SQLite before a successful retry and setting removal. Backup restore is now the remaining inline database operation in the actor and still requires quiescent-state/control coordination before #110 can enable actuation.

## Stage 2 asynchronous backup restore, #110

A restore admitted by the recording owner now uses one polled task on the existing SQLite worker. Admission still requires a saved, inactive capture with no pending writes, reads or finish replies. While it runs, new recording Start, activity deletion, wheel-setting writes and another restore are rejected. Source events, preferences, Pause and Finish remain responsive. An inactive Pause still returns its normal transition error; this does not start a recording or turn restore into an active ride. The native control fence is revoked before restore admission as before, and future manual-control integration must also treat restore as unavailable for rearming.

Successful acknowledgement resets the capture and recovered-activity count while retaining sources and live measurements received during restore. Connected wheel settings are cleared and reloaded from the restored database through the existing generation-fenced read path. Wheel sources connected during restore do not submit a lookup against potentially superseded data. Failure preserves the previous capture and reloads settings for current connections from the unchanged database. The existing transactional restore, pre-restore recovery file and crash-recovery semantics are unchanged.

A requester that has already gone away cannot start a restore. Once admitted, dropping its receiver does not undo it; the owner reconciles the actual result. Shutdown can abort the task wrapper after SQLite accepted the request. The reply therefore asks the caller to inspect authoritative saved data and the retained pre-restore copy after restarting. This does not claim completion of a restore whose acknowledgement was lost.

Real-writer barrier tests cover live HR during restore, mutation and duplicate-restore rejection, Pause/Finish responses, the retained prior snapshot, recovered rows, configuration reload, subsequent recording, and failure rollback followed by retry. No inline database I/O awaits remain in the recording actor; task results are joined only after their handles report completion. Native trainer-control routing and physical acceptance remain open #110 work.

## Stage 2 recording-triggered trainer cleanup, #110

Pause/Finish now carry a generation/revision-bound Stop intent. The recording actor initiates it before slower storage work, using the same native control path as explicit commands. Capture state and saved-data replies remain independent of GATT/FTMS confirmation. A slow trainer cannot prevent local finalization, and a held SQLite worker cannot delay the native Stop. Resume advances recording only and does not replay a prior target. Manual target requests remain blocked while capture is finishing or cleanup is pending.

Read-only/unowned sessions do not Acquire or send a Stop unnecessarily; a confirmed inactive control session does not send duplicate cleanup. Restore requires quiescent control and rejects replacement while an owned target/procedure remains active or uncertain. Tests verify this prerequisite against retained and restored SQLite settings. App-close waiting/error classification and deferred restore cleanup remain separate open work; a completed recording is not proof of trainer stop.

## Stage 2 trainer state at recording activation, #115

A new recording observes the existing trainer-control state once, immediately after its initial timer event. The observation uses the recording owner's current device/generation, ownership/fault state, native availability, requested and last acknowledged targets, pending operation, queued command and cleanup requirement. It emits neither a trainer command nor a measured sensor sample. Regular Start and workout-created recordings use the same owner helper. Resume and attaching a workout to an existing recording do not create another start observation. With no known control device there is no observation; old activities remain readable without one.

The pure capture event is serialized by the native adapter as a versioned `trainer_baseline` payload on the existing acknowledged activity-event stream. Generation/operation identities remain decimal strings. Storage and backup validation require sequence 2 and elapsed time zero, strict canonical fields and target-only requested/acknowledged values. Last acknowledged settings are historical protocol evidence; they are not measurements or permission to control hardware. The new event needs no table, writer, coordinator or clock.

The owner retains one bounded in-memory observation of an idle-issued procedure. If it is still pending when a recording starts and has no earlier activity association, its original issuance, native write and bounded receipt evidence attach to the new activity. Later confirmation/rejection uses the same existing procedure history. The original monotonic issue time is retained; UTC is derived with a checked signed offset from the activity anchor, so a pre-start issue remains before that anchor. Its activity-relative position is zero, not a fabricated new command. A procedure already associated with another ride stays with that ride. Completed idle procedures are not copied into a new ride, and idle control does not create activities.

Synthetic actor tests reproduce and fix the formerly missing pre-start pending procedure, verify an already confirmed idle setting, keep one observation through Pause/Resume, preserve it through backup/restore and reject tampered baseline time/fields. A guidance-workout test preserves the independent manual target rather than sending the authored workout target. The pure capture test verifies initial placement, single-use admission and separation from sensor samples. User-facing history projection and physical acceptance remain separate work.

## Read-only trainer and workout history, #115

Saved completed/interrupted activities expose an optional recording-start trainer observation, accepted request/workout/binding events and issued trainer procedures. The existing SQLite worker reads independently paged sections (50 events, 50 procedures, 20 prepared plans). No schema, writer, sensor stream or clock is added. Existing event/context codecs validate stored documents; unknown legacy observations, write outcomes and receipt tracking stay explicitly missing.

Procedure UTC evidence preserves original issuance, including before recording, native-write observation and later trainer conclusions/receipts. Late evidence does not extend activity duration. Accepted intent, submitted commands, protocol acknowledgement and measured sensor power remain distinct. Identity counters and timestamps cross IPC as decimal strings.

Selecting a prepared plan reads its immutable original recipe, athlete snapshot, resolved targets, complete cue schedule, repeat order and prepared trainer rounding. Activation evidence is reported separately from preparation. This read returns no activation receipt or control authority and never resolves old targets against current athlete settings. The frontend loads history only when expanded, protects against stale plan replies and offers bounded paging/read retries. It cannot resume a saved plan or send a trainer command.
