import { randomHex } from "./crypto.js";
import { SERVER_VERSION, SERVICE_NAME, type ResolvedConfig } from "./env.js";
import type { CredentialPayload } from "./oauth-store.js";

export interface WhagonsFunctionInfo {
  path: string;
  kind: string;
  runtimeKind?: string;
  description?: string;
  module?: string;
  confirmation?: string;
  tags?: string[];
  args?: unknown;
  returns?: unknown;
}

export interface WhagonsIdentity {
  tenantId: string;
  userId: string;
  name?: string;
  email?: string;
  scopes?: string[];
  keyId?: string;
  keyName?: string;
  keyHint?: string;
  expiresAt?: unknown;
  accountId?: string;
  permissions?: string[];
}

export class WhagonsApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(message: string, status: number, code = "api_error") {
    super(message);
    this.name = "WhagonsApiError";
    this.status = status;
    this.code = code;
  }
}

interface RefKindSpec {
  name: string;
  endpoint: string;
  idField: string;
  labels: string[];
}

const REF_KINDS: Record<string, RefKindSpec> = {
  workspace: { name: "workspace", endpoint: "workspaces", idField: "_id", labels: ["name"] },
  category: { name: "category", endpoint: "categories", idField: "_id", labels: ["name"] },
  status: { name: "status", endpoint: "statuses", idField: "_id", labels: ["name", "action"] },
  priority: { name: "priority", endpoint: "priorities", idField: "_id", labels: ["name"] },
  team: { name: "team", endpoint: "teams", idField: "_id", labels: ["name", "slug"] },
  spot: { name: "spot", endpoint: "spots", idField: "_id", labels: ["name"] },
  template: { name: "template", endpoint: "templates", idField: "_id", labels: ["name"] },
  tag: { name: "tag", endpoint: "tags", idField: "_id", labels: ["name"] },
  user: { name: "user", endpoint: "users", idField: "id", labels: ["name", "email", "apodo"] },
};

const ID_LOOKALIKE_RE = /^[A-Za-z0-9_-]{16,}$/;
const NUMERIC_TASK_REF_RE = /^#?\d+$/;

export function foldText(value: string): string {
  return value
    .trim()
    .toLowerCase()
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/\s+/g, " ");
}

export function asString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return "";
}

export function normalizeFunctionKind(kind: string): string {
  const lower = kind.trim().toLowerCase();
  if (lower === "reducer" || lower === "mutation" || lower === "write") {
    return "mutation";
  }
  if (lower === "query" || lower === "read") {
    return "query";
  }
  if (lower === "action") {
    return "action";
  }
  return lower;
}

export function parseWhen(raw: string, now = new Date()): number {
  const value = raw.trim();
  if (!value) {
    throw new Error("Date value cannot be empty");
  }
  const lower = value.toLowerCase();

  const endOfDayUtc = (d: Date): number =>
    Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), 23, 59, 0, 0);

  if (lower === "today" || lower === "hoy") {
    return endOfDayUtc(now);
  }
  if (lower === "tomorrow" || lower === "mañana" || lower === "manana") {
    const next = new Date(now.getTime() + 24 * 60 * 60 * 1000);
    return endOfDayUtc(next);
  }

  const relMatch = /^\+(\d+)([dwhm])$/.exec(lower);
  if (relMatch) {
    const amount = Number(relMatch[1]);
    const unit = relMatch[2];
    const mult =
      unit === "d"
        ? 86400_000
        : unit === "w"
          ? 7 * 86400_000
          : unit === "h"
            ? 3600_000
            : 60_000;
    return now.getTime() + amount * mult;
  }

  if (/^\d{12,}$/.test(value)) {
    return Number(value);
  }

  const dateOnly = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (dateOnly) {
    return Date.UTC(
      Number(dateOnly[1]),
      Number(dateOnly[2]) - 1,
      Number(dateOnly[3]),
      23,
      59,
      0,
      0,
    );
  }

  const normalized = value.includes(" ") ? value.replace(" ", "T") : value;
  const parsed = Date.parse(normalized);
  if (Number.isFinite(parsed)) {
    return parsed;
  }

  throw new Error(
    `Cannot parse date "${value}". Use YYYY-MM-DD, ISO-8601, "today", "tomorrow", or "+3d".`,
  );
}

function sanitizeHeaderValue(value: string): string {
  return value.replace(/[\r\n\x00-\x1f\x7f]/g, "").trim().slice(0, 120);
}

export class WhagonsClient {
  private readonly config: ResolvedConfig;
  private readonly creds: CredentialPayload;
  private readonly agentName: string;
  private readonly refCache = new Map<string, Record<string, unknown>[]>();
  private cachedMeId: string | null = null;

  constructor(
    config: ResolvedConfig,
    creds: CredentialPayload,
    agentName?: string,
  ) {
    this.config = config;
    this.creds = creds;
    this.agentName = sanitizeHeaderValue(agentName || creds.clientName || "MCP Client");
  }

  get agent(): string {
    return this.agentName;
  }

  get credentials(): CredentialPayload {
    return this.creds;
  }

  private buildHeaders(method: string, hasBody: boolean): Record<string, string> {
    const headers: Record<string, string> = {
      Accept: "application/json",
      Authorization: `Bearer ${this.creds.apiKey}`,
      "X-Gonvex-Tenant-Id": this.creds.tenantId,
      "X-Whagons-Client": `${SERVICE_NAME}/${SERVER_VERSION}`,
      "X-Whagons-Agent": this.agentName,
    };
    if (this.creds.projectId) {
      headers["X-Gonvex-Project-Id"] = this.creds.projectId;
    }
    if (hasBody) {
      headers["Content-Type"] = "application/json";
    }
    if (method !== "GET" && method !== "HEAD") {
      headers["Idempotency-Key"] = randomHex(16);
    }
    return headers;
  }

  async requestRaw(
    method: string,
    path: string,
    query?: Record<string, string | undefined>,
    body?: unknown,
  ): Promise<{ data: unknown; headers: Headers }> {
    const url = new URL(
      `${this.config.apiUrl}${path.startsWith("/") ? path : `/${path}`}`,
    );
    if (query) {
      for (const [k, v] of Object.entries(query)) {
        if (v !== undefined && v !== "") {
          url.searchParams.set(k, v);
        }
      }
    }

    const hasBody = body !== undefined;
    const response = await fetch(url.toString(), {
      method,
      headers: this.buildHeaders(method, hasBody),
      body: hasBody ? JSON.stringify(body) : undefined,
    });

    const text = await response.text();
    let parsed: unknown = null;
    if (text.trim()) {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
    }

    if (!response.ok) {
      const errRecord =
        parsed && typeof parsed === "object"
          ? (parsed as Record<string, unknown>)
          : null;
      const nestedErr =
        errRecord?.error && typeof errRecord.error === "object"
          ? (errRecord.error as Record<string, unknown>)
          : null;
      const code =
        asString(nestedErr?.code) ||
        asString(errRecord?.code) ||
        `http_${response.status}`;
      const message =
        asString(nestedErr?.message) ||
        asString(errRecord?.message) ||
        (typeof parsed === "string" && parsed.trim()) ||
        `Whagons API request failed with HTTP ${response.status}`;
      throw new WhagonsApiError(message, response.status, code);
    }

    return { data: parsed, headers: response.headers };
  }

  async paginate(
    path: string,
    query: Record<string, string | undefined> = {},
    maxPages = 10,
  ): Promise<Record<string, unknown>[]> {
    const all: Record<string, unknown>[] = [];
    let cursor: string | undefined;

    for (let page = 0; page < maxPages; page++) {
      const { data, headers } = await this.requestRaw("GET", path, {
        ...query,
        cursor,
      });
      if (Array.isArray(data)) {
        for (const row of data) {
          if (row && typeof row === "object") {
            all.push(row as Record<string, unknown>);
          }
        }
      }
      const nextCursor = headers.get("x-next-cursor");
      if (!nextCursor || nextCursor === cursor) {
        break;
      }
      cursor = nextCursor;
    }
    return all;
  }

  async identity(): Promise<WhagonsIdentity> {
    const { data } = await this.requestRaw("GET", "/api/v1/me/tenants");
    if (Array.isArray(data) && data.length > 0 && typeof data[0] === "object") {
      return data[0] as WhagonsIdentity;
    }
    if (data && typeof data === "object" && "tenantId" in data) {
      return data as WhagonsIdentity;
    }
    throw new WhagonsApiError(
      "Whagons API returned no identity for this session",
      401,
      "no_identity",
    );
  }

  async meId(): Promise<string> {
    if (this.cachedMeId) return this.cachedMeId;
    if (this.creds.user?.id) {
      this.cachedMeId = this.creds.user.id;
      return this.cachedMeId;
    }
    const id = await this.identity();
    this.cachedMeId = id.userId;
    return this.cachedMeId;
  }

  private async refRows(
    spec: RefKindSpec,
    scope?: Record<string, string>,
  ): Promise<Record<string, unknown>[]> {
    const query: Record<string, string> = { limit: "500", ...(scope ?? {}) };
    const key = `${spec.endpoint}?${new URLSearchParams(query).toString()}`;
    const cached = this.refCache.get(key);
    if (cached) return cached;
    const rows = await this.paginate(`/api/v1/${spec.endpoint}`, query);
    this.refCache.set(key, rows);
    return rows;
  }

  async resolveRef(
    kindName: keyof typeof REF_KINDS,
    value: string,
    scope?: Record<string, string>,
  ): Promise<string> {
    const trimmed = value.trim();
    if (!trimmed) return "";

    if (
      kindName === "user" &&
      (trimmed.toLowerCase() === "me" || trimmed.toLowerCase() === "@me")
    ) {
      return this.meId();
    }

    const spec = REF_KINDS[kindName]!;
    const rows = await this.refRows(spec, scope);

    // Exact ID match
    for (const row of rows) {
      if (asString(row[spec.idField]) === trimmed) {
        return trimmed;
      }
    }

    const needle = foldText(trimmed);
    const exact: Record<string, unknown>[] = [];
    const partial: Record<string, unknown>[] = [];

    for (const row of rows) {
      let matchedExact = false;
      for (const label of spec.labels) {
        const candidate = foldText(asString(row[label]));
        if (!candidate) continue;
        if (candidate === needle) {
          exact.push(row);
          matchedExact = true;
          break;
        }
      }
      if (matchedExact) continue;
      for (const label of spec.labels) {
        const candidate = foldText(asString(row[label]));
        if (candidate && candidate.includes(needle)) {
          partial.push(row);
          break;
        }
      }
    }

    const picks = exact.length > 0 ? exact : partial;
    if (picks.length === 1) {
      return asString(picks[0]![spec.idField]);
    }
    if (picks.length === 0) {
      if (ID_LOOKALIKE_RE.test(trimmed)) {
        return trimmed;
      }
      throw new Error(
        `No ${spec.name} matches "${trimmed}". Call list_reference_data with kind="${spec.endpoint}" to see available values.`,
      );
    }

    const preview = picks
      .slice(0, 8)
      .map((r) => `${asString(r[spec.labels[0]!])} (${asString(r[spec.idField])})`)
      .join(", ");
    throw new Error(
      `"${trimmed}" matches ${picks.length} ${spec.name} entries: ${preview}. Pass the ID instead.`,
    );
  }

  async resolveManyRefs(
    kindName: keyof typeof REF_KINDS,
    values: string[],
    scope?: Record<string, string>,
  ): Promise<string[]> {
    const out: string[] = [];
    for (const entry of values) {
      for (const part of entry.split(",")) {
        const clean = part.trim();
        if (!clean) continue;
        out.push(await this.resolveRef(kindName, clean, scope));
      }
    }
    return out;
  }

  async getTask(ref: string): Promise<Record<string, unknown>> {
    const trimmed = ref.trim();
    if (!trimmed) {
      throw new Error("task is required");
    }
    const query = NUMERIC_TASK_REF_RE.test(trimmed)
      ? { id: trimmed.replace(/^#/, "") }
      : { taskId: trimmed };

    const { data } = await this.requestRaw("GET", "/api/v1/tasks", query);
    let task: Record<string, unknown> | null = null;
    if (Array.isArray(data) && data.length > 0 && typeof data[0] === "object") {
      task = data[0] as Record<string, unknown>;
    } else if (data && typeof data === "object" && !Array.isArray(data)) {
      task = data as Record<string, unknown>;
    }
    if (!task || !asString(task._id)) {
      throw new Error(`Task "${trimmed}" not found`);
    }
    return task;
  }

  async resolveTaskId(ref: string): Promise<{ taskId: string; task?: Record<string, unknown> }> {
    const trimmed = ref.trim();
    if (!trimmed) {
      throw new Error("task is required");
    }
    if (!NUMERIC_TASK_REF_RE.test(trimmed)) {
      return { taskId: trimmed };
    }
    const task = await this.getTask(trimmed);
    return { taskId: asString(task._id), task };
  }

  async listFunctions(params: {
    search?: string;
    kind?: string;
    includeSchema?: boolean;
  }): Promise<WhagonsFunctionInfo[]> {
    const query: Record<string, string | undefined> = {};
    if (params.search) query.q = params.search;
    if (params.kind) query.kind = normalizeFunctionKind(params.kind);
    if (params.includeSchema) query.include = "schema";

    const { data } = await this.requestRaw("GET", "/api/v1/functions", query);
    let list: WhagonsFunctionInfo[] = [];
    if (Array.isArray(data)) {
      list = data as WhagonsFunctionInfo[];
    } else if (
      data &&
      typeof data === "object" &&
      Array.isArray((data as Record<string, unknown>).functions)
    ) {
      list = (data as Record<string, unknown>).functions as WhagonsFunctionInfo[];
    }

    const wantKind = params.kind ? normalizeFunctionKind(params.kind) : "";
    const terms = (params.search ?? "")
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);

    return list
      .map((fn) => ({ ...fn, kind: normalizeFunctionKind(fn.kind ?? "") }))
      .filter((fn) => {
        if (wantKind && fn.kind !== wantKind) return false;
        if (terms.length > 0) {
          const hay = [
            fn.path,
            fn.description ?? "",
            fn.module ?? "",
            ...(fn.tags ?? []),
          ]
            .join(" ")
            .toLowerCase();
          return terms.every((t) => hay.includes(t));
        }
        return true;
      })
      .sort((a, b) => a.path.localeCompare(b.path));
  }

  async describeFunction(path: string): Promise<WhagonsFunctionInfo> {
    const clean = path.trim();
    if (!clean) throw new Error("path is required");
    try {
      const { data } = await this.requestRaw(
        "GET",
        `/api/v1/functions/${encodeURIComponent(clean)}`,
      );
      if (data && typeof data === "object") {
        const fn = data as WhagonsFunctionInfo;
        return { ...fn, kind: normalizeFunctionKind(fn.kind ?? "") };
      }
    } catch (err) {
      if (
        !(err instanceof WhagonsApiError) ||
        (err.status !== 404 && err.status !== 405)
      ) {
        throw err;
      }
    }
    const all = await this.listFunctions({ includeSchema: true });
    const match = all.find((fn) => fn.path === clean);
    if (!match) {
      throw new Error(
        `Function "${clean}" is not available to this user. Use search_functions to find callable paths.`,
      );
    }
    return match;
  }

  async callFunction(
    path: string,
    args: Record<string, unknown> = {},
  ): Promise<unknown> {
    const { data } = await this.requestRaw("POST", "/api/v1/functions", undefined, {
      path: path.trim(),
      args,
    });
    if (data && typeof data === "object" && "value" in data) {
      return (data as Record<string, unknown>).value ?? null;
    }
    return data ?? null;
  }

  async searchDocs(query: string, limit = 10): Promise<unknown[]> {
    const trimmed = query.trim();
    if (!trimmed) throw new Error("query is required");
    const cap = Math.max(1, Math.min(50, limit));
    const endpoint = `${this.config.docsUrl}/api/search?query=${encodeURIComponent(trimmed)}`;
    const resp = await fetch(endpoint, {
      headers: {
        Accept: "application/json",
        "User-Agent": `${SERVICE_NAME}/${SERVER_VERSION}`,
      },
    });
    if (!resp.ok) {
      throw new Error(`Whagons docs search returned HTTP ${resp.status}`);
    }
    const raw = (await resp.json()) as Record<string, unknown>[];
    if (!Array.isArray(raw)) {
      return [];
    }

    const pages = new Map<
      string,
      { title: string; path: string; url: string; snippets: string[] }
    >();
    const order: string[] = [];

    for (const item of raw) {
      const link = asString(item.url);
      if (!link) continue;
      const page = link.split("#")[0] ?? link;
      let entry = pages.get(page);
      if (!entry) {
        if (order.length >= cap) continue;
        const cleanPath = page.replace(/^\/docs\//, "").replace(/^\/+/, "");
        entry = {
          title: "",
          path: cleanPath,
          url: `${this.config.docsUrl}${page.startsWith("/") ? page : `/${page}`}`,
          snippets: [],
        };
        pages.set(page, entry);
        order.push(page);
      }
      const content = asString(item.content)
        .replace(/<\/?mark>/g, "")
        .replace(/\*\*|`/g, "")
        .replace(/\s+/g, " ")
        .trim();
      if (asString(item.type) === "page") {
        entry.title = content;
      } else if (
        content &&
        entry.snippets.length < 3 &&
        !entry.snippets.some((s) => s.toLowerCase() === content.toLowerCase()) &&
        content.toLowerCase() !== entry.title.toLowerCase()
      ) {
        entry.snippets.push(content);
      }
    }

    return order.map((page) => {
      const e = pages.get(page)!;
      if (!e.title) e.title = e.path;
      return e;
    });
  }

  async readDoc(rawPath: string): Promise<{ path: string; url: string; markdown: string }> {
    let cleaned = rawPath.trim();
    if (cleaned.startsWith(this.config.docsUrl)) {
      cleaned = cleaned.slice(this.config.docsUrl.length);
    }
    cleaned = cleaned.split("#")[0] ?? cleaned;
    cleaned = cleaned.split("?")[0] ?? cleaned;
    cleaned = cleaned.replace(/^\/docs\/?/, "").replace(/^\/+|\/+$/g, "");

    if (cleaned.includes("..") || cleaned.includes("\\")) {
      throw new Error("Invalid documentation path");
    }

    const endpoint = cleaned
      ? `${this.config.docsUrl}/llms.mdx/docs/${cleaned}/content.md`
      : `${this.config.docsUrl}/llms.txt`;

    const resp = await fetch(endpoint, {
      headers: {
        Accept: "text/markdown, text/plain;q=0.9, */*;q=0.8",
        "User-Agent": `${SERVICE_NAME}/${SERVER_VERSION}`,
      },
    });
    if (resp.status === 404) {
      throw new Error(
        `No documentation page found at "${cleaned}". Use search_docs to find valid paths.`,
      );
    }
    if (!resp.ok) {
      throw new Error(`Whagons docs returned HTTP ${resp.status}`);
    }
    const markdown = await resp.text();
    return {
      path: cleaned,
      url: cleaned ? `${this.config.docsUrl}/docs/${cleaned}` : this.config.docsUrl,
      markdown,
    };
  }
}
