# Skill: Safe Vertical Data Migrations

Follow this workflow whenever renaming collections, reshaping record payloads, splitting monolithic records, or cleaning up legacy data via `whagons-mcp`.

## 1. Inspect before touching anything

1. Call `vertical_get_config` to verify the active vertical slug, enabled state, and live `collections` write policies.
2. Call `vertical_collection_stats` to see every existing collection, row count, and size.
3. Sample real records with `vertical_list_records` (`limit: 20`) to verify exact field names, edge cases, and null/missing fields before writing any migration logic.

## 2. Always dry-run first, and take a snapshot before destructive writes

- `vertical_migrate_records` defaults to `dryRun: true`. **Always** run with `dryRun: true` first and inspect the planned count, sample transformed keys/records, and any skipped rows.
- Before any `move` or `delete` on non-trivial data, pass `backupPath` (e.g. `./.tmp/backup-<collection>-<date>.json`, gitignored—never commit customer data!) so the original records are saved locally before mutation.
- Verify the target collection's write policy via `vertical_set_collection_policies` **before** migrating sensitive or manager-only data so new records are protected from the moment they land.

## 3. Make migrations idempotent and deterministic

- Derive target keys deterministically from source keys or stable business IDs so re-running a partially completed migration overwrites cleanly instead of creating duplicates.
- Prefer **copy → verify → switch UI/config → clean up old collection** over in-place destructive moves when live users are active.
- Keep batches bounded (e.g. `limit` / pagination) and check error counts after execution.

## 4. Never commit customer exports or demo resets

- Never commit exported tenant JSON snapshots, PDFs, or database dumps into git.
- One-off data cleanups and resets belong to explicit operator/MCP migrations—never hidden inside application boot code or `useEffect` hooks.
