export interface SkillDoc {
  name: string;
  title: string;
  summary: string;
  uri: string;
  content: string;
}

export const VERTICAL_GUIDE = `# Whagons Agent & Vertical Quickstart

Welcome to the hosted Whagons Remote MCP server (\`https://mcp.whagons.com/mcp\`) targeting the Whagons staging environment.

Every tool call runs as the Whagons user who approved the OAuth connection, with that user's permissions, and changes are attributed to this AI client on behalf of the user.

## 1. Everyday Operations & Tasks

- Check active identity & tenant: \`whoami\`
- Search and inspect tasks: \`search_tasks\`, \`get_task\`, \`list_comments\`, \`task_history\`
- Create and update tasks: \`create_task\`, \`update_task\`, \`comment_on_task\`, \`assign_task\`
- Look up reference IDs/names: \`list_reference_data\` (workspaces, statuses, priorities, categories, teams, users, spots, tags, templates, custom-fields)
- Discover and run any Whagons function: \`search_functions\`, \`describe_function\`, \`call_function\` (destructive functions require explicit user confirmation and \`confirm: true\`)
- Search and read Whagons docs: \`search_docs\`, \`read_doc\`

## 2. Read Built-in Engineering Skills Before Vertical Changes

Call \`vertical_skill\` with one of:
- \`security\` — host boundary, live permissions (never hardcoded), zero secrets, scanner rules
- \`data-oriented\` — Whagons Lite Data-Oriented Design principles for fast, clean, scalable vertical code
- \`migrations\` — dry-run-first migrations, snapshots, idempotent deterministic keys
- \`workflow\` — PR babysitting, resolving \`AI Code Review\` threads via GraphQL, CI gates

## 3. Live Tenant Vertical Configuration (NEVER Hardcode Permissions in Code)

- Inspect live vertical settings & policies: \`vertical_get_config\`
- Update collection write policies live without a deploy: \`vertical_set_collection_policies\`
  - Prefer trailing-\`*\` prefix patterns (\`"history-*"\`, \`"reportArchives-*"\`, \`"*"\`) instead of hardcoding year lists (\`2026\`, \`2027\`, ...).
  - Exact matches override prefixes; longer prefixes override shorter ones.
- Inspect collections, counts, and sizes: \`vertical_collection_stats\`
- Read/write/remove records safely: \`vertical_list_records\`, \`vertical_upsert_record\`, \`vertical_remove_record\`
`;

export const SKILLS: readonly SkillDoc[] = [
  {
    name: "security",
    title: "Vertical Security Contract",
    summary:
      "Live tenant permissions (never hardcoded), host boundary, zero secrets, scanner rules, and XSS/injection prevention.",
    uri: "whagons://skills/security",
    content: `# Skill: Whagons Vertical Security

Use this checklist before writing code, changing permissions, or opening a pull request in any customer-vertical repository (\`whagons-vertical-*\`).

## 1. Permissions are live tenant configuration, NEVER code

- **Never** hardcode collection write policies (\`collections\`) inside \`vertical.json\` or require a code deployment to change who can write to a collection.
- Configure collection write policies live via the MCP tool \`vertical_set_collection_policies\` (backed by \`settings.setVerticalCollectionPolicies\`) as an authorized tenant admin or manager.
- Use trailing-\`*\` prefix patterns (\`"history-*"\`, \`"reportArchives-*"\`, \`"*"\`) so recurring buckets (months, years, sites) stay protected automatically without editing lists of years (\`2026\`, \`2027\`, ...).
- Remember exact matches override prefix rules, and longer prefixes override shorter ones (\`"history-*"\` beats \`"*"\`; \`"history-public"\` beats \`"history-*"\`).

## 2. Respect the host security boundary

- A v1 vertical bundle executes inside the Whagons host origin with core-level trust. Treat every bundle byte as security-critical.
- Import **only** \`@whagons/vertical-sdk\` (and pure npm packages). Never reach into the host's DOM internals, \`localStorage\`/\`IndexedDB\` auth tokens, \`window.__*\` globals, or internal Gonvex sockets.
- Never embed secrets, API keys, passwords, service tokens, or private URLs in source files, tests, fixtures, or build artifacts. Run gitleaks / secret scans before pushing.
- Never call \`eval\`, \`new Function\`, \`document.write\`, or inject unsanitized HTML (\`dangerouslySetInnerHTML\`, \`innerHTML\`) with user-controlled strings. Escape or render through React text nodes and structured JSX.
- Validate and bound all external inputs (CSV imports, uploaded files, query params, URL hashes) before persisting to \`verticalRecords\`.

## 3. Tenant isolation & least privilege

- Never invent client-side \`tenantId\` routing, shadow auth checks, or client-only "admin" flags stored in \`verticalRecords\`.
- Authorization is enforced server-side on every \`verticalRecords.*\` and \`verticalFiles.*\` Reducer using the tenant's live \`settings.vertical.collections\` policy and member role/permissions.
- UI hiding (\`canManage\`) is a UX convenience only—never a security boundary. Always pair UI restrictions with server-side \`"managers"\` collection write policies.
- Keep API keys and CLI/MCP logins revocable and scoped to the approving member. Never share personal passwords with agents; use browser device login (\`/cli/authorize\`) so the session is attributed and revocable from Settings.

## 4. Scanner & release hygiene

- Every release runs \`packages/vertical-sdk/scan/scan-bundle.mjs\` on the exact served bytes. Fix every error finding rather than requesting overrides.
- Keep \`AGENTS.md\`, \`.agents/skills/whagons-vertical/SKILL.md\`, and \`@whagons/vertical-sdk\` synced with the template so security rules never drift.
`,
  },
  {
    name: "data-oriented",
    title: "Data-Oriented Best Practices (Whagons Lite Principles)",
    summary:
      "Flat normalized records, O(1) indexed lookups instead of N+1 loops, low-allocation hot paths, bounded collections, and one-way module imports.",
    uri: "whagons://skills/data-oriented",
    content: `# Skill: Data-Oriented Best Practices (Whagons Lite Principles)

These engineering principles come from Whagons Lite's Data-Oriented Design (DOD) discipline, adapted for TypeScript vertical apps, data modeling, and scripts.

## 1. Model flat, normalized data—never deeply nested blobs

- Store one logical record per key in a bounded collection (e.g. \`collection: "projects"\`, \`key: projectId\`), not giant monolithic JSON arrays stuffed into a single \`state\` document.
- Keep one authoritative representation of each fact. Never duplicate the same mutable entity across multiple collections unless a derived summary has a clear read-latency reason and an explicit rebuild path.
- Keep row shapes uniform and predictable: fixed fields, explicit status enums, and ISO timestamps or integer epoch ms. Avoid dynamic ad-hoc object keys on hot records.

## 2. Cost per row must stay flat—eliminate N+1 loops

- **Never** perform a network/storage read or write inside a per-row loop when a batch or indexed lookup works.
- Load the relevant collection once, index it into a flat \`Map\` (or typed array for dense numeric IDs) outside the loop, and join in O(1).
- In React components, derive indexed lookups in \`useMemo\` once per collection snapshot rather than running \`.find()\` / \`.filter()\` inside table cell renderers (which turns O(N) into O(N²)).

## 3. Keep hot paths allocation-light

- In table rendering, search/filtering, sorting, and bulk import/export loops:
  - Avoid building temporary objects, spreads (\`{ ...row }\`), \`Object.keys(...)\`, or fresh closures per row inside tight loops.
  - Precompute normalized search strings or filter predicates once before scanning rows—not inside every \`.filter(row => ...)\` callback.
  - Never build composite lookup keys with repeated string concatenation (\`a + ":" + b\`) inside hot loops when a two-level lookup or packed integer key works.
  - Never \`JSON.parse(JSON.stringify(row))\` to clone or compare records in render paths.
- Standard \`Map\`, \`Set\`, and \`.map()\`/\`.filter()\` are completely fine in cold code (settings dialogs, one-shot form submits, small bounded lists like statuses or tabs). Spend discipline where N grows!

## 4. Bound collections and plan for scale from day one

- Partition time-series or archival records with predictable prefixes (\`history-2026\`, \`reportArchives-2026-Q1\`) and protect the entire family with one live prefix policy (\`history-*\`, \`reportArchives-*\`).
- Keep active working sets small so initial screen render stays fast; move closed/historical data into archive collections rather than loading years of history on boot.
- Keep binary payloads (PDFs, photos, plans) in \`verticalFiles\` (object storage), NEVER base64-encoded inside \`verticalRecords\` JSON.

## 5. Small, cohesive modules with zero import cycles

- Colocate private types and helpers with their owner. Split a file only when a responsibility can be understood and tested independently.
- Keep imports strictly one-way (data/domain → hooks/state → views). Never introduce circular imports.
- Prefer plain functions over class hierarchies, getter bags, or forwarding wrappers that add no behavior.
`,
  },
  {
    name: "migrations",
    title: "Safe Vertical Data Migrations",
    summary:
      "Inspect first, dry-run by default, backup before destructive writes, deterministic keys, and prefix-protected target collections.",
    uri: "whagons://skills/migrations",
    content: `# Skill: Safe Vertical Data Migrations

Follow this workflow whenever renaming collections, reshaping record payloads, splitting monolithic records, or cleaning up legacy data via \`whagons-mcp\`.

## 1. Inspect before touching anything

1. Call \`vertical_get_config\` to verify the active vertical slug, enabled state, and live \`collections\` write policies.
2. Call \`vertical_collection_stats\` to see every existing collection, row count, and size.
3. Sample real records with \`vertical_list_records\` (\`limit: 20\`) to verify exact field names, edge cases, and null/missing fields before writing any migration logic.

## 2. Always dry-run first, and take a snapshot before destructive writes

- \`vertical_migrate_records\` defaults to \`dryRun: true\`. **Always** run with \`dryRun: true\` first and inspect the planned count, sample transformed keys/records, and any skipped rows.
- Before any \`move\` or \`delete\` on non-trivial data, pass \`backupPath\` (e.g. \`./.tmp/backup-<collection>-<date>.json\`, gitignored—never commit customer data!) so the original records are saved locally before mutation.
- Verify the target collection's write policy via \`vertical_set_collection_policies\` **before** migrating sensitive or manager-only data so new records are protected from the moment they land.

## 3. Make migrations idempotent and deterministic

- Derive target keys deterministically from source keys or stable business IDs so re-running a partially completed migration overwrites cleanly instead of creating duplicates.
- Prefer **copy → verify → switch UI/config → clean up old collection** over in-place destructive moves when live users are active.
- Keep batches bounded (e.g. \`limit\` / pagination) and check error counts after execution.

## 4. Never commit customer exports or demo resets

- Never commit exported tenant JSON snapshots, PDFs, or database dumps into git.
- One-off data cleanups and resets belong to explicit operator/MCP migrations—never hidden inside application boot code or \`useEffect\` hooks.
`,
  },
  {
    name: "workflow",
    title: "Vertical PR & Agent Workflow",
    summary:
      "Branching, local checks, babysitting PRs to green, resolving AI Code Review threads via GraphQL, and handling Cloudflare vs staging backend lag.",
    uri: "whagons://skills/workflow",
    content: `# Skill: Vertical PR & Agent Workflow

Every change to a customer-vertical repository (\`whagons-vertical-*\`) ships through a clean, self-verified pull request. The agent owns its PR all the way to green and merge—do not dump broken or unmerged PRs onto a human.

## 1. Before opening a PR

1. Branch from up-to-date \`origin/main\` (\`git fetch origin && git checkout -b <type>/<short-slug> origin/main\`).
2. Run \`vertical_check_repo\` via MCP (or \`whagons-mcp vertical check\`) to catch hardcoded \`collections\`, hardcoded year lists, forbidden imports, or missing workflow files.
3. Run the repository's own test, typecheck, build, and security scanner scripts locally until every check is green.
4. Keep diffs focused and small—one logical change per PR. Never modify \`overlay/\` unless explicitly approved for a temporary exception; vertical features belong in \`vertical/\`.

## 2. Babysit your own PR to merge

1. Open a non-draft PR against \`main\` with a clear summary and test evidence.
2. Monitor all required checks (\`PR check\`, \`AI Code Review\`, \`Security\`, etc.) until they complete.
3. If \`main\` moved and caused conflicts, rebase cleanly onto \`origin/main\` and force-push with \`--force-with-lease\`.
4. Read every \`AI Code Review\` comment carefully:
   - Fix every valid finding in a follow-up commit and push.
   - Reply to each review thread explaining the fix (referencing the commit SHA) or why a finding is a false positive.
   - **Resolve every addressed review thread** via GitHub GraphQL \`resolveReviewThread\` (branch protection requires all review conversations to be resolved before merge!).
   \`\`\`bash
   gh api graphql -f query='
     mutation($id: ID!) {
       resolveReviewThread(input: { threadId: $id }) {
         thread { isResolved }
       }
     }' -f id="<PRRT_thread_node_id>"
   \`\`\`
5. Never use \`--admin\` or bypass branch protection. Once all required checks are green and all threads are resolved, squash-merge (\`gh pr merge <num> --squash --delete-branch\`).

## 3. Handle Cloudflare vs Staging backend lag gracefully

- Some vertical tenants run on isolated Cloudflare Workers stacks whose backend module is released on demand, while standard tenants run on the shared \`staging\`/\`production\` stacks behind \`whagons-api-gateway\`.
- If an MCP call reports that a newly added backend function is not yet deployed on a tenant's stack, do **not** work around it by hardcoding permissions in \`vertical.json\`—report the exact missing function so the operator can run a backend module release for that stack.
`,
  },
];

export function findSkill(nameOrUri: string): SkillDoc | undefined {
  const needle = nameOrUri.trim().toLowerCase();
  return SKILLS.find(
    (skill) =>
      skill.name === needle || skill.uri.toLowerCase() === needle,
  );
}
