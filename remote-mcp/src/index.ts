import {
  CORS_HEADERS,
  jsonResponse,
  resolveConfig,
  SERVICE_NAME,
  type Env,
} from "./env.js";
import { handleMcpRequest } from "./mcp.js";
import {
  handleAuthorizationServerMetadata,
  handleAuthorize,
  handleAuthorizeStatus,
  handleProtectedResourceMetadata,
  handleRegister,
  handleRevoke,
  handleToken,
} from "./oauth.js";
import { McpOAuthStore } from "./oauth-store.js";

export { McpOAuthStore };

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    if (request.method === "OPTIONS") {
      return new Response(null, {
        status: 204,
        headers: CORS_HEADERS,
      });
    }

    const config = resolveConfig(env);
    const url = new URL(request.url);
    const path = url.pathname;

    if (path === "/healthz" && request.method === "GET") {
      return jsonResponse({
        ok: true,
        service: SERVICE_NAME,
        environment: config.environment,
        apiUrl: config.apiUrl,
      });
    }

    if (
      (path === "/.well-known/oauth-protected-resource" ||
        path === "/.well-known/oauth-protected-resource/mcp") &&
      request.method === "GET"
    ) {
      return handleProtectedResourceMetadata(config);
    }

    if (
      path === "/.well-known/oauth-authorization-server" &&
      request.method === "GET"
    ) {
      return handleAuthorizationServerMetadata(config);
    }

    if (path === "/oauth/register") {
      return handleRegister(request, env);
    }

    if (path === "/oauth/authorize") {
      return handleAuthorize(request, env, config);
    }

    if (path === "/oauth/authorize/status") {
      return handleAuthorizeStatus(request, env, config);
    }

    if (path === "/oauth/token") {
      return handleToken(request, env);
    }

    if (path === "/oauth/revoke") {
      return handleRevoke(request, env, config);
    }

    if (path === "/mcp") {
      return handleMcpRequest(request, env, config);
    }

    return jsonResponse(
      {
        error: "not_found",
        message: `Route ${request.method} ${path} not found`,
      },
      404,
    );
  },
};
