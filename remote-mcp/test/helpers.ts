import { encodeBase64, sha256Base64Url } from "../src/crypto.js";
import type { Env } from "../src/env.js";
import worker, { McpOAuthStore } from "../src/index.js";

export class MockDurableObjectStorage {
  readonly data = new Map<string, unknown>();
  alarmTime: number | null = null;

  async get<T = unknown>(key: string): Promise<T | undefined>;
  async get<T = unknown>(keys: string[]): Promise<Map<string, T>>;
  async get<T = unknown>(
    keyOrKeys: string | string[],
  ): Promise<T | undefined | Map<string, T>> {
    if (Array.isArray(keyOrKeys)) {
      const out = new Map<string, T>();
      for (const k of keyOrKeys) {
        if (this.data.has(k)) {
          out.set(k, structuredClone(this.data.get(k)) as T);
        }
      }
      return out;
    }
    const val = this.data.get(keyOrKeys);
    return val === undefined ? undefined : (structuredClone(val) as T);
  }

  async put(key: string, value: unknown): Promise<void>;
  async put(entries: Record<string, unknown>): Promise<void>;
  async put(
    keyOrEntries: string | Record<string, unknown>,
    value?: unknown,
  ): Promise<void> {
    if (typeof keyOrEntries === "string") {
      this.data.set(keyOrEntries, structuredClone(value));
      return;
    }
    for (const [k, v] of Object.entries(keyOrEntries)) {
      this.data.set(k, structuredClone(v));
    }
  }

  async delete(key: string): Promise<boolean>;
  async delete(keys: string[]): Promise<number>;
  async delete(keyOrKeys: string | string[]): Promise<boolean | number> {
    if (Array.isArray(keyOrKeys)) {
      let count = 0;
      for (const k of keyOrKeys) {
        if (this.data.delete(k)) count++;
      }
      return count;
    }
    return this.data.delete(keyOrKeys);
  }

  async list<T = unknown>(options?: { prefix?: string }): Promise<Map<string, T>> {
    const out = new Map<string, T>();
    const prefix = options?.prefix ?? "";
    for (const [k, v] of this.data.entries()) {
      if (!prefix || k.startsWith(prefix)) {
        out.set(k, structuredClone(v) as T);
      }
    }
    return out;
  }

  async getAlarm(): Promise<number | null> {
    return this.alarmTime;
  }

  async setAlarm(scheduledTime: number | Date): Promise<void> {
    this.alarmTime =
      scheduledTime instanceof Date ? scheduledTime.getTime() : scheduledTime;
  }

  dumpSerialized(): string {
    const obj: Record<string, unknown> = {};
    for (const [k, v] of this.data.entries()) {
      obj[k] = v;
    }
    return JSON.stringify(obj);
  }
}

export function generateTestKey(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return encodeBase64(bytes);
}

export interface TestHarness {
  env: Env;
  storage: MockDurableObjectStorage;
  store: McpOAuthStore;
}

export function createTestHarness(overrides?: Partial<Env>): TestHarness {
  const storage = new MockDurableObjectStorage();
  const state = {
    storage,
  } as unknown as DurableObjectState;

  let storeInstance!: McpOAuthStore;

  const namespace = {
    idFromName(name: string) {
      return { toString: () => name } as DurableObjectId;
    },
    get(_id: DurableObjectId) {
      return {
        fetch: (input: RequestInfo | URL, init?: RequestInit) => {
          const req =
            input instanceof Request ? input : new Request(input, init);
          return storeInstance.fetch(req);
        },
      } as unknown as DurableObjectStub;
    },
  } as unknown as DurableObjectNamespace;

  const env: Env = {
    OAUTH_STORE: namespace,
    TOKEN_ENCRYPTION_KEY: generateTestKey(),
    WHAGONS_API_URL: "https://api.staging.whagons.com",
    WHAGONS_APP_URL: "https://staging.whagons.com",
    WHAGONS_DOCS_URL: "https://docs.staging.whagons.com",
    MCP_ORIGIN: "https://mcp.whagons.com",
    ...overrides,
  };

  storeInstance = new McpOAuthStore(state, env);

  return { env, storage, store: storeInstance };
}

export async function completeOAuthFlow(
  env: Env,
  options?: {
    clientName?: string;
    redirectUri?: string;
    apiKey?: string;
    tenantId?: string;
    projectId?: string;
    tenantDomain?: string;
    keyId?: string;
  },
): Promise<{
  clientId: string;
  accessToken: string;
  refreshToken: string;
  codeVerifier: string;
}> {
  const clientName = options?.clientName ?? "Claude Test Client";
  const redirectUri = options?.redirectUri ?? "https://claude.ai/api/mcp/auth_callback";
  const apiKey = options?.apiKey ?? "whg_live_0123456789abcdef0123456789abcd";
  const tenantId = options?.tenantId ?? "tenant_staging_acme";
  const projectId = options?.projectId ?? "proj_staging_01";
  const tenantDomain = options?.tenantDomain ?? "acme";
  const keyId = options?.keyId ?? "key_abc123";

  const regResp = await worker.fetch(
    new Request("https://mcp.whagons.com/oauth/register", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        client_name: clientName,
        redirect_uris: [redirectUri],
      }),
    }),
    env,
  );
  if (regResp.status !== 201) {
    throw new Error(`Register failed: ${regResp.status}`);
  }
  const registered = (await regResp.json()) as { client_id: string };

  const codeVerifier = "a".repeat(64);
  const codeChallenge = await sha256Base64Url(codeVerifier);

  const originalFetch = globalThis.fetch;
  let capturedDeviceCode = "dev_code_secret_0001";

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    if (url === "https://api.staging.whagons.com/api/v1/cli/login") {
      return new Response(
        JSON.stringify({
          deviceCode: capturedDeviceCode,
          userCode: "BCDF-GHJK",
          verificationUri: "https://staging.whagons.com/cli/authorize",
          verificationUriComplete:
            "https://staging.whagons.com/cli/authorize?code=BCDF-GHJK",
          expiresIn: 600,
          interval: 2,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    if (url === "https://api.staging.whagons.com/api/v1/cli/login/token") {
      return new Response(
        JSON.stringify({
          apiKey,
          tenantId,
          projectId,
          tenantDomain,
          keyId,
          user: { id: "member_42", email: "ana@acme.test", name: "Ana López" },
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    }
    return originalFetch(input, init);
  }) as typeof fetch;

  try {
    const authUrl = new URL("https://mcp.whagons.com/oauth/authorize");
    authUrl.searchParams.set("client_id", registered.client_id);
    authUrl.searchParams.set("redirect_uri", redirectUri);
    authUrl.searchParams.set("response_type", "code");
    authUrl.searchParams.set("code_challenge", codeChallenge);
    authUrl.searchParams.set("code_challenge_method", "S256");
    authUrl.searchParams.set("state", "xyz_state_123");

    const authResp = await worker.fetch(new Request(authUrl.toString()), env);
    const html = await authResp.text();
    const txMatch = /var tx = "([^"]+)"/.exec(html);
    if (!txMatch?.[1]) {
      throw new Error("Could not extract tx from consent page");
    }
    const txId = decodeURIComponent(txMatch[1]);

    const statusResp = await worker.fetch(
      new Request(
        `https://mcp.whagons.com/oauth/authorize/status?tx=${encodeURIComponent(txId)}`,
      ),
      env,
    );
    const statusJson = (await statusResp.json()) as {
      status: string;
      redirectUrl: string;
    };
    const redirectBack = new URL(statusJson.redirectUrl);
    const code = redirectBack.searchParams.get("code")!;

    const tokenResp = await worker.fetch(
      new Request("https://mcp.whagons.com/oauth/token", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "authorization_code",
          code,
          redirect_uri: redirectUri,
          client_id: registered.client_id,
          code_verifier: codeVerifier,
        }),
      }),
      env,
    );
    const tokens = (await tokenResp.json()) as {
      access_token: string;
      refresh_token: string;
    };

    return {
      clientId: registered.client_id,
      accessToken: tokens.access_token,
      refreshToken: tokens.refresh_token,
      codeVerifier,
    };
  } finally {
    globalThis.fetch = originalFetch;
  }
}
