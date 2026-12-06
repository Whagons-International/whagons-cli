import { renderConsentPage, renderErrorPage } from "./consent-page.js";
import {
  decryptJson,
  encryptJson,
  randomHex,
  randomToken,
  sha256Hex,
  verifyPkceS256,
} from "./crypto.js";
import {
  DEFAULT_SCOPE,
  jsonResponse,
  SERVER_VERSION,
  SERVICE_NAME,
  SUPPORTED_SCOPES,
  type Env,
  type ResolvedConfig,
} from "./env.js";
import {
  OAuthStoreClient,
  type CredentialPayload,
  type PendingAuthTx,
  type RegisteredClient,
} from "./oauth-store.js";

const TX_TTL_MS = 15 * 60 * 1000;
const AUTH_CODE_TTL_MS = 5 * 60 * 1000;
const ACCESS_TOKEN_TTL_SECONDS = 3600;
const ACCESS_TOKEN_TTL_MS = ACCESS_TOKEN_TTL_SECONDS * 1000;
const REFRESH_TOKEN_TTL_MS = 30 * 24 * 60 * 60 * 1000;

const NO_STORE_HEADERS = {
  "Cache-Control": "no-store",
  Pragma: "no-cache",
};

const CODE_CHALLENGE_RE = /^[A-Za-z0-9\-_]{43,128}$/;

export function validateRedirectUri(raw: unknown): string | null {
  if (typeof raw !== "string") {
    return null;
  }
  const trimmed = raw.trim();
  if (
    !trimmed ||
    trimmed.length > 2048 ||
    /[\s\x00-\x1f\x7f]/.test(trimmed)
  ) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return null;
  }
  if (parsed.hash !== "") {
    return null;
  }
  if (parsed.protocol === "https:") {
    return parsed.hostname.length > 0 ? trimmed : null;
  }
  if (parsed.protocol === "http:") {
    const host = parsed.hostname.toLowerCase();
    if (host === "localhost" || host === "127.0.0.1" || host === "[::1]") {
      return trimmed;
    }
    return null;
  }
  return null;
}

function normalizeScope(rawScope: string | null | undefined): string {
  if (!rawScope || !rawScope.trim()) {
    return DEFAULT_SCOPE;
  }
  const allowed = new Set<string>(SUPPORTED_SCOPES);
  const parts = rawScope
    .trim()
    .split(/\s+/)
    .filter((part) => allowed.has(part));
  return parts.length > 0 ? Array.from(new Set(parts)).join(" ") : DEFAULT_SCOPE;
}

function sanitizeClientName(raw: unknown): string {
  if (typeof raw !== "string") {
    return "MCP Client";
  }
  const cleaned = raw.replace(/[\x00-\x1f\x7f]/g, "").trim().slice(0, 120);
  return cleaned || "MCP Client";
}

function isAllowedVerificationUrl(raw: string, appUrl: string): boolean {
  try {
    const target = new URL(raw);
    const app = new URL(appUrl);
    if (target.protocol !== "https:" && app.protocol === "https:") {
      return false;
    }
    if (target.origin === app.origin) {
      return true;
    }
    // Allow tenant subdomains of the configured Whagons app host (e.g. <tenant>.staging.whagons.com)
    if (
      target.protocol === "https:" &&
      target.hostname.endsWith(`.${app.hostname}`)
    ) {
      return true;
    }
    return false;
  } catch {
    return false;
  }
}

async function parseFormOrJson(
  request: Request,
): Promise<Record<string, string>> {
  const contentType = (request.headers.get("content-type") ?? "").toLowerCase();
  if (contentType.includes("application/json")) {
    const body = (await request.json().catch(() => null)) as Record<
      string,
      unknown
    > | null;
    if (!body || typeof body !== "object") {
      return {};
    }
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(body)) {
      if (typeof v === "string") {
        out[k] = v;
      }
    }
    return out;
  }
  const raw = await request.text();
  const params = new URLSearchParams(raw);
  const out: Record<string, string> = {};
  for (const [k, v] of params.entries()) {
    out[k] = v;
  }
  return out;
}

export function handleProtectedResourceMetadata(
  config: ResolvedConfig,
): Response {
  return jsonResponse({
    resource: `${config.mcpOrigin}/mcp`,
    authorization_servers: [config.mcpOrigin],
    bearer_methods_supported: ["header"],
    scopes_supported: [...SUPPORTED_SCOPES],
  });
}

export function handleAuthorizationServerMetadata(
  config: ResolvedConfig,
): Response {
  return jsonResponse({
    issuer: config.mcpOrigin,
    authorization_endpoint: `${config.mcpOrigin}/oauth/authorize`,
    token_endpoint: `${config.mcpOrigin}/oauth/token`,
    registration_endpoint: `${config.mcpOrigin}/oauth/register`,
    revocation_endpoint: `${config.mcpOrigin}/oauth/revoke`,
    response_types_supported: ["code"],
    grant_types_supported: ["authorization_code", "refresh_token"],
    code_challenge_methods_supported: ["S256"],
    token_endpoint_auth_methods_supported: ["none"],
    revocation_endpoint_auth_methods_supported: ["none"],
    scopes_supported: [...SUPPORTED_SCOPES],
  });
}

export async function handleRegister(
  request: Request,
  env: Env,
): Promise<Response> {
  if (request.method !== "POST") {
    return jsonResponse({ error: "method_not_allowed" }, 405);
  }

  let body: Record<string, unknown>;
  try {
    const parsed = await request.json();
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return jsonResponse(
        {
          error: "invalid_client_metadata",
          error_description: "Request body must be a JSON object",
        },
        400,
      );
    }
    body = parsed as Record<string, unknown>;
  } catch {
    return jsonResponse(
      {
        error: "invalid_client_metadata",
        error_description: "Invalid JSON body",
      },
      400,
    );
  }

  const rawUris = body.redirect_uris;
  if (!Array.isArray(rawUris) || rawUris.length === 0 || rawUris.length > 20) {
    return jsonResponse(
      {
        error: "invalid_redirect_uri",
        error_description:
          "redirect_uris must be a non-empty array of up to 20 valid URIs",
      },
      400,
    );
  }

  const validatedUris: string[] = [];
  for (const uri of rawUris) {
    const valid = validateRedirectUri(uri);
    if (!valid) {
      return jsonResponse(
        {
          error: "invalid_redirect_uri",
          error_description:
            "Every redirect_uri must be HTTPS or http://localhost / http://127.0.0.1 with no credentials or fragment",
        },
        400,
      );
    }
    if (!validatedUris.includes(valid)) {
      validatedUris.push(valid);
    }
  }

  const authMethod =
    typeof body.token_endpoint_auth_method === "string"
      ? body.token_endpoint_auth_method
      : "none";
  if (authMethod !== "none") {
    return jsonResponse(
      {
        error: "invalid_client_metadata",
        error_description:
          "Only public clients (token_endpoint_auth_method='none') with PKCE S256 are supported",
      },
      400,
    );
  }

  const client: RegisteredClient = {
    client_id: `whg_cli_${randomToken(18)}`,
    client_name: sanitizeClientName(body.client_name),
    redirect_uris: validatedUris,
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
    token_endpoint_auth_method: "none",
    scope: normalizeScope(typeof body.scope === "string" ? body.scope : undefined),
    client_id_issued_at: Math.floor(Date.now() / 1000),
  };

  const store = new OAuthStoreClient(env.OAUTH_STORE);
  await store.putClient(client);

  return jsonResponse(client, 201, NO_STORE_HEADERS);
}

export async function handleAuthorize(
  request: Request,
  env: Env,
  config: ResolvedConfig,
): Promise<Response> {
  if (request.method !== "GET") {
    return renderErrorPage("Method Not Allowed", "Use GET for /oauth/authorize.", 405);
  }

  const url = new URL(request.url);
  const clientId = (url.searchParams.get("client_id") ?? "").trim();
  const redirectUri = (url.searchParams.get("redirect_uri") ?? "").trim();
  const responseType = (url.searchParams.get("response_type") ?? "").trim();
  const codeChallenge = (url.searchParams.get("code_challenge") ?? "").trim();
  const codeChallengeMethod = (
    url.searchParams.get("code_challenge_method") ?? ""
  ).trim();
  const state = url.searchParams.get("state") ?? undefined;
  const scope = normalizeScope(url.searchParams.get("scope"));
  const tenantHint = (url.searchParams.get("tenant") ?? "").trim();

  if (!clientId || !redirectUri) {
    return renderErrorPage(
      "Invalid authorization request",
      "client_id and redirect_uri are required.",
      400,
    );
  }

  const store = new OAuthStoreClient(env.OAUTH_STORE);
  const client = await store.getClient(clientId);
  if (!client) {
    return renderErrorPage(
      "Unknown OAuth client",
      "The provided client_id is not registered with Whagons MCP.",
      400,
    );
  }

  if (!client.redirect_uris.includes(redirectUri)) {
    return renderErrorPage(
      "Unregistered redirect URI",
      "The redirect_uri does not match any URI registered for this client.",
      400,
    );
  }

  if (responseType !== "code") {
    return renderErrorPage(
      "Unsupported response_type",
      "Only response_type=code is supported.",
      400,
    );
  }

  if (codeChallengeMethod !== "S256" || !CODE_CHALLENGE_RE.test(codeChallenge)) {
    return renderErrorPage(
      "PKCE S256 required",
      "A valid PKCE code_challenge with code_challenge_method=S256 is required.",
      400,
    );
  }

  // Start device login on Whagons staging gateway
  const loginBody: Record<string, string> = {
    client: SERVICE_NAME,
    clientVersion: SERVER_VERSION,
    agent: client.client_name,
  };
  if (tenantHint && /^[A-Za-z0-9._-]{1,128}$/.test(tenantHint)) {
    loginBody.tenant = tenantHint;
  }

  let upstreamResp: Response;
  try {
    upstreamResp = await fetch(`${config.apiUrl}/api/v1/cli/login`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "X-Whagons-Client": `${SERVICE_NAME}/${SERVER_VERSION}`,
      },
      body: JSON.stringify(loginBody),
    });
  } catch {
    return renderErrorPage(
      "Whagons API unavailable",
      "Could not reach the Whagons staging API to start login. Please try again.",
      502,
    );
  }

  if (!upstreamResp.ok) {
    return renderErrorPage(
      "Unable to start Whagons login",
      `Whagons staging API returned HTTP ${upstreamResp.status}.`,
      502,
    );
  }

  const started = (await upstreamResp.json().catch(() => null)) as {
    deviceCode?: string;
    userCode?: string;
    verificationUri?: string;
    verificationUriComplete?: string;
    expiresIn?: number;
    interval?: number;
  } | null;

  if (
    !started?.deviceCode ||
    !started?.userCode ||
    !started?.verificationUri ||
    !started?.verificationUriComplete
  ) {
    return renderErrorPage(
      "Invalid login response",
      "Whagons staging API returned an incomplete device login payload.",
      502,
    );
  }

  if (
    !isAllowedVerificationUrl(started.verificationUriComplete, config.appUrl)
  ) {
    return renderErrorPage(
      "Invalid verification URL",
      "Whagons staging API returned an unexpected verification URL.",
      502,
    );
  }

  const encryptedDeviceCode = await encryptJson(
    { deviceCode: started.deviceCode },
    env.TOKEN_ENCRYPTION_KEY,
  );

  const now = Date.now();
  const txId = randomToken(24);
  const interval = Math.max(2, Math.min(15, Number(started.interval ?? 2)));

  const tx: PendingAuthTx = {
    txId,
    clientId: client.client_id,
    clientName: client.client_name,
    redirectUri,
    state,
    scope,
    codeChallenge,
    codeChallengeMethod: "S256",
    encryptedDeviceCode,
    userCode: started.userCode,
    verificationUri: started.verificationUri,
    verificationUriComplete: started.verificationUriComplete,
    interval,
    createdAt: now,
    expiresAt: now + TX_TTL_MS,
  };

  await store.putTx(tx);

  return renderConsentPage({
    txId,
    clientName: client.client_name,
    userCode: started.userCode,
    verificationUriComplete: started.verificationUriComplete,
    scope,
    intervalSeconds: interval,
    environmentLabel: "Staging",
  });
}

function buildRedirectUrl(
  baseUri: string,
  params: Record<string, string | undefined>,
): string {
  const target = new URL(baseUri);
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined) {
      target.searchParams.set(k, v);
    }
  }
  return target.toString();
}

export async function handleAuthorizeStatus(
  request: Request,
  env: Env,
  config: ResolvedConfig,
): Promise<Response> {
  if (request.method !== "GET") {
    return jsonResponse({ error: "method_not_allowed" }, 405, NO_STORE_HEADERS);
  }

  const url = new URL(request.url);
  const txId = (url.searchParams.get("tx") ?? "").trim();
  if (!txId) {
    return jsonResponse(
      { status: "error", error: "missing_tx" },
      400,
      NO_STORE_HEADERS,
    );
  }

  const store = new OAuthStoreClient(env.OAUTH_STORE);
  const tx = await store.getTx(txId);
  if (!tx) {
    return jsonResponse({ status: "expired" }, 200, NO_STORE_HEADERS);
  }

  const { deviceCode } = await decryptJson<{ deviceCode: string }>(
    tx.encryptedDeviceCode,
    env.TOKEN_ENCRYPTION_KEY,
  );

  let pollResp: Response;
  try {
    pollResp = await fetch(`${config.apiUrl}/api/v1/cli/login/token`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "application/json",
        "X-Whagons-Client": `${SERVICE_NAME}/${SERVER_VERSION}`,
      },
      body: JSON.stringify({ deviceCode }),
    });
  } catch {
    return jsonResponse(
      { status: "pending", interval: tx.interval },
      200,
      NO_STORE_HEADERS,
    );
  }

  const body = (await pollResp.json().catch(() => null)) as Record<
    string,
    unknown
  > | null;

  if (pollResp.ok && body && typeof body.apiKey === "string") {
    const tenantId = typeof body.tenantId === "string" ? body.tenantId : "";
    if (!tenantId) {
      await store.deleteTx(tx.txId);
      return jsonResponse(
        { status: "expired", error: "missing_tenant_id" },
        200,
        NO_STORE_HEADERS,
      );
    }

    const userObj =
      body.user && typeof body.user === "object"
        ? (body.user as Record<string, unknown>)
        : undefined;

    const credentialPayload: CredentialPayload = {
      apiKey: body.apiKey,
      tenantId,
      projectId:
        typeof body.projectId === "string" ? body.projectId : undefined,
      tenantDomain:
        typeof body.tenantDomain === "string" ? body.tenantDomain : undefined,
      keyId: typeof body.keyId === "string" ? body.keyId : undefined,
      user: userObj
        ? {
            id: typeof userObj.id === "string" ? userObj.id : undefined,
            email:
              typeof userObj.email === "string" ? userObj.email : undefined,
            name: typeof userObj.name === "string" ? userObj.name : undefined,
          }
        : undefined,
      clientName: tx.clientName,
    };

    const encryptedPayload = await encryptJson(
      credentialPayload,
      env.TOKEN_ENCRYPTION_KEY,
    );
    const code = `whg_code_${randomToken(32)}`;
    const codeHash = await sha256Hex(code);
    const now = Date.now();

    await store.putAuthCode(
      codeHash,
      {
        clientId: tx.clientId,
        redirectUri: tx.redirectUri,
        scope: tx.scope,
        codeChallenge: tx.codeChallenge,
        codeChallengeMethod: "S256",
        encryptedPayload,
        createdAt: now,
        expiresAt: now + AUTH_CODE_TTL_MS,
      },
      tx.txId,
    );

    const redirectUrl = buildRedirectUrl(tx.redirectUri, {
      code,
      state: tx.state,
    });

    return jsonResponse(
      { status: "approved", redirectUrl },
      200,
      NO_STORE_HEADERS,
    );
  }

  const errObj =
    body?.error && typeof body.error === "object"
      ? (body.error as Record<string, unknown>)
      : null;
  const errCode = String(
    errObj?.code ??
      (typeof body?.error === "string" ? body.error : undefined) ??
      body?.code ??
      "",
  );

  if (errCode === "authorization_pending") {
    return jsonResponse(
      { status: "pending", interval: tx.interval },
      200,
      NO_STORE_HEADERS,
    );
  }

  if (errCode === "slow_down") {
    const nextInterval = Math.min(15, tx.interval + 2);
    await store.updateTxInterval(tx.txId, nextInterval);
    return jsonResponse(
      { status: "pending", slowDown: true, interval: nextInterval },
      200,
      NO_STORE_HEADERS,
    );
  }

  if (errCode === "access_denied") {
    await store.deleteTx(tx.txId);
    const redirectUrl = buildRedirectUrl(tx.redirectUri, {
      error: "access_denied",
      error_description: "The user denied the authorization request",
      state: tx.state,
    });
    return jsonResponse(
      { status: "denied", redirectUrl },
      200,
      NO_STORE_HEADERS,
    );
  }

  if (errCode === "expired_token" || pollResp.status === 404) {
    await store.deleteTx(tx.txId);
    return jsonResponse({ status: "expired" }, 200, NO_STORE_HEADERS);
  }

  return jsonResponse(
    { status: "pending", interval: tx.interval },
    200,
    NO_STORE_HEADERS,
  );
}

export async function handleToken(
  request: Request,
  env: Env,
): Promise<Response> {
  if (request.method !== "POST") {
    return jsonResponse({ error: "method_not_allowed" }, 405, NO_STORE_HEADERS);
  }

  const params = await parseFormOrJson(request);
  const grantType = (params.grant_type ?? "").trim();
  const store = new OAuthStoreClient(env.OAUTH_STORE);

  if (grantType === "authorization_code") {
    const code = (params.code ?? "").trim();
    const redirectUri = (params.redirect_uri ?? "").trim();
    const codeVerifier = (params.code_verifier ?? "").trim();
    const clientId = (params.client_id ?? "").trim();

    if (!code || !redirectUri || !codeVerifier || !clientId) {
      return jsonResponse(
        {
          error: "invalid_request",
          error_description:
            "code, redirect_uri, code_verifier, and client_id are required",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    const codeHash = await sha256Hex(code);
    const record = await store.consumeAuthCode(codeHash);
    if (!record) {
      return jsonResponse(
        {
          error: "invalid_grant",
          error_description: "Authorization code is invalid, expired, or already used",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    if (record.clientId !== clientId || record.redirectUri !== redirectUri) {
      return jsonResponse(
        {
          error: "invalid_grant",
          error_description: "client_id or redirect_uri does not match authorization code",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    const pkceOk = await verifyPkceS256(codeVerifier, record.codeChallenge);
    if (!pkceOk) {
      return jsonResponse(
        {
          error: "invalid_grant",
          error_description: "PKCE S256 code_verifier verification failed",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    const accessToken = `whg_at_${randomToken(32)}`;
    const refreshToken = `whg_rt_${randomToken(32)}`;
    const [accessTokenHash, refreshTokenHash] = await Promise.all([
      sha256Hex(accessToken),
      sha256Hex(refreshToken),
    ]);
    const sessionId = randomHex(16);
    const now = Date.now();

    await store.issueTokenPair({
      sessionId,
      accessTokenHash,
      refreshTokenHash,
      accessRecord: {
        sessionId,
        clientId: record.clientId,
        scope: record.scope,
        encryptedPayload: record.encryptedPayload,
        createdAt: now,
        expiresAt: now + ACCESS_TOKEN_TTL_MS,
      },
      refreshRecord: {
        sessionId,
        clientId: record.clientId,
        scope: record.scope,
        encryptedPayload: record.encryptedPayload,
        accessTokenHash,
        createdAt: now,
        expiresAt: now + REFRESH_TOKEN_TTL_MS,
      },
    });

    return jsonResponse(
      {
        access_token: accessToken,
        token_type: "Bearer",
        expires_in: ACCESS_TOKEN_TTL_SECONDS,
        refresh_token: refreshToken,
        scope: record.scope,
      },
      200,
      NO_STORE_HEADERS,
    );
  }

  if (grantType === "refresh_token") {
    const refreshToken = (params.refresh_token ?? "").trim();
    const clientId = (params.client_id ?? "").trim() || undefined;
    if (!refreshToken) {
      return jsonResponse(
        {
          error: "invalid_request",
          error_description: "refresh_token is required",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    const oldRefreshHash = await sha256Hex(refreshToken);
    const newAccessToken = `whg_at_${randomToken(32)}`;
    const newRefreshToken = `whg_rt_${randomToken(32)}`;
    const [newAccessHash, newRefreshHash] = await Promise.all([
      sha256Hex(newAccessToken),
      sha256Hex(newRefreshToken),
    ]);

    const rotated = await store.rotateRefreshToken({
      oldRefreshHash,
      newAccessHash,
      newRefreshHash,
      accessTtlMs: ACCESS_TOKEN_TTL_MS,
      refreshTtlMs: REFRESH_TOKEN_TTL_MS,
      clientId,
    });

    if (!rotated.ok) {
      return jsonResponse(
        {
          error: "invalid_grant",
          error_description: "Refresh token is invalid, expired, or already rotated",
        },
        400,
        NO_STORE_HEADERS,
      );
    }

    return jsonResponse(
      {
        access_token: newAccessToken,
        token_type: "Bearer",
        expires_in: ACCESS_TOKEN_TTL_SECONDS,
        refresh_token: newRefreshToken,
        scope: rotated.scope ?? DEFAULT_SCOPE,
      },
      200,
      NO_STORE_HEADERS,
    );
  }

  return jsonResponse(
    {
      error: "unsupported_grant_type",
      error_description:
        "Supported grant types are authorization_code and refresh_token",
    },
    400,
    NO_STORE_HEADERS,
  );
}

export async function handleRevoke(
  request: Request,
  env: Env,
  config: ResolvedConfig,
): Promise<Response> {
  if (request.method !== "POST") {
    return jsonResponse({ error: "method_not_allowed" }, 405, NO_STORE_HEADERS);
  }

  const params = await parseFormOrJson(request);
  const token = (params.token ?? "").trim();
  if (!token) {
    return jsonResponse(
      { error: "invalid_request", error_description: "token is required" },
      400,
      NO_STORE_HEADERS,
    );
  }

  const tokenHash = await sha256Hex(token);
  const store = new OAuthStoreClient(env.OAUTH_STORE);
  const revoked = await store.revokeToken(tokenHash);

  let upstreamRevoked = false;
  if (revoked.found && revoked.encryptedPayload) {
    try {
      const cred = await decryptJson<CredentialPayload>(
        revoked.encryptedPayload,
        env.TOKEN_ENCRYPTION_KEY,
      );
      const headers: Record<string, string> = {
        Authorization: `Bearer ${cred.apiKey}`,
        "X-Gonvex-Tenant-Id": cred.tenantId,
        "X-Whagons-Client": `${SERVICE_NAME}/${SERVER_VERSION}`,
        Accept: "application/json",
      };
      if (cred.projectId) {
        headers["X-Gonvex-Project-Id"] = cred.projectId;
      }
      const resp = await fetch(`${config.apiUrl}/api/v1/me/key`, {
        method: "DELETE",
        headers,
      });
      upstreamRevoked = resp.ok || resp.status === 404;
    } catch {
      upstreamRevoked = false;
    }
  }

  return jsonResponse(
    { ok: true, revoked: revoked.found, upstreamRevoked },
    200,
    NO_STORE_HEADERS,
  );
}

export interface AuthenticatedContext {
  credentials: CredentialPayload;
  scope: string;
  clientId: string;
  sessionId: string;
}

export async function authenticateBearer(
  request: Request,
  env: Env,
): Promise<AuthenticatedContext | null> {
  const authHeader = request.headers.get("authorization") ?? "";
  const match = /^Bearer\s+([^\s]+)$/i.exec(authHeader.trim());
  if (!match?.[1]) {
    return null;
  }

  const accessTokenHash = await sha256Hex(match[1]);
  const store = new OAuthStoreClient(env.OAUTH_STORE);
  const record = await store.getAccessToken(accessTokenHash);
  if (!record) {
    return null;
  }

  try {
    const credentials = await decryptJson<CredentialPayload>(
      record.encryptedPayload,
      env.TOKEN_ENCRYPTION_KEY,
    );
    if (!credentials.apiKey || !credentials.tenantId) {
      return null;
    }
    return {
      credentials,
      scope: record.scope,
      clientId: record.clientId,
      sessionId: record.sessionId,
    };
  } catch {
    return null;
  }
}

export function unauthorizedMcpResponse(config: ResolvedConfig): Response {
  const metadataUrl = `${config.mcpOrigin}/.well-known/oauth-protected-resource`;
  return jsonResponse(
    {
      error: "unauthorized",
      error_description: "Valid OAuth 2.1 Bearer token required",
    },
    401,
    {
      "WWW-Authenticate": `Bearer realm="Whagons MCP", resource_metadata="${metadataUrl}"`,
      ...NO_STORE_HEADERS,
    },
  );
}
