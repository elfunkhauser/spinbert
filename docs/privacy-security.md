# Privacy and security

## Local baseline

No account, network bootstrap, analytics service or telemetry is needed to connect, train, save, analyze or export. Spinbert saves training records in the user's application data directory. Optional Strava uploads send a FIT copy of each newly saved ride. Bluetooth permission is requested when needed and denial leaves the rest of the application usable.

SQLite is not encrypted by default. Stage 1 must document this honestly and evaluate OS file protection, backups and an optional encryption strategy against a threat model. Do not add SQLCipher/key management speculatively or claim encryption without implementation. Local permissions do not protect against a compromised logged-in device.

User controls: explicit start/stop recording, export destination, activity deletion, support bundle preview and eventual complete data export/delete. Raw device captures are disabled by default and consented/sanitized before sharing. Database/captures, `.env`, keys, personal FIT/GPX/TCX and logs are ignored by Git; deliberately redistributable fixtures are reviewed exceptions.

Restore requires no active recording, exclusive store access, integrity/schema validation and explicit replacement confirmation. Stage a validated candidate and retain a recoverable original until replacement succeeds. Activity deletion is logical deletion, not a promise of forensic erasure from WAL, filesystem snapshots or external backups. Backup/restore and support export have separate tickets (S1-23/S1-24).

## App network requests

HTTPS destinations see the connecting IP address and normal request headers. Local training and export work offline.

| What | Destination | When | Data sent | How to avoid or disable |
| --- | --- | --- | --- | --- |
| Update check | [GitHub Releases update manifest](https://github.com/elfunkhauser/spinbert/releases/latest/download/latest.json) and its redirect destination | When the training screen mounts in a non-debug macOS or Windows build | HTTPS GET with updater user agent. The fixed manifest URL has no rider data or version, OS or architecture parameters. The client compares versions locally. | Use the app offline or block the endpoint. There is no in-app switch for the startup check. |
| Update download | GitHub release asset URL supplied by the manifest, including its redirect destination | After accepting an available update | HTTPS GET for the selected platform's asset with updater user agent | Dismiss the update or leave it unaccepted. |
| Strava registration and status (`POST /strava/installations`, `GET /strava`) | Configured Spinbert Strava service. Official desktop builds use `https://spinbert-strava-origin.lukasfankhauser.at/`. | When Strava settings load or refresh. Registration happens when a request needs an installation token and has no valid one. | Registration has no request body. Status sends the installation bearer token. | Avoid opening Strava settings and leave uploads disabled. Local builds without a configured service and simulator builds skip these requests. |
| Strava link, upload preference and disconnect (`POST /strava/connect`, `POST /strava/confirm`, `PUT /strava/automatic`, `DELETE /strava`) | Configured Spinbert Strava service | On the corresponding settings action or on return from sign-in | Installation bearer token plus, as applicable, the desktop callback port or mobile flag, the one-time confirmation code or the enabled flag | Skip Strava setup. Disconnecting an existing link makes a final service request and clears the local queue. |
| Strava browser or app opener and OAuth return | `www.strava.com` in the browser or the installed Strava app, then Spinbert's public OAuth callback. The browser returns to a temporary listener on `127.0.0.1` on desktop or opens `spinbert://strava/complete` on mobile. | After choosing to connect Strava | OAuth client identifier, callback URL, scopes and state go to Strava. The OAuth return carries authorization result and state to the public callback, then a one-time confirmation code to Spinbert. The desktop listener serves a bundled confirmation page. | Skip **Connect Strava**. |
| Strava upload and status (`GET` and `POST /strava/rides/{id}`) | Configured Spinbert Strava service, which submits the FIT file to Strava | When automatic uploads are enabled and a saved ride is queued, including background retries | Installation bearer token and activity ID. Uploads also contain FIT bytes with recorded metrics such as power and heart rate. | Turn off automatic uploads or disconnect Strava. |
| Phone remote TCP client and listener | Direct connection from the phone to the laptop's selected Wi-Fi address | When pairing or reconnecting, and while using the remote | Handshake version, phone label, nonces, ephemeral public keys and authentication proofs. Subsequent encrypted messages contain remote commands, results and live ride or trainer status. | Turn off **Phone remote** on the laptop, or exit remote mode and forget the laptop on the phone. |
| Development WebView and hot reload | Local Vite server at `127.0.0.1:1420` over HTTP and WebSocket | During desktop development with `tauri dev` | Frontend asset requests and hot-reload protocol messages | Run a packaged build. |

The shipped UI loads its assets and fonts locally. Tauri WebView IPC, including `ipc.localhost`, stays on the device. Bluetooth trainer and sensor traffic stays on the local radio link.

## Delete a saved activity

Open a saved ride, choose **Delete saved ride**, and confirm the deletion. **Cancel deletion** keeps the ride. The native recording actor rejects active recordings and records with pending writes. The existing SQLite writer deletes only completed or interrupted activities, with their samples, events, and sources in one transaction. A storage failure rolls back the deletion. Other activities, device settings, exported files, and backups remain unchanged.

SQLite activity data is plaintext. FileVault protects the volume while locked when enabled by the user, but the app does not verify or enable it. A logged-in user or process with filesystem access can read the database. OS account isolation and encrypted device backups are the current protection model. SQLCipher and key management are deferred until a defined requirement justifies them.

Deletion removes logical database rows. It does not securely erase SQLite pages, WAL files, filesystem snapshots, or backups. Exported FIT files must be deleted separately. Never promise forensic erasure.

## Native host and imports

Restrict Tauri capabilities/commands and use a bundled UI/content security policy. Validate requests in the host/core. Do not expose arbitrary filesystem, shell, BLE writes or remotely hosted scripts.

Files are untrusted input. Limit sizes, repeat nesting, expanded step counts, timestamps and numeric ranges. Disable XML external entities, DTD/network resolution and path-based inclusion. FIT framing/CRC errors are recoverable import failures, not a reason to panic or overwrite existing records. Write exports atomically to explicit user-selected paths.

Control commands require current capabilities, active session identity and confirmed ownership. User stop supersedes queued updates. On lost communication the app must disclose that it cannot confirm trainer state; software cannot promise physical resistance is removed from a disconnected device.

## Strava

When automatic uploads are enabled, the desktop sends each newly saved ride's activity ID and FIT file over HTTPS to the Spinbert-operated Strava service. The FIT file can include heart rate, power, and other recorded metrics. The service forwards the FIT file to Strava.

The desktop stores its plaintext service credential at `strava-sync/installation-token` in the app data directory. It saves the token by persisting a temporary file created with mode `0600` on Unix. The service stores the Strava access and refresh tokens encrypted with AES-256-GCM.

When you authorize Spinbert in the browser, the service redirects the browser to a temporary listener on `127.0.0.1` with a one-time confirmation code. The desktop sends that code back to the service using its installation token. The service checks that the code belongs to the same installation before saving the link.

In Settings, choose **Disconnect Strava** to clear the local upload queue and ask the service to revoke its Strava authorization and remove the link. You can also revoke Spinbert's access in Strava. The service handles Strava's deauthorization webhook by clearing the link and its upload records.

## Optional online paths

Keep per-vendor consent separate from local training. Request only the OAuth scopes each integration needs. A shipped app cannot safely hold a confidential client secret. Use approved public-client/PKCE flows where available or an explicitly approved minimal relay. Webhooks require verification, replay protection and idempotency.

Record data provenance and permitted uses. API-derived records may have contractual display, retention or ML restrictions; user consent does not override them. A local recorder/file-import route and a vendor API route must remain distinguishable. Refresh terms before integrations and before training-model use.

Optional sync needs a design gate for encryption, trusted services, account recovery, deletion/tombstones, conflicts, deduplication and self-hosting feasibility. Plain SQLite backup is not multi-device sync. Do not add auth, a server or a cloud provider during Stage 0–2.

## Training intelligence and launch

Training recommendations are estimates with known inputs and uncertainty; no injury diagnosis or medical promises. Later clinical/health claims, health-platform integrations, store data disclosures and jurisdiction-specific privacy obligations require separate review. Brand/trademark, dependency and Bluetooth distribution checks are release gates, not assertions that a private planning repository is already cleared.

LLM/model data transmission is explicit opt-in with preview and minimal necessary input. Model output is untrusted and has no direct trainer-control or database authority. Any suggested plan edit goes through validated native/core operations and user review.

## Backup and restore copies

[Local backup/restore](backup-restore.md) exports plaintext committed training data through native file dialogs. Restoring preserves a private previous-data snapshot in the app's recording directory. Backups and recovery copies retain activities even after logical deletion and require separate removal by the owner. Choosing a cloud-synced destination can expose the copy to that folder's provider; Spinbert performs no upload. Restore is an explicit whole-dataset replacement, not a merge.

## Private diagnostics

[Diagnostic export](private-diagnostics.md) previews an allowlisted current-process snapshot capped at 16 KiB. Only versions, typed categories, statuses and aggregate queue/lifecycle counters enter the JSON. Free-form errors, identifiers, paths and training values are excluded. Export writes the frozen preview through a scoped native save dialog; there is no upload or support messaging.
