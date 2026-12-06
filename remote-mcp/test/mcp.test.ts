import { afterEach, describe, expect, it, vi } from "vitest";
import worker from "../src/index.js";
import { completeOAuthFlow, createTestHarness } from "./helpers.js";

async function mcpRpc(
  env: ReturnType<typeof createTestHarness>["env"],
  accessToken: string,
  payload: unknown,
  extraHeaders?: Record<string, string>,
): Promise<Response> {
  return worker.fetch(
    new Request("https://mcp.whagons.com/mcp", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${accessToken}`,
        "Content-Type": "application/json",
        ...extraHeaders,
      },
      body: JSON.stringify(payload),
    }),
    env,
  );
}

describe("MCP Streamable HTTP Protocol, Auth Guard, Tools, Resources & Prompts", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("returns 401 with RFC 9728 WWW-Authenticate header when unauthenticated", async () => {
    const { env } = createTestHarness();
    const res = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize" }),
      }),
      env,
    );
    expect(res.status).toBe(401);
    expect(res.headers.get("www-authenticate")).toBe(
      'Bearer realm="Whagons MCP", resource_metadata="https://mcp.whagons.com/.well-known/oauth-protected-resource"',
    );
    expect(res.headers.get("access-control-allow-origin")).toBe("*");
  });

  it("handles CORS preflight, GET 405, DELETE 204, initialize versions, notifications, resources, and prompts", async () => {
    const { env } = createTestHarness();
    const { accessToken } = await completeOAuthFlow(env);

    // CORS preflight
    const optRes = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", { method: "OPTIONS" }),
      env,
    );
    expect(optRes.status).toBe(204);
    expect(optRes.headers.get("access-control-allow-origin")).toBe("*");
    expect(optRes.headers.get("access-control-expose-headers")).toContain(
      "Mcp-Session-Id",
    );

    // GET /mcp authenticated -> 405 Method Not Allowed
    const getRes = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "GET",
        headers: { Authorization: `Bearer ${accessToken}` },
      }),
      env,
    );
    expect(getRes.status).toBe(405);

    // DELETE /mcp authenticated -> 204 No Content
    const delRes = await worker.fetch(
      new Request("https://mcp.whagons.com/mcp", {
        method: "DELETE",
        headers: { Authorization: `Bearer ${accessToken}` },
      }),
      env,
    );
    expect(delRes.status).toBe(204);

    // Protocol version negotiation
    for (const ver of ["2025-06-18", "2025-03-26", "2024-11-05"]) {
      const initRes = await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: `init-${ver}`,
        method: "initialize",
        params: {
          protocolVersion: ver,
          clientInfo: { name: "TestClient", version: "1.0" },
        },
      });
      expect(initRes.status).toBe(200);
      expect(initRes.headers.get("mcp-session-id")).toMatch(/^mcp_/);
      const body = (await initRes.json()) as {
        result: { protocolVersion: string; serverInfo: { name: string } };
      };
      expect(body.result.protocolVersion).toBe(ver);
      expect(body.result.serverInfo.name).toBe("whagons");
    }

    // notifications/initialized -> 202 Accepted
    const notifRes = await mcpRpc(env, accessToken, {
      jsonrpc: "2.0",
      method: "notifications/initialized",
    });
    expect(notifRes.status).toBe(202);

    // tools/list -> all 23 tools with required annotations
    const listRes = await mcpRpc(env, accessToken, {
      jsonrpc: "2.0",
      id: 2,
      method: "tools/list",
    });
    const listBody = (await listRes.json()) as {
      result: {
        tools: Array<{
          name: string;
          annotations: {
            readOnlyHint: boolean;
            destructiveHint: boolean;
            openWorldHint: boolean;
          };
        }>;
      };
    };
    expect(listBody.result.tools).toHaveLength(23);
    for (const tool of listBody.result.tools) {
      expect(typeof tool.annotations.readOnlyHint).toBe("boolean");
      expect(typeof tool.annotations.destructiveHint).toBe("boolean");
      expect(typeof tool.annotations.openWorldHint).toBe("boolean");
    }

    // resources/list & resources/read
    const resList = (await (
      await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: 3,
        method: "resources/list",
      })
    ).json()) as { result: { resources: Array<{ uri: string }> } };
    const uris = resList.result.resources.map((r) => r.uri);
    expect(uris).toEqual([
      "whagons://guide",
      "whagons://skills/security",
      "whagons://skills/data-oriented",
      "whagons://skills/migrations",
      "whagons://skills/workflow",
    ]);

    const readGuide = (await (
      await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: 4,
        method: "resources/read",
        params: { uri: "whagons://skills/data-oriented" },
      })
    ).json()) as { result: { contents: Array<{ text: string }> } };
    expect(readGuide.result.contents[0]!.text).toContain("N+1");

    // prompts/list & prompts/get
    const promptsList = (await (
      await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: 5,
        method: "prompts/list",
      })
    ).json()) as { result: { prompts: Array<{ name: string }> } };
    expect(promptsList.result.prompts.map((p) => p.name)).toEqual([
      "whagons-security",
      "whagons-data-oriented",
      "whagons-migrations",
      "whagons-workflow",
    ]);

    const promptGet = (await (
      await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: 6,
        method: "prompts/get",
        params: { name: "whagons-security" },
      })
    ).json()) as {
      result: { messages: Array<{ content: { text: string } }> };
    };
    expect(promptGet.result.messages[0]!.content.text).toContain(
      "vertical_set_collection_policies",
    );
  });

  it("executes task, reference, function-catalog (with destructive guard), docs, and vertical tools end-to-end", async () => {
    const { env } = createTestHarness();
    const { accessToken } = await completeOAuthFlow(env, {
      clientName: "Claude Desktop",
      apiKey: "whg_live_mcp_tool_key",
      tenantId: "tenant_staging_1",
      projectId: "proj_staging_1",
    });

    const recordedCalls: Array<{
      method: string;
      url: string;
      headers: Record<string, string>;
      body?: unknown;
    }> = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const headersObj: Record<string, string> = {};
      new Headers(init?.headers).forEach((v, k) => {
        headersObj[k] = v;
      });
      const parsedBody = init?.body ? JSON.parse(String(init.body)) : undefined;
      recordedCalls.push({ method, url, headers: headersObj, body: parsedBody });

      const parsedUrl = new URL(url);
      const pathname = parsedUrl.pathname;

      // Staging API endpoints
      if (parsedUrl.origin === "https://api.staging.whagons.com") {
        if (pathname === "/api/v1/me/tenants") {
          return new Response(
            JSON.stringify([
              {
                tenantId: "tenant_staging_1",
                userId: "member_42",
                name: "Ana López",
                email: "ana@acme.test",
              },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/workspaces") {
          return new Response(
            JSON.stringify([
              { _id: "ws_dev", name: "Desarrollo" },
              { _id: "ws_ops", name: "Operaciones" },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/statuses") {
          return new Response(
            JSON.stringify([
              { _id: "st_rev", name: "En Revisión", action: "review" },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/priorities") {
          return new Response(
            JSON.stringify([{ _id: "pr_high", name: "Alta" }]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/users") {
          return new Response(
            JSON.stringify([
              { id: "member_42", name: "Ana López", email: "ana@acme.test" },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/tasks" && method === "GET") {
          if (parsedUrl.searchParams.get("id") === "3465") {
            return new Response(
              JSON.stringify({
                _id: "task_abc",
                id: 3465,
                name: "Fix AC",
                categoryId: "cat_1",
              }),
              { status: 200 },
            );
          }
          return new Response(
            JSON.stringify([{ _id: "task_abc", id: 3465, name: "Fix AC" }]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/tasks" && method === "POST") {
          return new Response(
            JSON.stringify({ taskId: "task_new", id: 3500 }),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/tasks" && method === "PATCH") {
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        }
        if (pathname === "/api/v1/task-comments" && method === "POST") {
          return new Response(JSON.stringify({ _id: "cmt_1" }), { status: 200 });
        }
        if (pathname === "/api/v1/task-comments" && method === "GET") {
          return new Response(
            JSON.stringify([{ _id: "cmt_1", note: "All clear" }]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/task-assignments" && method === "POST") {
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        }
        if (pathname === "/api/v1/task-logs" && method === "GET") {
          return new Response(
            JSON.stringify([{ action: "updated", userId: "member_42" }]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/functions" && method === "GET") {
          return new Response(
            JSON.stringify([
              {
                path: "tasks.remove",
                kind: "reducer",
                confirmation: "destructive",
                description: "Delete a task permanently",
              },
              {
                path: "workspaces.list",
                kind: "query",
                confirmation: "none",
                description: "List workspaces",
              },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/functions/tasks.remove" && method === "GET") {
          return new Response(
            JSON.stringify({
              path: "tasks.remove",
              kind: "mutation",
              confirmation: "destructive",
            }),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/functions/workspaces.list" && method === "GET") {
          return new Response(
            JSON.stringify({
              path: "workspaces.list",
              kind: "query",
              confirmation: "none",
            }),
            { status: 200 },
          );
        }
        if (pathname === "/api/v1/functions" && method === "POST") {
          const fnBody = parsedBody as { path: string; args: Record<string, unknown> };
          if (fnBody.path === "settings.plugins") {
            return new Response(
              JSON.stringify({
                value: [
                  {
                    _id: "pl_1",
                    slug: "vertical-demo",
                    name: "Demo Vertical",
                    isEnabled: true,
                    settings: {
                      vertical: {
                        collections: { "history-*": { write: "managers" } },
                      },
                    },
                  },
                  { _id: "pl_2", slug: "core-boards", name: "Boards" },
                ],
              }),
              { status: 200 },
            );
          }
          if (fnBody.path === "settings.setVerticalCollectionPolicies") {
            return new Response(
              JSON.stringify({ value: { updated: true } }),
              { status: 200 },
            );
          }
          if (fnBody.path === "verticalRecords.listPlugin") {
            return new Response(
              JSON.stringify({
                value: [
                  { collection: "projects", updatedAt: 1000 },
                  { collection: "projects", updatedAt: 2000 },
                  { collection: "history-2026", updatedAt: 1500 },
                ],
              }),
              { status: 200 },
            );
          }
          if (fnBody.path === "verticalRecords.list") {
            return new Response(
              JSON.stringify({
                value: [
                  { key: "p-2", data: '{"title":"Two"}', updatedAt: 2000 },
                  { key: "p-1", data: '{"title":"One"}', updatedAt: 1000 },
                  { key: "other", data: '{"title":"Other"}', updatedAt: 500 },
                ],
              }),
              { status: 200 },
            );
          }
          if (fnBody.path === "verticalRecords.put") {
            return new Response(
              JSON.stringify({ value: { id: "rec_1", version: 2 } }),
              { status: 200 },
            );
          }
          if (fnBody.path === "verticalRecords.remove") {
            return new Response(JSON.stringify({ value: "rec_1" }), {
              status: 200,
            });
          }
          return new Response(
            JSON.stringify({ value: { ran: fnBody.path, args: fnBody.args } }),
            { status: 200 },
          );
        }
      }

      // Docs proxy
      if (parsedUrl.origin === "https://docs.staging.whagons.com") {
        if (pathname === "/api/search") {
          return new Response(
            JSON.stringify([
              { url: "/docs/external-api/tasks", type: "page", content: "Tasks API" },
              {
                url: "/docs/external-api/tasks#list",
                type: "text",
                content: "Use <mark>GET /api/v1/tasks</mark> to list tasks.",
              },
            ]),
            { status: 200 },
          );
        }
        if (pathname === "/llms.mdx/docs/external-api/tasks/content.md") {
          return new Response("# Tasks API\nManage tasks.", { status: 200 });
        }
      }

      throw new Error(`Unhandled mock fetch: ${method} ${url}`);
    });

    const callTool = async (name: string, args: Record<string, unknown> = {}) => {
      const res = await mcpRpc(env, accessToken, {
        jsonrpc: "2.0",
        id: name,
        method: "tools/call",
        params: { name, arguments: args },
      });
      expect(res.status).toBe(200);
      const body = (await res.json()) as {
        result: { isError: boolean; content: Array<{ text: string }> };
      };
      return body.result;
    };

    // whoami + headers verification
    const who = await callTool("whoami");
    expect(who.isError).toBe(false);
    expect(JSON.parse(who.content[0]!.text)).toMatchObject({
      tenantId: "tenant_staging_1",
      userId: "member_42",
      agent: "Claude Desktop",
      environment: "staging",
    });
    expect(recordedCalls[0]!.headers).toMatchObject({
      authorization: "Bearer whg_live_mcp_tool_key",
      "x-gonvex-tenant-id": "tenant_staging_1",
      "x-gonvex-project-id": "proj_staging_1",
      "x-whagons-agent": "Claude Desktop",
    });

    // search_tasks resolves accent-insensitive names & mine=true
    const tasksRes = await callTool("search_tasks", {
      workspace: "desarrollo",
      status: "en revision",
      priority: "alta",
      assignedTo: "me",
      mine: true,
      limit: 25,
    });
    expect(tasksRes.isError).toBe(false);
    const taskListCall = recordedCalls.find(
      (c) => c.method === "GET" && c.url.includes("/api/v1/tasks?"),
    )!;
    const sp = new URL(taskListCall.url).searchParams;
    expect(sp.get("workspaceId")).toBe("ws_dev");
    expect(sp.get("statusId")).toBe("st_rev");
    expect(sp.get("priorityId")).toBe("pr_high");
    expect(sp.get("assignedTo")).toBe("member_42");
    expect(sp.get("assignedToMe")).toBe("true");
    expect(sp.get("limit")).toBe("25");

    // get_task by board number
    const getRes = await callTool("get_task", { task: "#3465" });
    expect(getRes.isError).toBe(false);
    expect(JSON.parse(getRes.content[0]!.text)._id).toBe("task_abc");

    // create_task, update_task, comment_on_task, list_comments, assign_task, task_history
    const createRes = await callTool("create_task", {
      name: "Inspect lobby",
      workspace: "Operaciones",
      priority: "Alta",
      due: "tomorrow",
      assign: ["me"],
    });
    expect(createRes.isError).toBe(false);

    const updRes = await callTool("update_task", {
      task: "3465",
      status: "en revision",
    });
    expect(updRes.isError).toBe(false);

    const cmtRes = await callTool("comment_on_task", {
      task: "3465",
      text: "Checked on site",
    });
    expect(cmtRes.isError).toBe(false);

    const listCmtRes = await callTool("list_comments", { task: "3465" });
    expect(listCmtRes.isError).toBe(false);
    expect(JSON.parse(listCmtRes.content[0]!.text)).toHaveLength(1);

    const assignRes = await callTool("assign_task", {
      task: "3465",
      users: ["me"],
      remove: true,
    });
    expect(assignRes.isError).toBe(false);
    const assignCall = recordedCalls.find((c) =>
      c.url.includes("/api/v1/task-assignments"),
    )!;
    expect(assignCall.body).toEqual({
      taskId: "task_abc",
      mode: "remove",
      userIds: ["member_42"],
    });

    const histRes = await callTool("task_history", { task: "3465" });
    expect(histRes.isError).toBe(false);

    // list_reference_data
    const refsRes = await callTool("list_reference_data", {
      kind: "workspaces",
      search: "desarr",
    });
    expect(refsRes.isError).toBe(false);
    expect(JSON.parse(refsRes.content[0]!.text)).toEqual([
      { _id: "ws_dev", name: "Desarrollo" },
    ]);

    // search_functions + describe_function + call_function destructive guard
    const fnSearch = await callTool("search_functions", { query: "task" });
    expect(fnSearch.isError).toBe(false);
    expect(JSON.parse(fnSearch.content[0]!.text)).toHaveLength(1);

    const blockedDestructive = await callTool("call_function", {
      path: "tasks.remove",
      args: { numericId: 3465 },
    });
    expect(blockedDestructive.isError).toBe(true);
    expect(blockedDestructive.content[0]!.text).toContain("confirm: true");

    const allowedDestructive = await callTool("call_function", {
      path: "tasks.remove",
      args: { numericId: 3465 },
      confirm: true,
    });
    expect(allowedDestructive.isError).toBe(false);
    expect(JSON.parse(allowedDestructive.content[0]!.text)).toEqual({
      ran: "tasks.remove",
      args: { numericId: 3465 },
    });

    // docs proxy
    const docsSearch = await callTool("search_docs", { query: "tasks" });
    expect(docsSearch.isError).toBe(false);
    expect(JSON.parse(docsSearch.content[0]!.text)[0]).toMatchObject({
      path: "external-api/tasks",
      title: "Tasks API",
    });

    const docRead = await callTool("read_doc", { path: "external-api/tasks" });
    expect(docRead.isError).toBe(false);
    expect(JSON.parse(docRead.content[0]!.text).markdown).toContain("# Tasks API");

    const docTraversal = await callTool("read_doc", { path: "../../etc/passwd" });
    expect(docTraversal.isError).toBe(true);

    // vertical tools
    const vConfig = await callTool("vertical_get_config");
    expect(vConfig.isError).toBe(false);
    expect(JSON.parse(vConfig.content[0]!.text).count).toBe(1);

    const vPolicyBad = await callTool("vertical_set_collection_policies", {
      plugin: "vertical-demo",
      collections: { "bad*mid": { write: "managers" } },
    });
    expect(vPolicyBad.isError).toBe(true);

    const vPolicyOk = await callTool("vertical_set_collection_policies", {
      plugin: "vertical-demo",
      collections: { "history-*": { write: "managers" } },
    });
    expect(vPolicyOk.isError).toBe(false);

    const vStats = await callTool("vertical_collection_stats", {
      plugin: "vertical-demo",
    });
    expect(vStats.isError).toBe(false);
    expect(JSON.parse(vStats.content[0]!.text)).toMatchObject({
      totalRecords: 3,
      collectionCount: 2,
    });

    const vList = await callTool("vertical_list_records", {
      plugin: "vertical-demo",
      collection: "projects",
      keyPrefix: "p-",
    });
    expect(vList.isError).toBe(false);
    const vListJson = JSON.parse(vList.content[0]!.text);
    expect(vListJson.totalMatched).toBe(2);
    expect(vListJson.records[0].key).toBe("p-1");
    expect(vListJson.records[0].data).toEqual({ title: "One" });

    const vUpsert = await callTool("vertical_upsert_record", {
      plugin: "vertical-demo",
      collection: "projects",
      key: "p-3",
      data: { title: "Three" },
    });
    expect(vUpsert.isError).toBe(false);

    const vRemove = await callTool("vertical_remove_record", {
      plugin: "vertical-demo",
      collection: "projects",
      key: "p-3",
    });
    expect(vRemove.isError).toBe(false);
    expect(JSON.parse(vRemove.content[0]!.text)).toEqual({
      ok: true,
      removedId: "rec_1",
    });

    const vGuide = await callTool("vertical_guide");
    expect(vGuide.isError).toBe(false);
    expect(JSON.parse(vGuide.content[0]!.text).guide).toContain("mcp.whagons.com");

    const vSkill = await callTool("vertical_skill", { name: "workflow" });
    expect(vSkill.isError).toBe(false);
    expect(JSON.parse(vSkill.content[0]!.text).content).toContain(
      "resolveReviewThread",
    );
  });
});
