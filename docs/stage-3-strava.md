# Stage 3: Strava activity upload

The athlete connects Spinbert to Strava once. While automatic uploads are on, Spinbert queues newly saved indoor rides. Reuse the existing native `store.export_fit(activity_id)` path. Spinbert's saved ride remains the source for local history and analysis.

## Provider access and scope

The existing **Export as FIT** action also works with [Strava's manual upload page](https://www.strava.com/upload/select).

Strava supports asynchronous FIT Activity uploads with `activity:write`. Standard Tier registration requires an active subscription and initially allows only the registrant to connect. The upload API accepts an external ID for correlation, detects duplicates, and returns an upload ID to check separately. The documented upload parameters have no visibility selector. Before the athlete connects, explain which rides and metrics are sent and that Strava visibility settings apply. [Registration](https://developers.strava.com/docs/getting-started/) · [Upload API](https://developers.strava.com/docs/uploads/)

Strava's developer guide calls for a webhook to receive deauthorization, with no stated single-player exception. Its current policy also covers consent, deletion, and short retention of Strava Data. This route transfers the user's Spinbert FIT data and reads only the status of that upload. Keep returned status and remote IDs in a time-limited integration cache, separate from the original ride and its backup. Use the original Spinbert recording for analytics. [API policy](https://www.strava.com/legal/api_policy) · [Webhook events](https://developers.strava.com/docs/webhooks/)

## Deployment design

After **Finish & save** confirms the recording commit, the desktop queues the ride ID. A background worker sends the FIT export and resumes pending uploads after restart. The queue excludes interrupted rides, exit-time recovery, and rides saved before connection or while automatic uploads were off. Turning uploads off or disconnecting clears pending local IDs.

For a ride with less than five minutes of active time, choose **Save ride** to save it and allow automatic upload.

The service handles OAuth callbacks and deauthorization while the desktop is closed. It holds the app secret and encrypted athlete tokens. Each installation has authenticated access to its own link and uploads. The API exposes registration, connect, confirmation, upload, status, and disconnect operations. Provider credentials stay on the service, which offers no general-purpose Strava proxy.

Bind OAuth state to the initiating session and link the athlete returned by Strava. Verify the granted scope before upload. Serialize token refresh and save the new refresh token before the next request. On disconnect or deauthorization, use the current revoke endpoint and purge that installation's integration cache. Strava does not sign webhook events, so the service acts on a deauthorization only after Strava refuses a token refresh, and forgets an activity ID only after the stored upload no longer reports that activity. Confirm webhook delivery and authentication with a registered app before enabling the pilot. [Authentication and revocation](https://developers.strava.com/docs/authentication/)

Reserve each installation's upload in the service's SQLite journal before sending the FIT. Use a stable external ID derived from the saved ride ID. Repeated clicks and restarts reuse the attempt. If submission is uncertain, reconcile before another POST because the external ID does not guarantee idempotency. Poll only a known upload ID. Respect rate limits, apply Strava's retry delay across the app, and stop on completion or cancellation. Expire cached Strava IDs after 24 hours. Keep the service database and encryption key separate from ride backups.

## Self-hosting

Register an application in [Strava API settings](https://www.strava.com/settings/api) and set its Authorization Callback Domain to your public hostname. Run `node --env-file=/path/to/private.env services/strava/main.mjs` with Node 24. Configure the variables below and put an HTTPS reverse proxy in front of the service. Run one service process per database and store the SQLite file on a persistent private volume. Keep OAuth query strings, webhook paths, authorization headers and request bodies out of logs. Register the webhook using the steps below.

Build the desktop app with `SPINBERT_STRAVA_URL` set to the HTTPS origin that serves the API, such as `https://strava.example.org/`. The origin must have no path, query or fragment. Without a configured origin, Settings shows Strava as unavailable. Release builds use the origin compiled into the app. For iOS and Android, use the [mobile build instructions](../apps/desktop/README.md#strava-in-mobile-builds).

| Host variable | Purpose |
| --- | --- |
| `STRAVA_PUBLIC_ORIGIN` | HTTPS origin registered with Strava. OAuth callback path is `/strava/callback`. |
| `STRAVA_CLIENT_ID`, `STRAVA_CLIENT_SECRET` | Registered app credentials. |
| `SPINBERT_STRAVA_DATABASE` | Persistent private SQLite file on the service host. |
| `SPINBERT_STRAVA_HOST`, `SPINBERT_STRAVA_PORT` | Optional listener overrides. Set the host to `0.0.0.0` when a managed HTTPS ingress needs to reach the process. The port defaults to the host's `PORT` variable or 8787. |
| `SPINBERT_STRAVA_ENCRYPTION_KEY` | A 32-byte random key encoded as base64url. Store it outside the database. |
| `STRAVA_WEBHOOK_PATH_SECRET`, `STRAVA_WEBHOOK_VERIFY_TOKEN` | Independent random 32-byte base64url values. Callback path is `/webhooks/strava/<path-secret>`. |
| `SPINBERT_STRAVA_TRUSTED_PROXIES` | Optional comma-separated proxy IP addresses or CIDRs. By default, the registration limit uses the socket peer address for all requests. From a configured proxy, it uses the final `X-Forwarded-For` entry if it is an IP literal and falls back to the socket address otherwise. |
| `STRAVA_WEBHOOK_SUBSCRIPTION_ID` | Strava subscription ID after callback validation. The service requires it to enable uploads. |

Before its first authenticated service request, the desktop registers via `POST /strava/installations` and saves the returned token in `strava-sync/installation-token` under its app data directory. The service stores the token's SHA-256 hash. Registration allows 20 requests per hour per IPv4 address or IPv6 /64 and 100 successful registrations service-wide in any rolling hour. The service removes registrations that have never completed Strava linking after 24 hours, during startup or the five-minute cleanup. An installation that completes linking keeps its token after disconnecting. On upgrade, the service keeps linked installations; legacy unlinked rows have no linking history and expire by registration age.

In debug builds, set `SPINBERT_STRAVA_URL` at runtime to override the compiled origin or set `SPINBERT_STRAVA_INSTALLATION_TOKEN` at runtime to use an existing registered token. Simulator and inspection modes skip the integration.

The athlete selects **Settings → Strava → Connect with Strava** and authorizes Spinbert. The settings panel reports **Connected to Strava** on return. New connections start with automatic uploads on. The athlete can turn uploads off in Settings.

Desktop sign-in opens a browser and uses a temporary listener on `127.0.0.1`. On iOS and Android, Spinbert tries the installed Strava app, falls back to mobile web sign-in, and receives the `spinbert://strava/complete` callback. After authorization, the service redirects with a one-time token. The service links the athlete when the initiating installation confirms the token with its own credentials. An unconfirmed token expires after five minutes. The service deletes the confirmation from memory without revoking Strava tokens because Strava shares one refresh token per athlete across installations.

The service and app already support any number of athletes; each athlete connects their own Strava account. Strava limits how many athletes one API application may connect. Spinbert's capacity was raised to 10 athletes on 2026-12-02. More than 10 needs Strava's review through the Developer Program form in the [Strava API settings](https://www.strava.com/settings/api); until then, an 11th athlete cannot connect.

### Register the webhook

Set **Authorization Callback Domain** to the public hostname without a scheme or path. Spinbert sends `https://<hostname>/strava/callback` as its OAuth redirect. Enter the registered application's credentials in the host's private environment file. [Strava API settings](https://www.strava.com/settings/api)

Start the service behind HTTPS with `STRAVA_WEBHOOK_SUBSCRIPTION_ID` unset. Run `node --env-file=/path/to/private.env services/strava/register-webhook.mjs` on the host. It checks the public challenge, creates or reuses the matching subscription, and prints its ID. It leaves any subscription on a different callback intact. Set the printed ID as `STRAVA_WEBHOOK_SUBSCRIPTION_ID` in the private environment file and restart the service.

Check the webhook challenge through your public hostname before registering the subscription. Keep that callback URL stable across service restarts and deploys. [Strava webhook setup](https://developers.strava.com/docs/webhooks/)

## Implementation and acceptance

- TIW-82 access and TIW-83 design: the Strava app is registered. The public Spinbert domain forwards OAuth and webhook requests from Vercel to the Coolify service.
- TIW-84 authentication: the provider client implements exchange, refresh, and revocation requests. The service and desktop implement consent, session binding, encrypted token storage, and webhook handling. Strava accepted the public webhook challenge and the deployed service reported uploads available.
- TIW-85 upload: FIT submission, status retrieval, durable attempt tracking, and rate-limit handling pass offline tests. The desktop queues confirmed saves and sends them to authenticated service routes.
- TIW-91 verification. Run the protocol tests with `node --test services/strava/*.test.mjs`.

A live desktop pilot verified automatic upload, matching metrics, deauthorization and reconnection. Two authenticated status reads returned the same uploaded activity. Strava displayed Indoor Cycling, and elapsed time, distance, average power, average heart rate and average speed matched the local recording at the displayed precision. Deauthorization disabled automatic uploads and the saved ride remained available for local FIT export. After reconnection, uploads stayed off until the tester opted back in.

The deterministic service tests cover a repeated upload request, a rate limit, an ambiguous submission, and a restart during upload processing. If Strava rejects the current access token with HTTP 401 during upload or status polling, the service clears that connection and its upload journal. A delayed response from an old connection cannot clear a new one. The desktop queue test covers confirmed saves and clearing queued uploads when automatic uploads turn off. [Strava token invalidation](https://developers.strava.com/docs/authentication/#deauthorization)

The desired source label is “Spinbert” next to the activity time in Strava's feed. Keep the FIT export and Strava's default activity title. The Garmin/ANT+ request and Strava device mapping are public-launch follow-ups. At that point, ask `antalliance@thisisant.com` about a FIT manufacturer ID for a personal, noncommercial open-source application. Spinbert can choose a product ID once it receives the manufacturer ID. TIW-135 source attribution · [Garmin FIT file IDs](https://developer.garmin.com/fit/articles/file-types/file_types.html)

A reference export from the macOS simulator was independently decoded on 2026-11-12. It contained 12 indoor cycling records with synthetic power and heart rate (183 W and 120 bpm) and no GPS coordinates. The current export identifies itself as FIT Development, product 0, with product name Spinbert. Once Spinbert has an assigned ID, export a new synthetic sample with that identity and submit it through Strava's device mapping form. Verify the feed label with a new authorized upload after mapping. [Strava device mapping](https://developers.strava.com/docs/uploads/#device-mapping)
