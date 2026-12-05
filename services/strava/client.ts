const oauthBase = "https://www.strava.com/oauth";
const uploadsUrl = "https://www.strava.com/api/v3/uploads";

type AppCredentials = { clientId: string; clientSecret: string };
type Tokens = { accessToken: string; refreshToken: string; expiresAt: number };
type Upload = { uploadId: string } & (
  | { kind: "processing" }
  | { kind: "uploaded"; activityId: string }
  | { kind: "rejected" }
);

export class StravaError extends Error {
  readonly kind: "http" | "unknown_response";
  readonly status?: number;
  readonly retryAfter?: string;

  constructor(
    kind: "http" | "unknown_response",
    status?: number,
    retryAfter?: string,
  ) {
    super(kind === "http" ? `Strava responded with HTTP ${status}.` : "Strava's response could not be verified.");
    this.kind = kind;
    this.status = status;
    this.retryAfter = retryAfter;
  }
}

// Kept server-side. Inject fetch in protocol tests so fixtures cannot contact Strava.
export function stravaClient({ clientId, clientSecret }: AppCredentials, request: typeof fetch = fetch) {
  async function send(url: string, init: RequestInit, readJson = true): Promise<unknown> {
    let response: Response;
    try {
      response = await request(url, { ...init, redirect: "error", signal: AbortSignal.timeout(15_000) });
    } catch {
      throw new StravaError("unknown_response");
    }
    if (!response.ok) {
      await response.body?.cancel().catch(() => {});
      throw new StravaError("http", response.status, response.headers.get("retry-after") ?? undefined);
    }
    if (!readJson) {
      await response.body?.cancel().catch(() => {});
      return;
    }
    try {
      // Preserve IDs sent as JSON numbers beyond JavaScript's safe integer range.
      return JSON.parse(await response.text(), (key: string, value: unknown, context?: { source?: string }) =>
        (key === "id" || key === "activity_id") && typeof value === "number" ? context?.source ?? value : value);
    } catch {
      throw new StravaError("unknown_response");
    }
  }

  async function token(grant: Record<string, string>): Promise<Tokens & { scopes: string[]; athleteId: string | null }> {
    const value = await send(`${oauthBase}/token`, {
      method: "POST",
      body: new URLSearchParams({ client_id: clientId, client_secret: clientSecret, ...grant }),
    });
    if (!value || typeof value !== "object" ||
      !("access_token" in value) || typeof value.access_token !== "string" || !value.access_token ||
      !("refresh_token" in value) || typeof value.refresh_token !== "string" || !value.refresh_token ||
      !("expires_at" in value) || typeof value.expires_at !== "number" || !Number.isSafeInteger(value.expires_at) || value.expires_at <= 0) {
      throw new StravaError("unknown_response");
    }
    const athlete: object = "athlete" in value && value.athlete && typeof value.athlete === "object" ? value.athlete : {};
    return {
      accessToken: value.access_token,
      refreshToken: value.refresh_token,
      expiresAt: value.expires_at,
      scopes: "scope" in value && typeof value.scope === "string" ? value.scope.split(/[ ,]+/).filter(Boolean) : [],
      athleteId: ["id_str" in athlete && athlete.id_str, "id" in athlete && athlete.id].find(isId) ?? null,
    };
  }

  return {
    authorizationUrl(redirectUri: string, state: string) {
      const url = new URL(`${oauthBase}/authorize`);
      url.search = new URLSearchParams({
        client_id: clientId, response_type: "code", redirect_uri: redirectUri, scope: "activity:write", state,
      }).toString();
      return url;
    },
    exchange: (code: string) => token({ grant_type: "authorization_code", code }),
    async refresh(refreshToken: string): Promise<Tokens> {
      const updated = await token({ grant_type: "refresh_token", refresh_token: refreshToken });
      return { accessToken: updated.accessToken, refreshToken: updated.refreshToken, expiresAt: updated.expiresAt };
    },
    async revoke(refreshToken: string) {
      await send(`${oauthBase}/revoke`, {
        method: "POST",
        headers: { Authorization: `Basic ${btoa(`${clientId}:${clientSecret}`)}` },
        body: new URLSearchParams({ token: refreshToken, token_type_hint: "refresh_token" }),
      }, false);
    },
    async submit(accessToken: string, externalId: string, fit: Blob): Promise<Upload> {
      const body = new FormData();
      body.set("data_type", "fit");
      body.set("trainer", "1");
      body.set("sport_type", "VirtualRide");
      body.set("description", "Recorded with Spinbert");
      body.set("external_id", externalId);
      body.set("file", fit, "activity.fit");
      return upload(await send(uploadsUrl, {
        method: "POST", body, headers: { Authorization: `Bearer ${accessToken}` },
      }));
    },
    async status(accessToken: string, uploadId: string): Promise<Upload> {
      if (!isId(uploadId)) throw new TypeError("Invalid Strava upload ID.");
      return upload(await send(`${uploadsUrl}/${uploadId}`, {
        headers: { Authorization: `Bearer ${accessToken}` },
      }), uploadId);
    },
  };
}

export function isId(value: unknown): value is string {
  return typeof value === "string" && /^[1-9][0-9]{0,19}$/.test(value);
}

function upload(value: unknown, expectedId?: string): Upload {
  if (!value || typeof value !== "object") throw new StravaError("unknown_response");
  const uploadId = "id_str" in value ? value.id_str : "id" in value ? value.id : undefined;
  if (!isId(uploadId) || (expectedId !== undefined && uploadId !== expectedId)) {
    throw new StravaError("unknown_response");
  }
  if (!("error" in value) || !("activity_id" in value)) throw new StravaError("unknown_response");
  if (typeof value.error === "string" && value.error && value.activity_id === null) return { kind: "rejected", uploadId };
  if (value.error === null && isId(value.activity_id)) return { kind: "uploaded", uploadId, activityId: value.activity_id };
  if (value.error === null && value.activity_id === null) return { kind: "processing", uploadId };
  throw new StravaError("unknown_response");
}
