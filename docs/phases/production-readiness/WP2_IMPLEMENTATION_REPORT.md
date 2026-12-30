# WP2 — Collection and Project Authorization — Implementation Report

Full design, authorization matrix, and remaining limitations: `docs/AUTHORIZATION.md`.
Full work-package tracking (requirements → implementation → verification, item by item): the "Work
Package 2" section of `PHASE_1_IMPLEMENTATION_TRACKER.md`. This report is the requested standalone
summary for review.

**Addendum — targeted verification of 8 named privilege boundaries (post-review follow-up):** a
follow-up pass explicitly re-verified "read-only cannot insert/update/delete/mutate-graph",
"read-write cannot do admin ops", "collection-scoped cannot export unrestricted project data",
"ordinary credentials cannot create more-privileged credentials", and "customer credentials cannot
reach internal worker endpoints." The first and last were already covered by existing tests and
reconfirmed; the middle six found two real gaps that are now fixed and covered by
`crates/valori-node/tests/credential_privilege_verification.rs` (6 new tests):
- **Export gap**: `authorize_project_wide()` was missing from the legacy `/v1/snapshot`
  (download/upload) routes and all seven `/v1/storage/*` object-store endpoints
  (`list_remote_snapshots`, `upload_snapshot_to_store`, `get_manifest`, `restore_from_store`,
  `list_remote_wal`, `archive_wal_segment`, `delete_project_data`) on **both** routers — a
  collection-scoped Admin key could read or overwrite the whole project through these. Fixed.
- **Privilege-escalation gap**: `POST /v1/keys` (both routers) never checked the caller's own
  `AuthContext` before minting a new key, so a collection-scoped key could create an unrestricted
  one. Fixed with a new `AuthContext::authorize_delegation()` check: a restricted caller may only
  delegate a subset of its own collections, never broaden scope.

This narrows "Remaining blockers" item 2 below to the cluster-only admin endpoints that still lack
the gate (crypto-shred/status, index rebuild/config, shard routing, operations-by-id,
assertions-by-id) — the storage/snapshot export surface is now fixed on both routers.

## Changes made

1. **`AuthContext`** (`crates/valori-node/src/api_keys.rs`) — a new enum
   (`ApiKey(Arc<ApiKeyRecord>) | LegacyToken | Unauthenticated`) carrying the verified identity from the
   auth middleware to every handler that needs it, with `authorize_collection`, `authorize_collection_omitted`,
   `authorize_project_wide`, and `authorize_collection_opt` methods.
2. **`ApiKeyRecord.collections: Vec<String>`** — new authoritative multi-collection scope field, kept in
   sync with the pre-existing `collection: Option<String>` single-value field. `POST /v1/keys` accepts
   `collections: [...]` directly (preferred) or the pre-existing singular `collection` (still works
   unchanged).
3. **Both auth-guard middlewares** (`auth_guard_v2` in `server.rs`, `cluster_auth_guard` in
   `cluster_server.rs`) now construct one `AuthContext` per request and insert it into axum request
   extensions — the only place either variant is ever constructed.
4. **Collection-scoping enforcement** added across: collection create/list/drop; vector insert/batch-
   insert/search/multi-search/get-by-id/update-metadata/delete/soft-delete; graph node/edge create, read,
   delete, list, subgraph, G1.1 query; memory upsert/search/consolidate/contradict; GraphRAG. Both
   standalone and cluster routers.
5. **Project-wide gating** (`authorize_project_wide()`, requires an unrestricted key regardless of scope
   tier) added to: snapshot save/restore, `/v1/proof/*`, `/v1/timeline`, the raw WAL stream,
   `/v1/memory/meta/{set,get}`, crypto-shred/status, index rebuild, shard routing — standalone fully;
   cluster for snapshot save, state/event-log proof, latest/by-id receipt, and timeline (see "Remaining
   blockers").
6. **`EngineError::Forbidden`** — new variant mapping to the pre-existing `ErrorCode::Forbidden` (which
   existed in the wire contract already but no `EngineError` path reached it before).
7. **`CollectionRegistry::name_for`** — new reverse lookup (namespace id → name), added for B5's
   resource-ID-authorization need to resolve "which collection does this id actually belong to."
8. **Cluster API-key durability fix** — `build_cluster_router` previously hardcoded `KeyStore::new(None)`;
   now passes `VALORI_KEYS_PATH` through like standalone, so a cluster-node key survives a restart of the
   node that created it (it is still invisible to other nodes — unchanged, documented).
9. **New tests**: `crates/valori-node/tests/collection_authorization.rs` (10 tests).
10. **New docs**: `docs/AUTHORIZATION.md`.

## Files modified

```
crates/valori-node/src/api_keys.rs          AuthContext, collections field, create() signature
crates/valori-node/src/server.rs            auth-guard wiring + ~25 handler-level authorization checks
crates/valori-node/src/cluster_server.rs    auth-guard wiring + ~20 handler-level authorization checks
crates/valori-node/src/capabilities.rs      (WP1 carryover only — not touched again in WP2)
crates/valori-node/src/error_codes.rs       forbidden() helper
crates/valori-node/src/routes/collections.rs   resolve()/list/drop authorization
crates/valori-node/src/routes/graph.rs         resolve() authorization (covers 8 shared handlers)
crates/valori-node/src/routes/records.rs       resolve() authorization (delete/soft-delete)
crates/valori-node/src/routes/memory.rs        resolve() authorization (4 shared handlers)
crates/valori-node/src/routes/meta.rs          project-wide gate
crates/valori-engine/src/error.rs           new EngineError::Forbidden variant
crates/valori-metadata/src/collection.rs    new CollectionRegistry::name_for
crates/valori-node/tests/collection_authorization.rs   new (10 tests)
docs/AUTHORIZATION.md                       new
PHASE_1_IMPLEMENTATION_TRACKER.md           WP2 section added
```

`server.rs`/`cluster_server.rs`/`api_keys.rs` already carried pre-existing uncommitted API-key work
before this task started (per B1's instruction to build on it, not avoid it) — WP2's diff in these three
files is interleaved with that work, not separable from it. See the tracker's "Commit-readiness note."

## Security defects fixed

1. **Collection-scoped API keys enforced nothing, anywhere, on any path** (the central finding of both
   prior audits) — now enforced across every collection-taking endpoint on both routers.
2. **A collection-scoped Admin key could reach every project-wide operation** (snapshot, proof, timeline,
   crypto-shred, etc.) exactly like an unrestricted Admin key, since nothing distinguished them — now
   blocked via `authorize_project_wide()`.
3. **Record/node-ID requests trusted the caller's collection claim without any authorization check** —
   now authorized against the caller's own claim before the pre-existing namespace cross-check runs.
4. **`CreateKeyRequest` silently dropped the new `collections` field** (found by this work package's own
   test suite, fixed before merge — see "Tests executed" below) — would have shipped every "restricted"
   key as unrestricted had the tests not caught it.
5. **Cluster API keys were not durable on the node that created them** (hardcoded `KeyStore::new(None)`),
   strictly worse than the already-documented "not replicated across nodes" limitation.

## Before / after behavior

| Scenario | Before | After |
|---|---|---|
| Key scoped to `collections: ["products"]` tries to insert into `financial_records` | 200 OK (no check existed) | 403 Forbidden |
| Same key lists collections | Sees every collection, including unauthorized ones | Sees only `products` |
| Same key (Admin scope) calls `POST /v1/snapshot/save` | 200 OK | 403 Forbidden |
| Multi-search naming one authorized + one unauthorized collection | Returned partial/merged results | 403 Forbidden for the whole request |
| Unrestricted key / legacy token / no-auth-configured | Full access | Unchanged — full access (explicitly preserved) |
| Cluster node restarts after a key was created via its `/v1/keys` | Key gone (hardcoded `None` path) | Key persists (same as standalone), still node-local only |

## Tests executed

```
cargo fmt --all -- --check                                                    → clean
cargo clippy -p valori-node -p valori-engine -p valori-metadata \
  --all-targets -- -D warnings                                                → clean, 0 warnings
cargo test -p valori-node --test collection_authorization                     → 10 passed, 0 failed
cargo test -p valori-node --test route_parity --test api_contract             → 2 + 25 passed, 0 failed
cargo test -p valori-node (full suite, every test binary)                     → 0 failed
cargo test -p valori-kernel -p valori-engine -p valori-metadata -p valori-storage (full) → 0 failed
```

## Test results

All green. The new `collection_authorization.rs` suite's first run failed 9/10 tests — not because the
authorization logic was wrong, but because `CreateKeyRequest` had no `collections` field, so every
"restricted" key in the test was silently created unrestricted. Fixing that (adding the field to both
routers' request structs and `KeyStore::create`) brought it to 10/10. This is recorded here because it's
exactly the class of gap a less adversarial test suite (or manual testing against only the happy path)
would have missed — the enforcement code was correct from the start; the request plumbing in front of it
was not.

## API compatibility impact

- **Additive, not breaking**: `collections: Option<Vec<String>>` on `POST /v1/keys`'s request body;
  `collections: Vec<String>` added to the create/list response bodies alongside the pre-existing
  `collection: Option<String>` (kept, unchanged). Any existing caller that only ever used `collection`
  continues to work identically.
- **New error code surfaced more often**: `ErrorCode::Forbidden` ("forbidden") already existed in the
  committed OpenAPI contract (used by the auth middleware's own scope/route/project checks) — it is now
  also returned by every endpoint this work package added a collection-authorization check to. No new
  enum value was added to the wire contract itself.
- **Not done**: regenerating `ui/api-types/src/valori-v1.ts` via `scripts/generate-api-types.sh`. The
  Rust-side `utoipa` annotations were not updated for the new `collections` field, so the OpenAPI YAML
  itself was not regenerated either. **This should happen before any TypeScript consumer relies on the
  new field.**
- Python SDK (`python/valoricore/remote.py`) was not updated to expose `collections` on its key-management
  wrapper — it already passes through arbitrary kwargs for key creation in most versions, but this was
  not specifically verified in this pass.

## Remaining blockers / follow-ups (named explicitly, not silently dropped)

1. **Resolved** — WP1 and WP2 are now committed as separate commits; see the addendum above for the
   follow-up round that landed alongside WP2.
2. **Cluster admin-endpoint coverage gap (narrowed by the addendum above)**: crypto-shred/status,
   index rebuild/config, shard routing, operations-by-id, assertions-by-id were not given the
   `authorize_project_wide()` gate on the **cluster** router (the standalone equivalents all were, and
   the remote snapshot/WAL listing + project-data-delete endpoints are now fixed on both routers per
   the addendum). None of these leak collection-scoped data to an unrestricted key (unaffected); the
   gap is that a collection-scoped *Admin* key is not yet blocked from them specifically on the
   cluster path.
3. **OpenAPI/TypeScript regeneration** — see "API compatibility impact."
4. **Name-based (not stable-ID-based) collection scoping** — documented and locked in by a test
   (`name_based_scoping_reattaches_to_a_same_named_collection_after_drop_and_recreate`), not fixed. See
   `docs/AUTHORIZATION.md` Remaining limitation #1 for the real fix shape.
5. **`/v1/memory/meta/*` has no per-collection authorization at all** — gated project-wide as the only
   safe option given the underlying flat metadata store, not a partial fix. See
   `docs/AUTHORIZATION.md` Remaining limitation #2.
6. **Cluster-specific collection-authorization regression tests** were not added — the new test suite is
   standalone-only (matching the pre-existing `api_keys.rs` test file's own scope).
7. **Full Raft-replicated API keys** remain unbuilt — explicitly out of scope per the brief ("do not
   introduce a large distributed authentication subsystem"); the durability fix (item 8 in "Changes made")
   is the bounded improvement that was in scope.

## Definition-of-done check (against the brief's own list)

- Project boundaries enforced — ✅ (shared-worker, pre-existing, verified; not re-architected)
- Collection restrictions enforced — ✅ (this work package's core deliverable)
- Record and graph IDs cannot bypass authorization — ✅ (B5, tested)
- All relevant retrieval and mutation paths enforce permissions — ✅ for collections/vectors/graph/memory;
  ⚠️ partial for cluster-side admin endpoints (item 2 above)
- Direct node access cannot bypass protections — ✅ (tested)
- Administrative endpoints appropriately restricted — ✅ standalone; ⚠️ partial cluster (item 2)
- Unsupported authorization combinations fail safely — ✅ (`/v1/memory/meta/*` fails closed, not partial)
- Existing database functionality remains compatible — ✅ (full regression suite green, zero new failures)
- Relevant regression tests pass — ✅ (10/10 new, 0 regressions across ~90 existing test binaries)
