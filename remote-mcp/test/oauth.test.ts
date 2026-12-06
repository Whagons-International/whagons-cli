import { afterEach, describe, expect, it, vi } from "vitest";
import { sha256Base64Url } from "../src/crypto.js";
import worker from "../src/index.js";
import { createTestHarness } from "./helpers.js";

describe("OAuth 2.1 Discovery, DCR, Device Consent Bridge, PKCE, Rotation & Revocation", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("serves /healthz targeting staging only", async () => {
    const { env } = createTestHarness();
    const res = await worker.fetch(
      new Request("https://mcp.whagons.com/healthz"),
      env,
    );
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({
      ok: true,
      service: "whagons-remote-mcp",
      environment: "staging",
      apiUrl: "https://api.staging.whagons.com",
    });
  });

  it("serves RFC 9728 Protected Resource Metadata on both paths", async () => {
    const { env } = createTestHarness();
    for (const path of [
      "/.well-known/oauth-protected-resource",
      "/.well-known/oauth-protected-resource/mcp",
    ]) {
      const res = await worker.fetch(
        new Request(`https://mcp.whagons.com${path}`),
        env,
      );
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual({
        resource: "https://mcp.whagons.com/mcp",
        authorization_servers: ["https://mcp.whagons.com"],
        bearer_methods_supported: ["header"],
        scopes_supported: ["whagons:read", "whagons:write"],
      });
    }
  });

  it("serves RFC 8414 Authorization Server Metadata", async () => {
    const { env } = createTestHarness();
    const res = await worker.fetch(
      new Request("https://mcp.whagons.com/.well-known/oauth-authorization-server"),
      env,
    );
    expect(res.status).toBe(200);
    const meta = (await res.json()) as Record<string, unknown>;
    expect(meta).toMatchObject({
      issuer: "https://mcp.whagons.com",
      authorization_endpoint: "https://mcp.whagons.com/oauth/authorize",
      token_endpoint: "https://mcp.whagons.com/oauth/token",
      registration_endpoint: "https://mcp.whagons.com/oauth/register",
      revocation_endpoint: "https://mcp.whagons.com/oauth/revoke",
      response_types_supported: ["code"],
      grant_types_supported: ["authorization_code", "refresh_token"],
      code_challenge_methods_supported: ["S256"],
      token_endpoint_auth_methods_supported: ["none"],
    });
  });

  it("validates redirect_uris strictly on POST /oauth/register", async () => {
    const { env } = createTestHarness();

    const badUris = [
      "javascript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "https://user:pass@evil.example/cb",
      "http://example.com/callback",
      "https://example.com/callback#frag",
      "ftp://example.com/callback",
      "",
    ];

    for (const uri of badUris) {
      const res = await worker.fetch(
        new Request("https://mcp.whagons.com/oauth/register", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            client_name: "Bad Client",
            redirect_uris: [uri],
          }),
        }),
        env,
      );
      expect(res.status, `expected rejection for ${uri}`).toBe(400);
    }

    // Valid HTTPS + loopback HTTP URIs succeed
    const okRes = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/register", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          client_name: "Claude Desktop",
          redirect_uris: [
            "https://claude.ai/api/mcp/auth_callback",
            "http://localhost:8765/callback",
            "http://127.0.0.1:4321/callback",
          ],
        }),
      }),
      env,
    );
    expect(okRes.status).toBe(201);
    const body = (await okRes.json()) as Record<string, unknown>;
    expect(body.client_id).toMatch(/^whg_cli_/);
    expect(body.token_endpoint_auth_method).toBe("none");
    expect(body.redirect_uris).toHaveLength(3);
  });

  it("runs complete authorize -> poll -> single-use code -> PKCE token -> refresh rotation -> revoke flow with AES-GCM encryption at rest", async () => {
    const { env, storage } = createTestHarness();
    const rawApiKey = "whg_live_0123456789abcdef0123456789abcd";
    const rawDeviceCode = "dev_secret_999999";
    const redirectUri = "https://claude.ai/api/mcp/auth_callback";

    // 1. Register client (with XSS payload in client_name to test HTML escaping)
    const regResp = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/register", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          client_name: 'Claude <script>alert("xss")</script>',
          redirect_uris: [redirectUri],
        }),
      }),
      env,
    );
    expect(regResp.status).toBe(201);
    const { client_id: clientId } = (await regResp.json()) as {
      client_id: string;
    };

    // 2. Reject invalid authorize parameters
    const badPkce = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize?client_id=${encodeURIComponent(clientId)}&redirect_uri=${encodeURIComponent(redirectUri)}&response_type=code&code_challenge=abc&code_challenge_method=plain`,
      ),
      env,
    );
    expect(badPkce.status).toBe(400);

    // 3. Mock upstream device login start, pending/slow_down/approved polls, and DELETE /api/v1/me/key
    let pollAttempt = 0;
    let revokeCalledWith: { auth: string | null; tenant: string | null; project: string | null } | null = null;
    let loginStartBody: Record<string, unknown> | null = null;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url === "https://api.staging.whagons.com/api/v1/cli/login" && init?.method === "POST") {
        loginStartBody = JSON.parse(String(init.body)) as Record<string, unknown>;
        return new Response(
          JSON.stringify({
            deviceCode: rawDeviceCode,
            userCode: "WXYZ-MNPR",
            verificationUri: "https://staging.whagons.com/cli/authorize",
            verificationUriComplete:
              "https://staging.whagons.com/cli/authorize?code=WXYZ-MNPR",
            expiresIn: 600,
            interval: 2,
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }

      if (url === "https://api.staging.whagons.com/api/v1/cli/login/token" && init?.method === "POST") {
        pollAttempt++;
        if (pollAttempt === 1) {
          return new Response(
            JSON.stringify({ error: { code: "authorization_pending" } }),
            { status: 400, headers: { "Content-Type": "application/json" } },
          );
        }
        if (pollAttempt === 2) {
          return new Response(
            JSON.stringify({ error: { code: "slow_down" } }),
            { status: 400, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response(
          JSON.stringify({
            apiKey: rawApiKey,
            tenantId: "tenant_acme",
            projectId: "proj_01",
            tenantDomain: "acme",
            keyId: "key_01",
            user: { id: "u_1", email: "dev@acme.test", name: "Dev User" },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }

      if (url === "https://api.staging.whagons.com/api/v1/me/key" && init?.method === "DELETE") {
        const headers = new Headers(init.headers);
        revokeCalledWith = {
          auth: headers.get("authorization"),
          tenant: headers.get("x-gonvex-tenant-id"),
          project: headers.get("x-gonvex-project-id"),
        };
        return new Response(JSON.stringify({ ok: true }), { status: 200 });
      }

      throw new Error(`Unexpected fetch: ${init?.method ?? "GET"} ${url}`);
    });

    const codeVerifier = "V".repeat(50);
    const codeChallenge = await sha256Base64Url(codeVerifier);

    // 4. GET /oauth/authorize -> renders CSP-hardened consent bridge HTML
    const authUrl = new URL("https://mcp.whagons.com/oauth/authorize");
    authUrl.searchParams.set("client_id", clientId);
    authUrl.searchParams.set("redirect_uri", redirectUri);
    authUrl.searchParams.set("response_type", "code");
    authUrl.searchParams.set("code_challenge", codeChallenge);
    authUrl.searchParams.set("code_challenge_method", "S256");
    authUrl.searchParams.set("state", "st_42");

    const authResp = await worker.fetch(new Request(authUrl.toString()), env);
    expect(authResp.status).toBe(200);
    expect(authResp.headers.get("content-security-policy")).toContain("default-src 'none'");
    expect(authResp.headers.get("x-frame-options")).toBe("DENY");
    const html = await authResp.text();
    expect(html).toContain("WXYZ-MNPR");
    expect(html).toContain("https://staging.whagons.com/cli/authorize?code=WXYZ-MNPR");
    expect(html).toContain("<svg");
    expect(html).toContain("&lt;script&gt;alert(&quot;xss&quot;)&lt;/script&gt;");
    expect(html).not.toContain('Claude <script>alert("xss")</script>');
    expect(loginStartBody).toMatchObject({
      client: "whagons-remote-mcp",
      agent: 'Claude <script>alert("xss")</script>',
    });

    // Verify deviceCode is encrypted at rest inside DO storage
    expect(storage.dumpSerialized()).not.toContain(rawDeviceCode);

    const txMatch = /var tx = "([^"]+)"/.exec(html);
    expect(txMatch?.[1]).toBeTruthy();
    const txId = decodeURIComponent(txMatch![1]!);

    // 5. Poll 1: pending
    const poll1 = await worker.fetch(
      new Request(`https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`),
      env,
    );
    expect(await poll1.json()).toEqual({ status: "pending", interval: 2 });

    // 6. Poll 2: slow_down bumps interval
    const poll2 = await worker.fetch(
      new Request(`https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`),
      env,
    );
    expect(await poll2.json()).toEqual({
      status: "pending",
      slowDown: true,
      interval: 4,
    });

    // 7. Poll 3: approved -> mints code, deletes tx, NEVER exposes apiKey to browser
    const poll3 = await worker.fetch(
      new Request(`https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`),
      env,
    );
    const poll3Text = await poll3.text();
    expect(poll3Text).not.toContain(rawApiKey);
    const poll3Body = JSON.parse(poll3Text) as {
      status: string;
      redirectUrl: string;
    };
    expect(poll3Body.status).toBe("approved");
    const back = new URL(poll3Body.redirectUrl);
    expect(back.origin + back.pathname).toBe(redirectUri);
    expect(back.searchParams.get("state")).toBe("st_42");
    const authCode = back.searchParams.get("code")!;
    expect(authCode).toMatch(/^whg_code_/);

    // Tx is deleted so subsequent status poll returns expired
    const poll4 = await worker.fetch(
      new Request(`https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`),
      env,
    );
    expect(await poll4.json()).toEqual({ status: "expired" });

    // Verify raw apiKey and raw authCode NEVER exist in plaintext inside DO storage
    const serializedAfterApprove = storage.dumpSerialized();
    expect(serializedAfterApprove).not.toContain(rawApiKey);
    expect(serializedAfterApprove).not.toContain(authCode);

    // 8. Token exchange with wrong verifier fails AND consumes single-use code!
    // Wait: let's test wrong verifier on a separate code first, OR verify valid exchange then replay rejection.
    const tokenOk = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "authorization_code",
          code: authCode,
          redirect_uri: redirectUri,
          client_id: clientId,
          code_verifier: codeVerifier,
        }),
      }),
      env,
    );
    expect(tokenOk.status).toBe(200);
    const tokens1 = (await tokenOk.json()) as {
      access_token: string;
      token_type: string;
      expires_in: number;
      refresh_token: string;
      scope: string;
    };
    expect(tokens1.token_type).toBe("Bearer");
    expect(tokens1.expires_in).toBe(3600);
    expect(tokens1.access_token).toMatch(/^whg_at_/);
    expect(tokens1.refresh_token).toMatch(/^whg_rt_/);
    expect(tokens1.scope).toBe("whagons:read whagons:write");

    // Verify DO storage has zero plaintext tokens or API key
    const serializedAfterToken = storage.dumpSerialized();
    expect(serializedAfterToken).not.toContain(rawApiKey);
    expect(serializedAfterToken).not.toContain(tokens1.access_token);
    expect(serializedAfterToken).not.toContain(tokens1.refresh_token);

    // 9. Replaying the same authorization code MUST fail (single-use)
    const replayRes = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "authorization_code",
          code: authCode,
          redirect_uri: redirectUri,
          client_id: clientId,
          code_verifier: codeVerifier,
        }),
      }),
      env,
    );
    expect(replayRes.status).toBe(400);
    expect((await replayRes.json()) as Record<string, unknown>).toMatchObject({
      error: "invalid_grant",
    });

    // 10. Refresh token rotation
    const refreshRes = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "refresh_token",
          refresh_token: tokens1.refresh_token,
          client_id: clientId,
        }),
      }),
      env,
    );
    expect(refreshRes.status).toBe(200);
    const tokens2 = (await refreshRes.json()) as {
      access_token: string;
      refresh_token: string;
    };
    expect(tokens2.access_token).not.toBe(tokens1.access_token);
    expect(tokens2.refresh_token).not.toBe(tokens1.refresh_token);

    // Reusing old refresh token MUST fail
    const oldRefreshReplay = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "refresh_token",
          refresh_token: tokens1.refresh_token,
          client_id: clientId,
        }),
      }),
      env,
    );
    expect(oldRefreshReplay.status).toBe(400);

    // Old access token MUST be rejected by /mcp
    const oldAccessCheck = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "POST",
        headers: {
          Authorization: `Bearer ${tokens1.access_token}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "ping" }),
      }),
      env,
    );
    expect(oldAccessCheck.status).toBe(401);

    // New access token works on /mcp
    const newAccessCheck = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "POST",
        headers: {
          Authorization: `Bearer ${tokens2.access_token}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "ping" }),
      }),
      env,
    );
    expect(newAccessCheck.status).toBe(200);

    // 11. Revoke calls DELETE /api/v1/me/key and deletes both access & refresh tokens from DO
    const revokeRes = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/revoke", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({ token: tokens2.refresh_token }),
      }),
      env,
    );
    expect(revokeRes.status).toBe(200);
    expect(await revokeRes.json()).toEqual({
      ok: true,
      revoked: true,
      upstreamRevoked: true,
    });
    expect(revokeCalledWith).toEqual({
      auth: `Bearer ${rawApiKey}`,
      tenant: "tenant_acme",
      project: "proj_01",
    });

    // After revocation, access token is rejected with 401
    const afterRevoke = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "POST",
        headers: {
          Authorization: `Bearer ${tokens2.access_token}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "ping" }),
      }),
      env,
    );
    expect(afterRevoke.status).toBe(401);
  });

  it("rejects PKCE S256 mismatch on token exchange", async () => {
    const { env } = createTestHarness();
    const redirectUri = "https://chatgpt.com/connector_platform_oauth_redirect";

    const reg = (await (
      await worker.fetch(
        new Request("https://mcp.whagons.com/oauth/register", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            client_name: "ChatGPT",
            redirect_uris: [redirectUri],
          }),
        }),
        env,
      )
    ).json()) as { client_id: string };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.endsWith("/cli/login")) {
        return new Response(
          JSON.stringify({
            deviceCode: "dev_pkce_test",
            userCode: "BCDF-GHJK",
            verificationUri: "https://staging.whagons.com/cli/authorize",
            verificationUriComplete:
              "https://staging.whagons.com/cli/authorize?code=BCDF-GHJK",
            expiresIn: 600,
            interval: 2,
          }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({
          apiKey: "whg_live_pkce",
          tenantId: "t_1",
        }),
        { status: 200 },
      );
    });

    const rightVerifier = "R".repeat(64);
    const wrongVerifier = "W".repeat(64);
    const challenge = await sha256Base64Url(rightVerifier);

    const authResp = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize?client_id=${reg.client_id}&redirect_uri=${encodeURIComponent(redirectUri)}&response_type=code&code_challenge=${challenge}&code_challenge_method=S256`,
      ),
      env,
    );
    const html = await authResp.text();
    const txId = decodeURIComponent(/var tx = "([^"]+)"/.exec(html)![1]!);
    const statusJson = (await (
      await worker.fetch(
        new Request(
          `https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`,
        ),
        env,
      )
    ).json()) as { redirectUrl: string };
    const code = new URL(statusJson.redirectUrl).searchParams.get("code")!;

    const badToken = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "authorization_code",
          code,
          redirect_uri: redirectUri,
          client_id: reg.client_id,
          code_verifier: wrongVerifier,
        }),
      }),
      env,
    );
    expect(badToken.status).toBe(400);
    expect(await badToken.json()).toMatchObject({ error: "invalid_grant" });
  });

  it("handles access_denied, unregistered redirect_uri, access_token revocation, and DO alarm expiry sweep", async () => {
    const { env, storage, store } = createTestHarness();
    const redirectUri = "http://localhost:9999/cb";

    const reg = (await (
      await worker.fetch(
        new Request("https://mcp.whagons.com/oauth/register", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            client_name: "Local Test",
            redirect_uris: [redirectUri],
          }),
        }),
        env,
      )
    ).json()) as { client_id: string };

    // Unregistered redirect_uri returns 400 HTML directly (never 302 redirect)
    const challenge = await sha256Base64Url("Z".repeat(64));
    const badRedir = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize?client_id=${reg.client_id}&redirect_uri=${encodeURIComponent("https://evil.example/cb")}&response_type=code&code_challenge=${challenge}&code_challenge_method=S256`,
      ),
      env,
    );
    expect(badRedir.status).toBe(400);

    // access_denied during status poll cleans up tx and returns denied redirectUrl
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      if (url.endsWith("/cli/login")) {
        return new Response(
          JSON.stringify({
            deviceCode: "dev_denied",
            userCode: "QRST-VWXZ",
            verificationUri: "https://staging.whagons.com/cli/authorize",
            verificationUriComplete:
              "https://staging.whagons.com/cli/authorize?code=QRST-VWXZ",
            expiresIn: 600,
            interval: 2,
          }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({ error: { code: "access_denied" } }),
        { status: 400 },
      );
    });

    const authResp = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize?client_id=${reg.client_id}&redirect_uri=${encodeURIComponent(redirectUri)}&response_type=code&code_challenge=${challenge}&code_challenge_method=S256&state=denied_state`,
      ),
      env,
    );
    const html = await authResp.text();
    const txId = decodeURIComponent(/var tx = "([^"]+)"/.exec(html)![1]!);

    const statusResp = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`,
      ),
      env,
    );
    const statusBody = (await statusResp.json()) as {
      status: string;
      redirectUrl: string;
    };
    expect(statusBody.status).toBe("denied");
    const errUrl = new URL(statusBody.redirectUrl);
    expect(errUrl.searchParams.get("error")).toBe("access_denied");
    expect(errUrl.searchParams.get("state")).toBe("denied_state");

    // DO alarm sweeps expired entries
    await storage.put("tx:expired_test", { expiresAt: Date.now() - 1000 });
    await storage.put("code:expired_test", { expiresAt: Date.now() - 1000 });
    await store.alarm();
    expect(await storage.get("tx:expired_test")).toBeUndefined();
    expect(await storage.get("code:expired_test")).toBeUndefined();
  });
});
