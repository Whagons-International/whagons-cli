import { randomHex } from "./crypto.js";
import {
  CORS_HEADERS,
  jsonResponse,
  SERVER_VERSION,
  type Env,
  type ResolvedConfig,
} from "./env.js";
import {
  authenticateBearer,
  unauthorizedMcpResponse,
  type AuthenticatedContext,
} from "./oauth.js";
import { findSkill, SKILLS, VERTICAL_GUIDE } from "./skills.js";
import { executeTool, TOOL_DEFINITIONS } from "./tools.js";
import { WhagonsClient } from "./whagons-client.js";

export const SUPPORTED_PROTOCOL_VERSIONS = [
  "2025-06-18",
  "2025-03-26",
  "2024-11-05",
] as const;

const MCP_INSTRUCTIONS =
  "Whagons tools act as the authenticated Whagons staging user, with that user's permissions; every change is recorded as this AI client on behalf of the user. Prefer search_tasks/get_task/create_task/update_task/comment_on_task for tasks. For anything else, use search_functions, then describe_function, then call_function. Ask the user before destructive actions and pass confirm=true only after they agree.";

const MAX_TOOL_OUTPUT_CHARS = 100_000;

interface JsonRpcRequest {
  jsonrpc?: string;
  id?: string | number | null;
  method?: string;
  params?: Record<string, unknown>;
}

interface JsonRpcResponse {
  jsonrpc: "2.0";
  id: string | number | null;
  result?: unknown;
  error?: { code: number; message: string };
}

function rpcOk(id: string | number | null, result: unknown): JsonRpcResponse {
  return { jsonrpc: "2.0", id, result };
}

function rpcErr(
  id: string | number | null,
  code: number,
  message: string,
): JsonRpcResponse {
  return { jsonrpc: "2.0", id, error: { code, message } };
}

function formatToolOutput(data: unknown): string {
  const raw =
    typeof data === "string" ? data : JSON.stringify(data, null, 2);
  if (raw.length <= MAX_TOOL_OUTPUT_CHARS) {
    return raw;
  }
  return (
    raw.slice(0, MAX_TOOL_OUTPUT_CHARS) +
    "\n… (truncated; narrow the query or use a smaller limit)"
  );
}

const KNOWN_TOOL_NAMES = new Set(TOOL_DEFINITIONS.map((t) => t.name));

async function handleRpcMessage(
  msg: JsonRpcRequest,
  auth: AuthenticatedContext,
  config: ResolvedConfig,
): Promise<JsonRpcResponse | null> {
  if (!msg || typeof msg !== "object" || Array.isArray(msg)) {
    return rpcErr(null, -32600, "Invalid Request");
  }

  const hasId = "id" in msg && msg.id !== undefined && msg.id !== null;
  const id = hasId ? (msg.id as string | number) : null;
  const method = typeof msg.method === "string" ? msg.method : "";
  const params =
    msg.params && typeof msg.params === "object" && !Array.isArray(msg.params)
      ? msg.params
      : {};

  // Notifications have no id and receive no JSON-RPC response body.
  if (!hasId) {
    if (
      method === "notifications/initialized" ||
      method === "notifications/cancelled"
    ) {
      return null;
    }
    return null;
  }

  switch (method) {
    case "initialize": {
      const requestedVersion =
        typeof params.protocolVersion === "string"
          ? params.protocolVersion
          : "";
      const negotiatedVersion = (
        SUPPORTED_PROTOCOL_VERSIONS as readonly string[]
      ).includes(requestedVersion)
        ? requestedVersion
        : SUPPORTED_PROTOCOL_VERSIONS[0];

      return rpcOk(id, {
        protocolVersion: negotiatedVersion,
        capabilities: {
          tools: { listChanged: false },
          resources: { listChanged: false },
          prompts: { listChanged: false },
        },
        serverInfo: {
          name: "whagons",
          title: "Whagons",
          version: SERVER_VERSION,
        },
        instructions: MCP_INSTRUCTIONS,
      });
    }

    case "ping": {
      return rpcOk(id, {});
    }

    case "tools/list": {
      return rpcOk(id, { tools: TOOL_DEFINITIONS });
    }

    case "tools/call": {
      const toolName = typeof params.name === "string" ? params.name : "";
      if (!toolName || !KNOWN_TOOL_NAMES.has(toolName)) {
        return rpcErr(id, -32602, `Unknown tool '${toolName}'`);
      }
      const toolArgs =
        params.arguments &&
        typeof params.arguments === "object" &&
        !Array.isArray(params.arguments)
          ? (params.arguments as Record<string, unknown>)
          : {};

      const client = new WhagonsClient(config, auth.credentials);
      try {
        const result = await executeTool(client, toolName, toolArgs);
        return rpcOk(id, {
          content: [{ type: "text", text: formatToolOutput(result) }],
          isError: false,
        });
      } catch (err) {
        const message =
          err instanceof Error ? err.message : "Tool execution failed";
        return rpcOk(id, {
          content: [{ type: "text", text: message }],
          isError: true,
        });
      }
    }

    case "resources/list": {
      const resources = [
        {
          uri: "whagons://guide",
          name: "Whagons Agent & Vertical Quickstart",
          description:
            "Quickstart guide for tasks, function catalog, live vertical permissions, and engineering skills.",
          mimeType: "text/markdown",
        },
        ...SKILLS.map((skill) => ({
          uri: skill.uri,
          name: skill.title,
          description: skill.summary,
          mimeType: "text/markdown",
        })),
      ];
      return rpcOk(id, { resources });
    }

    case "resources/read": {
      const uri = typeof params.uri === "string" ? params.uri : "";
      if (uri === "whagons://guide") {
        return rpcOk(id, {
          contents: [
            {
              uri,
              mimeType: "text/markdown",
              text: VERTICAL_GUIDE,
            },
          ],
        });
      }
      const skill = findSkill(uri);
      if (skill) {
        return rpcOk(id, {
          contents: [
            {
              uri: skill.uri,
              mimeType: "text/markdown",
              text: skill.content,
            },
          ],
        });
      }
      return rpcErr(id, -32602, `Unknown resource URI '${uri}'`);
    }

    case "prompts/list": {
      const prompts = SKILLS.map((skill) => ({
        name: `whagons-${skill.name}`,
        description: skill.summary,
        arguments: [],
      }));
      return rpcOk(id, { prompts });
    }

    case "prompts/get": {
      const promptName = typeof params.name === "string" ? params.name : "";
      const skillKey = promptName.startsWith("whagons-")
        ? promptName.slice("whagons-".length)
        : promptName;
      const skill = findSkill(skillKey);
      if (!skill) {
        return rpcErr(id, -32602, `Unknown prompt '${promptName}'`);
      }
      return rpcOk(id, {
        description: skill.summary,
        messages: [
          {
            role: "user",
            content: {
              type: "text",
              text: skill.content,
            },
          },
        ],
      });
    }

    default:
      return rpcErr(id, -32601, `Method not found: ${method}`);
  }
}

export async function handleMcpRequest(
  request: Request,
  env: Env,
  config: ResolvedConfig,
): Promise<Response> {
  const auth = await authenticateBearer(request, env);
  if (!auth) {
    return unauthorizedMcpResponse(config);
  }

  if (request.method === "GET") {
    return new Response(null, {
      status: 405,
      headers: {
        ...CORS_HEADERS,
        Allow: "POST, DELETE, OPTIONS",
      },
    });
  }

  if (request.method === "DELETE") {
    return new Response(null, {
      status: 204,
      headers: CORS_HEADERS,
    });
  }

  if (request.method !== "POST") {
    return new Response(null, {
      status: 405,
      headers: {
        ...CORS_HEADERS,
        Allow: "POST, DELETE, OPTIONS",
      },
    });
  }

  let body: unknown;
  try {
    body = await request.json();
  } catch {
    return jsonResponse(rpcErr(null, -32700, "Parse error: invalid JSON"), 400);
  }

  const incomingSessionId = request.headers.get("mcp-session-id");
  let sessionId = incomingSessionId || undefined;

  if (Array.isArray(body)) {
    if (body.length === 0) {
      return jsonResponse(rpcErr(null, -32600, "Empty batch request"), 400);
    }
    const responses: JsonRpcResponse[] = [];
    for (const item of body) {
      if (
        item &&
        typeof item === "object" &&
        (item as JsonRpcRequest).method === "initialize" &&
        !sessionId
      ) {
        sessionId = `mcp_${randomHex(16)}`;
      }
      const res = await handleRpcMessage(item as JsonRpcRequest, auth, config);
      if (res) responses.push(res);
    }
    const extraHeaders: Record<string, string> = { "Cache-Control": "no-store" };
    if (sessionId) extraHeaders["Mcp-Session-Id"] = sessionId;
    if (responses.length === 0) {
      return new Response(null, {
        status: 202,
        headers: { ...CORS_HEADERS, ...extraHeaders },
      });
    }
    return jsonResponse(responses, 200, extraHeaders);
  }

  const msg = body as JsonRpcRequest;
  if (msg?.method === "initialize" && !sessionId) {
    sessionId = `mcp_${randomHex(16)}`;
  }

  const response = await handleRpcMessage(msg, auth, config);
  const extraHeaders: Record<string, string> = { "Cache-Control": "no-store" };
  if (sessionId) {
    extraHeaders["Mcp-Session-Id"] = sessionId;
  }

  if (!response) {
    return new Response(null, {
      status: 202,
      headers: { ...CORS_HEADERS, ...extraHeaders },
    });
  }

  return jsonResponse(response, 200, extraHeaders);
}
