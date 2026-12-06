export interface Env {
  OAUTH_STORE: DurableObjectNamespace;
  TOKEN_ENCRYPTION_KEY: string;
  WHAGONS_API_URL?: string;
  WHAGONS_APP_URL?: string;
  WHAGONS_DOCS_URL?: string;
  MCP_ORIGIN?: string;
}

export interface ResolvedConfig {
  apiUrl: string;
  appUrl: string;
  docsUrl: string;
  mcpOrigin: string;
  environment: "staging";
}

export const SERVICE_NAME = "whagons-remote-mcp";
export const SERVER_VERSION = "1.0.0";

export const DEFAULT_API_URL = "https://api.staging.whagons.com";
export const DEFAULT_APP_URL = "https://staging.whagons.com";
export const DEFAULT_DOCS_URL = "https://docs.staging.whagons.com";
export const DEFAULT_MCP_ORIGIN = "https://mcp.whagons.com";

export const SUPPORTED_SCOPES = ["whagons:read", "whagons:write"] as const;
export const DEFAULT_SCOPE = "whagons:read whagons:write";

function stripTrailingSlash(url: string): string {
  return url.trim().replace(/\/+$/, "");
}

export function resolveConfig(env: Env): ResolvedConfig {
  return {
    apiUrl: stripTrailingSlash(env.WHAGONS_API_URL || DEFAULT_API_URL),
    appUrl: stripTrailingSlash(env.WHAGONS_APP_URL || DEFAULT_APP_URL),
    docsUrl: stripTrailingSlash(env.WHAGONS_DOCS_URL || DEFAULT_DOCS_URL),
    mcpOrigin: stripTrailingSlash(env.MCP_ORIGIN || DEFAULT_MCP_ORIGIN),
    environment: "staging",
  };
}

export const CORS_HEADERS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, DELETE, OPTIONS",
  "Access-Control-Allow-Headers":
    "Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version",
  "Access-Control-Expose-Headers": "Mcp-Session-Id, WWW-Authenticate",
  "Access-Control-Max-Age": "86400",
};

export function withCors(response: Response): Response {
  const headers = new Headers(response.headers);
  for (const [k, v] of Object.entries(CORS_HEADERS)) {
    headers.set(k, v);
  }
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

export function jsonResponse(
  body: unknown,
  status = 200,
  extraHeaders?: Record<string, string>,
): Response {
  const headers: Record<string, string> = {
    "Content-Type": "application/json; charset=utf-8",
    ...CORS_HEADERS,
    ...extraHeaders,
  };
  return new Response(JSON.stringify(body), { status, headers });
}
