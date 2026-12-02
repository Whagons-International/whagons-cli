# Skill: Data-Oriented Best Practices (Whagons Lite Principles)

These engineering principles come from Whagons Lite's Data-Oriented Design (DOD) discipline, adapted for TypeScript vertical apps, data modeling, and scripts.

## 1. Model flat, normalized data—never deeply nested blobs

- Store one logical record per key in a bounded collection (e.g. `collection: "projects"`, `key: projectId`), not giant monolithic JSON arrays stuffed into a single `state` document.
- Keep one authoritative representation of each fact. Never duplicate the same mutable entity across multiple collections unless a derived summary has a clear read-latency reason and an explicit rebuild path.
- Keep row shapes uniform and predictable: fixed fields, explicit status enums, and ISO timestamps or integer epoch ms. Avoid dynamic ad-hoc object keys on hot records.

## 2. Cost per row must stay flat—eliminate N+1 loops

- **Never** perform a network/storage read or write inside a per-row loop when a batch or indexed lookup works.
- Load the relevant collection once, index it into a flat `Map` (or typed array for dense numeric IDs) outside the loop, and join in O(1).
- In React components, derive indexed lookups in `useMemo` once per collection snapshot rather than running `.find()` / `.filter()` inside table cell renderers (which turns O(N) into O(N²)).

## 3. Keep hot paths allocation-light

- In table rendering, search/filtering, sorting, and bulk import/export loops:
  - Avoid building temporary objects, spreads (`{ ...row }`), `Object.keys(...)`, or fresh closures per row inside tight loops.
  - Precompute normalized search strings or filter predicates once before scanning rows—not inside every `.filter(row => ...)` callback.
  - Never build composite lookup keys with repeated string concatenation (`a + ":" + b`) inside hot loops when a two-level lookup or packed integer key works.
  - Never `JSON.parse(JSON.stringify(row))` to clone or compare records in render paths.
- Standard `Map`, `Set`, and `.map()`/`.filter()` are completely fine in cold code (settings dialogs, one-shot form submits, small bounded lists like statuses or tabs). Spend discipline where N grows!

## 4. Bound collections and plan for scale from day one

- Partition time-series or archival records with predictable prefixes (`history-2026`, `reportArchives-2026-Q1`) and protect the entire family with one live prefix policy (`history-*`, `reportArchives-*`).
- Keep active working sets small so initial screen render stays fast; move closed/historical data into archive collections rather than loading years of history on boot.
- Keep binary payloads (PDFs, photos, plans) in `verticalFiles` (object storage), NEVER base64-encoded inside `verticalRecords` JSON.

## 5. Small, cohesive modules with zero import cycles

- Colocate private types and helpers with their owner. Split a file only when a responsibility can be understood and tested independently.
- Keep imports strictly one-way (data/domain → hooks/state → views). Never introduce circular imports.
- Prefer plain functions over class hierarchies, getter bags, or forwarding wrappers that add no behavior.
