import { findSkill, SKILLS, VERTICAL_GUIDE } from "./skills.js";
import {
  asString,
  foldText,
  parseWhen,
  type WhagonsClient,
} from "./whagons-client.js";

export interface McpToolAnnotations {
  readOnlyHint: boolean;
  destructiveHint: boolean;
  idempotentHint?: boolean;
  openWorldHint: boolean;
}

export interface McpToolDefinition {
  name: string;
  title: string;
  description: string;
  inputSchema: Record<string, unknown>;
  annotations: McpToolAnnotations;
}

const READ_ONLY_INTERNAL: McpToolAnnotations = {
  readOnlyHint: true,
  destructiveHint: false,
  idempotentHint: true,
  openWorldHint: false,
};

const READ_ONLY_DOCS: McpToolAnnotations = {
  readOnlyHint: true,
  destructiveHint: false,
  idempotentHint: true,
  openWorldHint: true,
};

const WRITE_NON_DESTRUCTIVE: McpToolAnnotations = {
  readOnlyHint: false,
  destructiveHint: false,
  idempotentHint: false,
  openWorldHint: false,
};

const WRITE_IDEMPOTENT: McpToolAnnotations = {
  readOnlyHint: false,
  destructiveHint: false,
  idempotentHint: true,
  openWorldHint: false,
};

const WRITE_DESTRUCTIVE: McpToolAnnotations = {
  readOnlyHint: false,
  destructiveHint: true,
  idempotentHint: false,
  openWorldHint: false,
};

const TASK_REF_PROP = {
  type: "string",
  description:
    "Task ID (preferred when changing a task: taskId from create_task or _id from search_tasks) or board number (e.g. '3465').",
};

export const TOOL_DEFINITIONS: readonly McpToolDefinition[] = [
  {
    name: "whoami",
    title: "Who am I",
    description:
      "Show the authenticated Whagons user, tenant, staging environment, and agent attribution for this MCP session.",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "search_tasks",
    title: "Search tasks",
    description:
      "List tasks the user can see. Filters accept IDs or names (accent and case insensitive). Returns task objects with IDs; use get_task for one task.",
    inputSchema: {
      type: "object",
      properties: {
        search: {
          type: "string",
          description: "Text to search; '3465 $or 3466' matches several numbers.",
        },
        workspace: { type: "string", description: "Workspace ID or name." },
        status: { type: "string", description: "Status ID or name." },
        priority: { type: "string", description: "Priority ID or name." },
        assignedTo: {
          type: "string",
          description: "User ID, name, email, or 'me'.",
        },
        mine: {
          type: "boolean",
          description: "Only tasks assigned to the authenticated user.",
        },
        limit: {
          type: "integer",
          minimum: 1,
          maximum: 500,
          description: "Maximum tasks to return (1-500, default 50).",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "get_task",
    title: "Get task",
    description: "Get one task by board number (e.g. '3465') or task ID.",
    inputSchema: {
      type: "object",
      required: ["task"],
      properties: { task: TASK_REF_PROP },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "create_task",
    title: "Create task",
    description:
      "Create a task as the authenticated user. Reference fields accept IDs or names.",
    inputSchema: {
      type: "object",
      required: ["name", "workspace"],
      properties: {
        name: { type: "string", description: "Task title." },
        workspace: { type: "string", description: "Workspace ID or name." },
        description: { type: "string", description: "Task description." },
        category: { type: "string", description: "Category ID or name." },
        priority: { type: "string", description: "Priority ID or name." },
        team: { type: "string", description: "Team ID or name." },
        spot: { type: "string", description: "Spot (location) ID or name." },
        template: { type: "string", description: "Template ID or name." },
        due: {
          type: "string",
          description:
            "Due date: YYYY-MM-DD, '2026-10-01 14:30', ISO-8601, 'today', 'tomorrow', or '+3d'.",
        },
        assign: {
          type: "array",
          items: { type: "string" },
          description: "Assignees: user IDs, names, emails, or 'me'.",
        },
        tags: {
          type: "array",
          items: { type: "string" },
          description: "Tag IDs or names.",
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_NON_DESTRUCTIVE,
  },
  {
    name: "update_task",
    title: "Update task",
    description:
      "Update a task's name, description, status, priority, team, spot, category, or dates.",
    inputSchema: {
      type: "object",
      required: ["task"],
      properties: {
        task: TASK_REF_PROP,
        name: { type: "string", description: "New task name." },
        description: { type: "string", description: "New description." },
        status: { type: "string", description: "Status ID or name." },
        priority: { type: "string", description: "Priority ID or name." },
        team: { type: "string", description: "Team ID or name." },
        spot: { type: "string", description: "Spot ID or name." },
        category: { type: "string", description: "Category ID or name." },
        due: { type: "string", description: "Due date." },
        start: { type: "string", description: "Start date." },
      },
      additionalProperties: false,
    },
    annotations: WRITE_IDEMPOTENT,
  },
  {
    name: "comment_on_task",
    title: "Comment on task",
    description:
      "Add a comment to a task. Whagons records it as written by this AI client on behalf of the user.",
    inputSchema: {
      type: "object",
      required: ["task", "text"],
      properties: {
        task: TASK_REF_PROP,
        text: { type: "string", description: "Comment text." },
      },
      additionalProperties: false,
    },
    annotations: WRITE_NON_DESTRUCTIVE,
  },
  {
    name: "list_comments",
    title: "List comments",
    description: "List all comments on a task.",
    inputSchema: {
      type: "object",
      required: ["task"],
      properties: { task: TASK_REF_PROP },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "assign_task",
    title: "Assign task",
    description: "Assign or unassign users on a task.",
    inputSchema: {
      type: "object",
      required: ["task", "users"],
      properties: {
        task: TASK_REF_PROP,
        users: {
          type: "array",
          items: { type: "string" },
          description: "User IDs, names, emails, or 'me'.",
        },
        remove: {
          type: "boolean",
          description: "Set true to unassign instead of assign.",
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_IDEMPOTENT,
  },
  {
    name: "task_history",
    title: "Task history",
    description:
      "Show the audit trail of who changed what on a task, including agent actions.",
    inputSchema: {
      type: "object",
      required: ["task"],
      properties: { task: TASK_REF_PROP },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "list_reference_data",
    title: "List reference data",
    description:
      "List workspaces, statuses, priorities, categories, teams, users, spots, tags, templates, or custom fields.",
    inputSchema: {
      type: "object",
      required: ["kind"],
      properties: {
        kind: {
          type: "string",
          enum: [
            "workspaces",
            "statuses",
            "priorities",
            "categories",
            "teams",
            "users",
            "spots",
            "tags",
            "templates",
            "custom-fields",
          ],
          description: "Reference collection to list.",
        },
        search: {
          type: "string",
          description: "Filter rows whose name/label contains this text.",
        },
        category: {
          type: "string",
          description:
            "Category ID or name (applies to statuses, priorities, templates, custom-fields).",
        },
        workspace: {
          type: "string",
          description:
            "Workspace ID or name (applies to categories, templates).",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "search_functions",
    title: "Search functions",
    description:
      "Search the catalog of callable Whagons functions (queries, mutations, actions). Use describe_function next.",
    inputSchema: {
      type: "object",
      required: ["query"],
      properties: {
        query: {
          type: "string",
          description: "Keywords to match in path, description, or tags.",
        },
        kind: {
          type: "string",
          enum: ["query", "mutation", "action"],
          description: "Optional function kind filter.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "describe_function",
    title: "Describe function",
    description:
      "Show a function's argument schema, return type, and whether it is destructive.",
    inputSchema: {
      type: "object",
      required: ["path"],
      properties: {
        path: {
          type: "string",
          description: "Function path, e.g. 'tasks.updateByNumericId'.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "call_function",
    title: "Call function",
    description:
      "Run any callable Whagons function as the authenticated user. Destructive functions require confirm=true after explicit user agreement.",
    inputSchema: {
      type: "object",
      required: ["path"],
      properties: {
        path: {
          type: "string",
          description: "Function path from search_functions.",
        },
        args: {
          type: "object",
          description: "Function arguments object (see describe_function).",
        },
        confirm: {
          type: "boolean",
          description:
            "Required for destructive functions; set true only after the user confirmed.",
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_DESTRUCTIVE,
  },
  {
    name: "search_docs",
    title: "Search docs",
    description: "Search the Whagons staging documentation.",
    inputSchema: {
      type: "object",
      required: ["query"],
      properties: {
        query: { type: "string", description: "Search terms." },
        limit: {
          type: "integer",
          minimum: 1,
          maximum: 50,
          description: "Maximum pages returned (default 10).",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_DOCS,
  },
  {
    name: "read_doc",
    title: "Read doc",
    description:
      "Read a Whagons documentation page as Markdown, e.g. 'external-api/tasks'.",
    inputSchema: {
      type: "object",
      required: ["path"],
      properties: {
        path: {
          type: "string",
          description: "Documentation page path from search_docs.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_DOCS,
  },
  {
    name: "vertical_get_config",
    title: "Get vertical config",
    description:
      "Inspect live provisioned vertical/client-powerup configuration on the authenticated tenant (enabled state, pinned bundle, bindings, and live collection write policies).",
    inputSchema: {
      type: "object",
      properties: {
        plugin: {
          type: "string",
          description: "Optional vertical-* or powerup-* slug filter.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "vertical_set_collection_policies",
    title: "Set vertical collection policies",
    description:
      "Update live collection write policies ('members' or 'managers') on an existing vertical-* or powerup-* plugin without a deploy. Supports trailing-'*' prefix patterns like 'history-*' or '*'.",
    inputSchema: {
      type: "object",
      required: ["plugin", "collections"],
      properties: {
        plugin: {
          type: "string",
          description: "Provisioned vertical-* or powerup-* slug.",
        },
        collections: {
          type: "object",
          description:
            "Map of collection name or trailing-'*' prefix pattern to { write: 'members' | 'managers' }.",
          additionalProperties: {
            type: "object",
            required: ["write"],
            properties: {
              write: { type: "string", enum: ["members", "managers"] },
            },
          },
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_IDEMPOTENT,
  },
  {
    name: "vertical_collection_stats",
    title: "Vertical collection stats",
    description:
      "Inspect collection names, record counts, and latest update timestamps for a vertical plugin.",
    inputSchema: {
      type: "object",
      required: ["plugin"],
      properties: {
        plugin: {
          type: "string",
          description: "Provisioned vertical-* or powerup-* slug.",
        },
        collection: {
          type: "string",
          description:
            "Optional single collection name to inspect with approximate payload byte size.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "vertical_list_records",
    title: "List vertical records",
    description:
      "Read records from a vertical collection (optionally filtered by keyPrefix and paginated).",
    inputSchema: {
      type: "object",
      required: ["plugin", "collection"],
      properties: {
        plugin: { type: "string", description: "Vertical or powerup slug." },
        collection: { type: "string", description: "Collection name." },
        keyPrefix: { type: "string", description: "Optional key prefix filter." },
        limit: {
          type: "integer",
          minimum: 1,
          maximum: 500,
          description: "Max records returned (default 50).",
        },
        offset: {
          type: "integer",
          minimum: 0,
          description: "Offset for pagination (default 0).",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "vertical_upsert_record",
    title: "Upsert vertical record",
    description:
      "Create or replace one record in a vertical collection via verticalRecords.put.",
    inputSchema: {
      type: "object",
      required: ["plugin", "collection", "key", "data"],
      properties: {
        plugin: { type: "string", description: "Vertical or powerup slug." },
        collection: { type: "string", description: "Collection name." },
        key: { type: "string", description: "Record key." },
        data: { description: "JSON payload to store." },
        scope: {
          type: "string",
          enum: ["tenant", "member"],
          description: "Optional record scope.",
        },
        expectedVersion: {
          type: "integer",
          minimum: 0,
          description: "Optional optimistic concurrency version check.",
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_IDEMPOTENT,
  },
  {
    name: "vertical_remove_record",
    title: "Remove vertical record",
    description:
      "Delete one record from a vertical collection via verticalRecords.remove.",
    inputSchema: {
      type: "object",
      required: ["plugin", "collection", "key"],
      properties: {
        plugin: { type: "string", description: "Vertical or powerup slug." },
        collection: { type: "string", description: "Collection name." },
        key: { type: "string", description: "Record key to delete." },
        expectedVersion: {
          type: "integer",
          minimum: 0,
          description: "Optional optimistic concurrency version check.",
        },
      },
      additionalProperties: false,
    },
    annotations: WRITE_DESTRUCTIVE,
  },
  {
    name: "vertical_guide",
    title: "Vertical quickstart guide",
    description:
      "Read the Whagons Remote MCP & customer-vertical quickstart guide (operations, live permissions, and available skills).",
    inputSchema: {
      type: "object",
      properties: {},
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
  {
    name: "vertical_skill",
    title: "Vertical engineering skill",
    description:
      "List or read built-in Whagons engineering skills: 'security', 'data-oriented', 'migrations', and 'workflow'.",
    inputSchema: {
      type: "object",
      properties: {
        name: {
          type: "string",
          description:
            "Skill name ('security', 'data-oriented', 'migrations', 'workflow'). Omit to list all available skills.",
        },
      },
      additionalProperties: false,
    },
    annotations: READ_ONLY_INTERNAL,
  },
];

const PATTERN_CHAR_RE = /^[A-Za-z0-9\-_./]+$/;

export function isValidCollectionPattern(pattern: string): boolean {
  const trimmed = pattern.trim();
  if (!trimmed || trimmed.length > 120) return false;
  if (trimmed === "*") return true;
  if (trimmed.endsWith("*")) {
    const prefix = trimmed.slice(0, -1);
    return (
      prefix.length > 0 && !prefix.includes("*") && PATTERN_CHAR_RE.test(prefix)
    );
  }
  return !trimmed.includes("*") && PATTERN_CHAR_RE.test(trimmed);
}

function getStr(args: Record<string, unknown>, key: string): string {
  const val = args[key];
  if (typeof val === "string") return val.trim();
  if (typeof val === "number" && Number.isFinite(val)) return String(val);
  return "";
}

function requireStr(args: Record<string, unknown>, key: string): string {
  const val = getStr(args, key);
  if (!val) throw new Error(`'${key}' is required`);
  return val;
}

function getStrArray(args: Record<string, unknown>, key: string): string[] {
  const val = args[key];
  if (Array.isArray(val)) {
    return val.map((v) => asString(v).trim()).filter(Boolean);
  }
  if (typeof val === "string" && val.trim()) {
    return [val.trim()];
  }
  return [];
}

function decodeRecordData(row: Record<string, unknown>): Record<string, unknown> {
  if (typeof row.data === "string") {
    try {
      return { ...row, data: JSON.parse(row.data) };
    } catch {
      return row;
    }
  }
  return row;
}

export async function executeTool(
  client: WhagonsClient,
  name: string,
  args: Record<string, unknown>,
): Promise<unknown> {
  switch (name) {
    case "whoami": {
      const id = await client.identity();
      return {
        ...id,
        tenantDomain: client.credentials.tenantDomain,
        agent: client.agent,
        environment: "staging",
      };
    }

    case "search_tasks": {
      const query: Record<string, string | undefined> = {};
      const workspace = getStr(args, "workspace");
      const status = getStr(args, "status");
      const priority = getStr(args, "priority");
      const assignedTo = getStr(args, "assignedTo");
      const search = getStr(args, "search");
      const mine = args.mine === true;
      const rawLimit = Number(args.limit ?? 50);
      const limit = Number.isFinite(rawLimit)
        ? Math.max(1, Math.min(500, Math.floor(rawLimit)))
        : 50;

      if (workspace) {
        query.workspaceId = await client.resolveRef("workspace", workspace);
      }
      if (status) {
        query.statusId = await client.resolveRef("status", status);
      }
      if (priority) {
        query.priorityId = await client.resolveRef("priority", priority);
      }
      if (assignedTo) {
        query.assignedTo = await client.resolveRef("user", assignedTo);
      }
      if (mine) {
        query.assignedToMe = "true";
      }
      if (search) {
        query.search = search;
      }
      query.limit = String(limit);

      const { data } = await client.requestRaw("GET", "/api/v1/tasks", query);
      return data;
    }

    case "get_task": {
      const ref = requireStr(args, "task");
      return client.getTask(ref);
    }

    case "create_task": {
      const taskName = requireStr(args, "name");
      const workspace = requireStr(args, "workspace");
      const body: Record<string, unknown> = {
        name: taskName,
        workspaceId: await client.resolveRef("workspace", workspace),
      };

      const description = getStr(args, "description");
      if (description) body.description = description;

      const category = getStr(args, "category");
      let categoryScope: Record<string, string> | undefined;
      if (category) {
        const categoryId = await client.resolveRef("category", category);
        body.categoryId = categoryId;
        categoryScope = { categoryId };
      }

      const priority = getStr(args, "priority");
      if (priority) {
        body.priorityId = await client.resolveRef(
          "priority",
          priority,
          categoryScope,
        );
      }

      const team = getStr(args, "team");
      if (team) body.teamId = await client.resolveRef("team", team);

      const spot = getStr(args, "spot");
      if (spot) body.spotId = await client.resolveRef("spot", spot);

      const template = getStr(args, "template");
      if (template) body.templateId = await client.resolveRef("template", template);

      const due = getStr(args, "due");
      if (due) body.dueDate = parseWhen(due);

      const assignees = getStrArray(args, "assign");
      if (assignees.length > 0) {
        body.userIds = await client.resolveManyRefs("user", assignees);
      }

      const tags = getStrArray(args, "tags");
      if (tags.length > 0) {
        body.tagIds = await client.resolveManyRefs("tag", tags);
      }

      const { data } = await client.requestRaw(
        "POST",
        "/api/v1/tasks",
        undefined,
        body,
      );
      return data;
    }

    case "update_task": {
      const ref = requireStr(args, "task");
      const task = await client.getTask(ref);
      const taskId = asString(task._id);
      const updates: Record<string, unknown> = {};

      if (typeof args.name === "string" && args.name.trim()) {
        updates.name = args.name.trim();
      }
      if (typeof args.description === "string") {
        updates.description = args.description;
      }

      let categoryId = asString(task.categoryId);
      const category = getStr(args, "category");
      if (category) {
        categoryId = await client.resolveRef("category", category);
        updates.categoryId = categoryId;
      }
      const categoryScope = categoryId ? { categoryId } : undefined;

      const status = getStr(args, "status");
      if (status) {
        updates.statusId = await client.resolveRef("status", status, categoryScope);
      }
      const priority = getStr(args, "priority");
      if (priority) {
        updates.priorityId = await client.resolveRef(
          "priority",
          priority,
          categoryScope,
        );
      }
      const team = getStr(args, "team");
      if (team) updates.teamId = await client.resolveRef("team", team);

      const spot = getStr(args, "spot");
      if (spot) updates.spotId = await client.resolveRef("spot", spot);

      const due = getStr(args, "due");
      if (due) updates.dueDate = parseWhen(due);

      const start = getStr(args, "start");
      if (start) updates.startDate = parseWhen(start);

      if (Object.keys(updates).length === 0) {
        throw new Error("Provide at least one field to update.");
      }

      const { data } = await client.requestRaw(
        "PATCH",
        "/api/v1/tasks",
        undefined,
        { taskId, updates },
      );
      return data;
    }

    case "comment_on_task": {
      const ref = requireStr(args, "task");
      const note = requireStr(args, "text");
      const { taskId } = await client.resolveTaskId(ref);
      const { data } = await client.requestRaw(
        "POST",
        "/api/v1/task-comments",
        undefined,
        { taskId, note },
      );
      return data;
    }

    case "list_comments": {
      const ref = requireStr(args, "task");
      const { taskId } = await client.resolveTaskId(ref);
      return client.paginate("/api/v1/task-comments", { taskId });
    }

    case "assign_task": {
      const ref = requireStr(args, "task");
      const users = getStrArray(args, "users");
      if (users.length === 0) {
        throw new Error("'users' must be a non-empty array");
      }
      const { taskId } = await client.resolveTaskId(ref);
      const userIds = await client.resolveManyRefs("user", users);
      const mode = args.remove === true ? "remove" : "add";
      const { data } = await client.requestRaw(
        "POST",
        "/api/v1/task-assignments",
        undefined,
        { taskId, mode, userIds },
      );
      return data;
    }

    case "task_history": {
      const ref = requireStr(args, "task");
      const { taskId } = await client.resolveTaskId(ref);
      return client.paginate("/api/v1/task-logs", { taskId });
    }

    case "list_reference_data": {
      const kind = requireStr(args, "kind");
      const validKinds = new Set([
        "workspaces",
        "statuses",
        "priorities",
        "categories",
        "teams",
        "users",
        "spots",
        "tags",
        "templates",
        "custom-fields",
      ]);
      if (!validKinds.has(kind)) {
        throw new Error(`Unsupported reference kind '${kind}'`);
      }

      const query: Record<string, string | undefined> = { limit: "500" };
      const category = getStr(args, "category");
      if (
        category &&
        ["statuses", "priorities", "templates", "custom-fields"].includes(kind)
      ) {
        query.categoryId = await client.resolveRef("category", category);
      }
      const workspace = getStr(args, "workspace");
      if (workspace && ["categories", "templates"].includes(kind)) {
        query.workspaceId = await client.resolveRef("workspace", workspace);
      }

      let rows = await client.paginate(`/api/v1/${kind}`, query);
      const search = getStr(args, "search");
      if (search) {
        const needle = foldText(search);
        const fields =
          kind === "users" ? ["name", "email", "apodo"] : ["name", "slug", "action"];
        rows = rows.filter((row) =>
          fields.some((f) => foldText(asString(row[f])).includes(needle)),
        );
      }
      return rows.slice(0, 500);
    }

    case "search_functions": {
      const query = requireStr(args, "query");
      const kind = getStr(args, "kind") || undefined;
      return client.listFunctions({ search: query, kind });
    }

    case "describe_function": {
      const path = requireStr(args, "path");
      return client.describeFunction(path);
    }

    case "call_function": {
      const path = requireStr(args, "path");
      const fnArgs =
        args.args && typeof args.args === "object" && !Array.isArray(args.args)
          ? (args.args as Record<string, unknown>)
          : {};
      const confirm = args.confirm === true;

      if (!confirm) {
        const info = await client.describeFunction(path);
        if (info.confirmation === "destructive") {
          throw new Error(
            `Function '${path}' is marked destructive. Ask the user for explicit confirmation, then call call_function again with confirm: true.`,
          );
        }
      }
      return client.callFunction(path, fnArgs);
    }

    case "search_docs": {
      const query = requireStr(args, "query");
      const limit = Number(args.limit ?? 10);
      return client.searchDocs(query, Number.isFinite(limit) ? limit : 10);
    }

    case "read_doc": {
      const path = requireStr(args, "path");
      return client.readDoc(path);
    }

    case "vertical_get_config": {
      const filterSlug = getStr(args, "plugin") || undefined;
      const rows = await client.callFunction("settings.plugins", {});
      const list = Array.isArray(rows)
        ? (rows as Record<string, unknown>[])
        : [];
      const plugins = list
        .filter((row) => {
          const slug = asString(row.slug);
          if (filterSlug) return slug === filterSlug;
          return slug.startsWith("vertical-") || slug.startsWith("powerup-");
        })
        .map((row) => {
          const settings =
            row.settings && typeof row.settings === "object"
              ? (row.settings as Record<string, unknown>)
              : {};
          const vertical =
            settings.vertical && typeof settings.vertical === "object"
              ? (settings.vertical as Record<string, unknown>)
              : {};
          return {
            id: row._id ?? null,
            slug: row.slug ?? null,
            name: row.name ?? null,
            isEnabled: row.isEnabled ?? null,
            collections: vertical.collections ?? {},
            bundle: vertical.bundle ?? null,
            bindings: vertical.bindings ?? null,
            importEnabled: vertical.importEnabled ?? null,
          };
        });
      return { count: plugins.length, plugins };
    }

    case "vertical_set_collection_policies": {
      const plugin = requireStr(args, "plugin");
      const rawCollections = args.collections;
      if (
        !rawCollections ||
        typeof rawCollections !== "object" ||
        Array.isArray(rawCollections)
      ) {
        throw new Error(
          "collections must be an object mapping pattern -> { write: 'members' | 'managers' }",
        );
      }

      const validated: Record<string, { write: "members" | "managers" }> = {};
      for (const [pattern, policy] of Object.entries(
        rawCollections as Record<string, unknown>,
      )) {
        if (!isValidCollectionPattern(pattern)) {
          throw new Error(
            `Invalid collection pattern '${pattern}'. Use an exact collection name or a single trailing '*' prefix (e.g. 'history-*' or '*').`,
          );
        }
        const write =
          policy && typeof policy === "object"
            ? asString((policy as Record<string, unknown>).write)
            : "";
        if (write !== "members" && write !== "managers") {
          throw new Error(
            `Collection '${pattern}' must specify write: 'members' or 'managers'`,
          );
        }
        validated[pattern.trim()] = { write };
      }

      const result = await client.callFunction(
        "settings.setVerticalCollectionPolicies",
        { slug: plugin, collections: validated },
      );
      return { ok: true, plugin, result };
    }

    case "vertical_collection_stats": {
      const plugin = requireStr(args, "plugin");
      const collection = getStr(args, "collection");

      if (collection) {
        const rows = await client.callFunction("verticalRecords.list", {
          plugin,
          collection,
        });
        const arr = Array.isArray(rows)
          ? (rows as Record<string, unknown>[])
          : [];
        let approxDataBytes = 0;
        let latestUpdatedAt: number | null = null;
        for (const row of arr) {
          if (typeof row.data === "string") {
            approxDataBytes += row.data.length;
          } else if (row.data !== undefined) {
            approxDataBytes += JSON.stringify(row.data).length;
          }
          if (typeof row.updatedAt === "number") {
            latestUpdatedAt =
              latestUpdatedAt === null
                ? row.updatedAt
                : Math.max(latestUpdatedAt, row.updatedAt);
          }
        }
        return {
          plugin,
          collection,
          recordCount: arr.length,
          approxDataBytes,
          latestUpdatedAt,
        };
      }

      const rows = await client.callFunction("verticalRecords.listPlugin", {
        plugin,
      });
      const arr = Array.isArray(rows)
        ? (rows as Record<string, unknown>[])
        : [];
      const byCol = new Map<
        string,
        { count: number; latestUpdatedAt: number | null }
      >();
      for (const row of arr) {
        const col = asString(row.collection) || "(unknown)";
        const ts = typeof row.updatedAt === "number" ? row.updatedAt : null;
        const entry = byCol.get(col) ?? { count: 0, latestUpdatedAt: null };
        entry.count += 1;
        if (ts !== null) {
          entry.latestUpdatedAt =
            entry.latestUpdatedAt === null
              ? ts
              : Math.max(entry.latestUpdatedAt, ts);
        }
        byCol.set(col, entry);
      }

      const collections = Array.from(byCol.entries())
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([colName, stats]) => ({
          collection: colName,
          recordCount: stats.count,
          latestUpdatedAt: stats.latestUpdatedAt,
        }));

      return {
        plugin,
        totalRecords: arr.length,
        collectionCount: collections.length,
        collections,
      };
    }

    case "vertical_list_records": {
      const plugin = requireStr(args, "plugin");
      const collection = requireStr(args, "collection");
      const keyPrefix = getStr(args, "keyPrefix");
      const rawLimit = Number(args.limit ?? 50);
      const limit = Number.isFinite(rawLimit)
        ? Math.max(1, Math.min(500, Math.floor(rawLimit)))
        : 50;
      const rawOffset = Number(args.offset ?? 0);
      const offset = Number.isFinite(rawOffset)
        ? Math.max(0, Math.floor(rawOffset))
        : 0;

      const rows = await client.callFunction("verticalRecords.list", {
        plugin,
        collection,
      });
      const arr = Array.isArray(rows)
        ? (rows as Record<string, unknown>[])
        : [];

      const matched = arr
        .filter((row) =>
          keyPrefix ? asString(row.key).startsWith(keyPrefix) : true,
        )
        .map(decodeRecordData)
        .sort((a, b) => asString(a.key).localeCompare(asString(b.key)));

      const page = matched.slice(offset, offset + limit);
      return {
        plugin,
        collection,
        totalMatched: matched.length,
        offset,
        returned: page.length,
        records: page,
      };
    }

    case "vertical_upsert_record": {
      const plugin = requireStr(args, "plugin");
      const collection = requireStr(args, "collection");
      const key = requireStr(args, "key");
      if (!("data" in args) || args.data === undefined) {
        throw new Error("'data' is required");
      }
      const payload: Record<string, unknown> = {
        plugin,
        collection,
        key,
        data: args.data,
      };
      const scope = getStr(args, "scope");
      if (scope === "tenant" || scope === "member") {
        payload.scope = scope;
      }
      if (typeof args.expectedVersion === "number") {
        payload.expectedVersion = args.expectedVersion;
      }
      return client.callFunction("verticalRecords.put", payload);
    }

    case "vertical_remove_record": {
      const plugin = requireStr(args, "plugin");
      const collection = requireStr(args, "collection");
      const key = requireStr(args, "key");
      const payload: Record<string, unknown> = { plugin, collection, key };
      if (typeof args.expectedVersion === "number") {
        payload.expectedVersion = args.expectedVersion;
      }
      const removedId = await client.callFunction(
        "verticalRecords.remove",
        payload,
      );
      return { ok: true, removedId };
    }

    case "vertical_guide": {
      return { guide: VERTICAL_GUIDE };
    }

    case "vertical_skill": {
      const skillName = getStr(args, "name");
      if (skillName) {
        const skill = findSkill(skillName);
        if (!skill) {
          throw new Error(
            `Unknown skill '${skillName}'. Available skills: ${SKILLS.map((s) => s.name).join(", ")}`,
          );
        }
        return {
          name: skill.name,
          title: skill.title,
          uri: skill.uri,
          content: skill.content,
        };
      }
      return {
        skills: SKILLS.map((s) => ({
          name: s.name,
          title: s.title,
          uri: s.uri,
          summary: s.summary,
        })),
      };
    }

    default:
      throw new Error(`Unknown tool '${name}'`);
  }
}
