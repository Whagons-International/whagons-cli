import type { EncryptedPayload } from "./crypto.js";
import type { Env } from "./env.js";

export interface RegisteredClient {
  client_id: string;
  client_name: string;
  redirect_uris: string[];
  grant_types: string[];
  response_types: string[];
  token_endpoint_auth_method: "none";
  scope: string;
  client_id_issued_at: number;
}

export interface CredentialPayload {
  apiKey: string;
  tenantId: string;
  projectId?: string;
  tenantDomain?: string;
  keyId?: string;
  user?: {
    id?: string;
    email?: string;
    name?: string;
  };
  clientName: string;
}

export interface PendingAuthTx {
  txId: string;
  clientId: string;
  clientName: string;
  redirectUri: string;
  state?: string;
  scope: string;
  codeChallenge: string;
  codeChallengeMethod: "S256";
  encryptedDeviceCode: EncryptedPayload;
  userCode: string;
  verificationUri: string;
  verificationUriComplete: string;
  interval: number;
  createdAt: number;
  expiresAt: number;
}

export interface StoredAuthCode {
  clientId: string;
  redirectUri: string;
  scope: string;
  codeChallenge: string;
  codeChallengeMethod: "S256";
  encryptedPayload: EncryptedPayload;
  createdAt: number;
  expiresAt: number;
}

export interface StoredAccessToken {
  sessionId: string;
  clientId: string;
  scope: string;
  encryptedPayload: EncryptedPayload;
  createdAt: number;
  expiresAt: number;
}

export interface StoredRefreshToken {
  sessionId: string;
  clientId: string;
  scope: string;
  encryptedPayload: EncryptedPayload;
  accessTokenHash: string;
  createdAt: number;
  expiresAt: number;
}

interface StoredSessionIndex {
  accessTokenHash: string;
  refreshTokenHash: string;
  expiresAt: number;
}

const PREFIX_CLIENT = "client:";
const PREFIX_TX = "tx:";
const PREFIX_CODE = "code:";
const PREFIX_ACCESS = "access:";
const PREFIX_REFRESH = "refresh:";
const PREFIX_SESSION = "session:";

const SWEEP_INTERVAL_MS = 10 * 60 * 1000;
const SINGLETON_NAME = "whagons-remote-mcp-oauth-v1";

function okJson(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

export class McpOAuthStore implements DurableObject {
  private readonly state: DurableObjectState;

  constructor(state: DurableObjectState, _env: Env) {
    this.state = state;
  }

  private async ensureAlarm(): Promise<void> {
    const existing = await this.state.storage.getAlarm();
    if (existing === null) {
      await this.state.storage.setAlarm(Date.now() + SWEEP_INTERVAL_MS);
    }
  }

  async alarm(): Promise<void> {
    const now = Date.now();
    const prefixes = [
      PREFIX_TX,
      PREFIX_CODE,
      PREFIX_ACCESS,
      PREFIX_REFRESH,
      PREFIX_SESSION,
    ];
    let remaining = 0;

    for (const prefix of prefixes) {
      const entries = await this.state.storage.list<{ expiresAt?: number }>({
        prefix,
      });
      const expiredKeys: string[] = [];
      for (const [key, value] of entries) {
        if (typeof value?.expiresAt === "number" && value.expiresAt <= now) {
          expiredKeys.push(key);
        } else {
          remaining++;
        }
      }
      if (expiredKeys.length > 0) {
        await this.state.storage.delete(expiredKeys);
      }
    }

    if (remaining > 0) {
      await this.state.storage.setAlarm(Date.now() + SWEEP_INTERVAL_MS);
    }
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const now = Date.now();

    if (request.method !== "POST") {
      return okJson({ error: "method_not_allowed" }, 405);
    }

    const body = (await request.json().catch(() => ({}))) as Record<
      string,
      unknown
    >;

    switch (url.pathname) {
      case "/clients/put": {
        const client = body.client as RegisteredClient;
        if (!client?.client_id) {
          return okJson({ error: "missing_client_id" }, 400);
        }
        await this.state.storage.put(
          `${PREFIX_CLIENT}${client.client_id}`,
          client,
        );
        return okJson({ ok: true });
      }

      case "/clients/get": {
        const clientId = String(body.clientId ?? "");
        const client =
          (await this.state.storage.get<RegisteredClient>(
            `${PREFIX_CLIENT}${clientId}`,
          )) ?? null;
        return okJson({ client });
      }

      case "/tx/put": {
        const tx = body.tx as PendingAuthTx;
        if (!tx?.txId) {
          return okJson({ error: "missing_tx_id" }, 400);
        }
        await this.state.storage.put(`${PREFIX_TX}${tx.txId}`, tx);
        await this.ensureAlarm();
        return okJson({ ok: true });
      }

      case "/tx/get": {
        const txId = String(body.txId ?? "");
        const key = `${PREFIX_TX}${txId}`;
        const tx = await this.state.storage.get<PendingAuthTx>(key);
        if (!tx) {
          return okJson({ tx: null });
        }
        if (tx.expiresAt <= now) {
          await this.state.storage.delete(key);
          return okJson({ tx: null, expired: true });
        }
        return okJson({ tx });
      }

      case "/tx/delete": {
        const txId = String(body.txId ?? "");
        await this.state.storage.delete(`${PREFIX_TX}${txId}`);
        return okJson({ ok: true });
      }

      case "/tx/update-interval": {
        const txId = String(body.txId ?? "");
        const interval = Number(body.interval ?? 2);
        const key = `${PREFIX_TX}${txId}`;
        const tx = await this.state.storage.get<PendingAuthTx>(key);
        if (tx && tx.expiresAt > now) {
          tx.interval = Math.max(2, Math.min(30, interval));
          await this.state.storage.put(key, tx);
        }
        return okJson({ ok: true });
      }

      case "/codes/put": {
        const codeHash = String(body.codeHash ?? "");
        const record = body.record as StoredAuthCode;
        const deleteTxId =
          typeof body.deleteTxId === "string" ? body.deleteTxId : undefined;
        if (!codeHash || !record) {
          return okJson({ error: "invalid_code_put" }, 400);
        }
        await this.state.storage.put(`${PREFIX_CODE}${codeHash}`, record);
        if (deleteTxId) {
          await this.state.storage.delete(`${PREFIX_TX}${deleteTxId}`);
        }
        await this.ensureAlarm();
        return okJson({ ok: true });
      }

      case "/codes/consume": {
        const codeHash = String(body.codeHash ?? "");
        const key = `${PREFIX_CODE}${codeHash}`;
        const record = await this.state.storage.get<StoredAuthCode>(key);
        // Single-use: always delete immediately on consumption attempt
        if (record) {
          await this.state.storage.delete(key);
        }
        if (!record || record.expiresAt <= now) {
          return okJson({ record: null });
        }
        return okJson({ record });
      }

      case "/tokens/issue": {
        const sessionId = String(body.sessionId ?? "");
        const accessTokenHash = String(body.accessTokenHash ?? "");
        const refreshTokenHash = String(body.refreshTokenHash ?? "");
        const accessRecord = body.accessRecord as StoredAccessToken;
        const refreshRecord = body.refreshRecord as StoredRefreshToken;
        if (
          !sessionId ||
          !accessTokenHash ||
          !refreshTokenHash ||
          !accessRecord ||
          !refreshRecord
        ) {
          return okJson({ error: "invalid_token_issue" }, 400);
        }
        const sessionIndex: StoredSessionIndex = {
          accessTokenHash,
          refreshTokenHash,
          expiresAt: Math.max(accessRecord.expiresAt, refreshRecord.expiresAt),
        };
        await this.state.storage.put({
          [`${PREFIX_ACCESS}${accessTokenHash}`]: accessRecord,
          [`${PREFIX_REFRESH}${refreshTokenHash}`]: refreshRecord,
          [`${PREFIX_SESSION}${sessionId}`]: sessionIndex,
        });
        await this.ensureAlarm();
        return okJson({ ok: true });
      }

      case "/tokens/get-access": {
        const accessTokenHash = String(body.accessTokenHash ?? "");
        const key = `${PREFIX_ACCESS}${accessTokenHash}`;
        const record = await this.state.storage.get<StoredAccessToken>(key);
        if (!record) {
          return okJson({ record: null });
        }
        if (record.expiresAt <= now) {
          await this.state.storage.delete(key);
          return okJson({ record: null, expired: true });
        }
        return okJson({ record });
      }

      case "/tokens/rotate": {
        const oldRefreshHash = String(body.oldRefreshHash ?? "");
        const newAccessHash = String(body.newAccessHash ?? "");
        const newRefreshHash = String(body.newRefreshHash ?? "");
        const accessTtlMs = Number(body.accessTtlMs ?? 3600 * 1000);
        const refreshTtlMs = Number(body.refreshTtlMs ?? 30 * 24 * 3600 * 1000);
        const expectedClientId =
          typeof body.clientId === "string" ? body.clientId : undefined;

        const oldRefreshKey = `${PREFIX_REFRESH}${oldRefreshHash}`;
        const existing =
          await this.state.storage.get<StoredRefreshToken>(oldRefreshKey);

        if (!existing) {
          return okJson({ record: null, error: "invalid_grant" });
        }
        // Always consume old refresh token on attempt
        await this.state.storage.delete([
          oldRefreshKey,
          `${PREFIX_ACCESS}${existing.accessTokenHash}`,
        ]);

        if (existing.expiresAt <= now) {
          await this.state.storage.delete(
            `${PREFIX_SESSION}${existing.sessionId}`,
          );
          return okJson({ record: null, error: "invalid_grant" });
        }

        if (expectedClientId && existing.clientId !== expectedClientId) {
          await this.state.storage.delete(
            `${PREFIX_SESSION}${existing.sessionId}`,
          );
          return okJson({ record: null, error: "client_mismatch" });
        }

        const newAccess: StoredAccessToken = {
          sessionId: existing.sessionId,
          clientId: existing.clientId,
          scope: existing.scope,
          encryptedPayload: existing.encryptedPayload,
          createdAt: now,
          expiresAt: now + accessTtlMs,
        };
        const newRefresh: StoredRefreshToken = {
          sessionId: existing.sessionId,
          clientId: existing.clientId,
          scope: existing.scope,
          encryptedPayload: existing.encryptedPayload,
          accessTokenHash: newAccessHash,
          createdAt: now,
          expiresAt: now + refreshTtlMs,
        };
        const sessionIndex: StoredSessionIndex = {
          accessTokenHash: newAccessHash,
          refreshTokenHash: newRefreshHash,
          expiresAt: Math.max(newAccess.expiresAt, newRefresh.expiresAt),
        };

        await this.state.storage.put({
          [`${PREFIX_ACCESS}${newAccessHash}`]: newAccess,
          [`${PREFIX_REFRESH}${newRefreshHash}`]: newRefresh,
          [`${PREFIX_SESSION}${existing.sessionId}`]: sessionIndex,
        });
        await this.ensureAlarm();

        return okJson({
          ok: true,
          scope: existing.scope,
          clientId: existing.clientId,
        });
      }

      case "/tokens/revoke": {
        const tokenHash = String(body.tokenHash ?? "");
        const accessRecord = await this.state.storage.get<StoredAccessToken>(
          `${PREFIX_ACCESS}${tokenHash}`,
        );
        const refreshRecord = accessRecord
          ? undefined
          : await this.state.storage.get<StoredRefreshToken>(
              `${PREFIX_REFRESH}${tokenHash}`,
            );

        const found = accessRecord ?? refreshRecord;
        if (!found) {
          return okJson({ found: false });
        }

        const sessionKey = `${PREFIX_SESSION}${found.sessionId}`;
        const session =
          await this.state.storage.get<StoredSessionIndex>(sessionKey);

        const keysToDelete = new Set<string>([
          sessionKey,
          `${PREFIX_ACCESS}${tokenHash}`,
          `${PREFIX_REFRESH}${tokenHash}`,
        ]);
        if (session) {
          keysToDelete.add(`${PREFIX_ACCESS}${session.accessTokenHash}`);
          keysToDelete.add(`${PREFIX_REFRESH}${session.refreshTokenHash}`);
        }
        if (refreshRecord?.accessTokenHash) {
          keysToDelete.add(`${PREFIX_ACCESS}${refreshRecord.accessTokenHash}`);
        }

        await this.state.storage.delete(Array.from(keysToDelete));

        return okJson({
          found: true,
          encryptedPayload: found.encryptedPayload,
        });
      }

      default:
        return okJson({ error: "not_found" }, 404);
    }
  }
}

export class OAuthStoreClient {
  private readonly stub: DurableObjectStub;

  constructor(namespace: DurableObjectNamespace) {
    const id = namespace.idFromName(SINGLETON_NAME);
    this.stub = namespace.get(id);
  }

  private async rpc<T>(path: string, payload: Record<string, unknown>): Promise<T> {
    const response = await this.stub.fetch(`https://oauth-store.internal${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!response.ok) {
      throw new Error(`OAuthStore RPC ${path} failed with ${response.status}`);
    }
    return (await response.json()) as T;
  }

  async putClient(client: RegisteredClient): Promise<void> {
    await this.rpc("/clients/put", { client });
  }

  async getClient(clientId: string): Promise<RegisteredClient | null> {
    const res = await this.rpc<{ client: RegisteredClient | null }>(
      "/clients/get",
      { clientId },
    );
    return res.client;
  }

  async putTx(tx: PendingAuthTx): Promise<void> {
    await this.rpc("/tx/put", { tx });
  }

  async getTx(txId: string): Promise<PendingAuthTx | null> {
    const res = await this.rpc<{ tx: PendingAuthTx | null }>("/tx/get", {
      txId,
    });
    return res.tx;
  }

  async deleteTx(txId: string): Promise<void> {
    await this.rpc("/tx/delete", { txId });
  }

  async updateTxInterval(txId: string, interval: number): Promise<void> {
    await this.rpc("/tx/update-interval", { txId, interval });
  }

  async putAuthCode(
    codeHash: string,
    record: StoredAuthCode,
    deleteTxId?: string,
  ): Promise<void> {
    await this.rpc("/codes/put", { codeHash, record, deleteTxId });
  }

  async consumeAuthCode(codeHash: string): Promise<StoredAuthCode | null> {
    const res = await this.rpc<{ record: StoredAuthCode | null }>(
      "/codes/consume",
      { codeHash },
    );
    return res.record;
  }

  async issueTokenPair(params: {
    sessionId: string;
    accessTokenHash: string;
    refreshTokenHash: string;
    accessRecord: StoredAccessToken;
    refreshRecord: StoredRefreshToken;
  }): Promise<void> {
    await this.rpc("/tokens/issue", params);
  }

  async getAccessToken(
    accessTokenHash: string,
  ): Promise<StoredAccessToken | null> {
    const res = await this.rpc<{ record: StoredAccessToken | null }>(
      "/tokens/get-access",
      { accessTokenHash },
    );
    return res.record;
  }

  async rotateRefreshToken(params: {
    oldRefreshHash: string;
    newAccessHash: string;
    newRefreshHash: string;
    accessTtlMs: number;
    refreshTtlMs: number;
    clientId?: string;
  }): Promise<{ ok: boolean; scope?: string; clientId?: string; error?: string }> {
    return this.rpc("/tokens/rotate", params);
  }

  async revokeToken(tokenHash: string): Promise<{
    found: boolean;
    encryptedPayload?: EncryptedPayload;
  }> {
    return this.rpc("/tokens/revoke", { tokenHash });
  }
}
