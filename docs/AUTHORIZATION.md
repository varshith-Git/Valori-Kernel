# Authorization

This document covers collection- and project-level authorization for Valori-Kernel's API keys, written
as part of Phase 1 Work Package 2 ("Collection and Project Authorization"). See
[implementation tracker](phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md) for what changed, why, and the full verification record.

**Before this work package**: `ApiKeyRecord.collection` was accepted at key creation, stored, and
displayed by the list/create API — but nothing on the request path ever checked it. A key minted with a
collection restriction provided zero actual isolation (confirmed independently by both prior audits,
`VALORI_CURRENT_STATE.md` §12 and `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §2 C6).

## Resource hierarchy

```
Organization            (valori-ui only — this repo has no org concept)
  → Project              one valori-node process (standalone) or one Raft cluster
    → Collection         a namespace: a name + dimension/metric/index config
      → Records          vectors + metadata
      → Graph nodes
      → Graph edges
      → Metadata sidecar  (NOT scoped to a collection — see "Known gaps" below)
```

A "Project" here is the whole node/cluster, not a `valori-ui` org/project — this repo has no multi-project
concept of its own outside shared-worker hosting (`VALORI_SHARED_ROOT`), where each hosted project is
already a fully separate `Engine`/`KernelState` instance with its own token (see "Shared-worker hosting"
below) — collection-level authorization *within* one shared-worker project is independent, identical
infrastructure to the standalone case.

## Authentication and authorization flow

1. `auth_guard_v2` (standalone) / `cluster_auth_guard` (cluster) — unchanged middleware — verifies the
   bearer token: a scoped API key (`KeyStore::lookup`), the legacy static `VALORI_AUTH_TOKEN`, or no
   token at all when `VALORI_AUTH_TOKEN` is unset and no keys exist.
2. **New in this work package**: on success, the middleware constructs one `AuthContext` value
   (`ApiKey(Arc<ApiKeyRecord>)`, `LegacyToken`, or `Unauthenticated`) and inserts it into the request's
   axum extensions — `req.extensions_mut().insert(...)` — before calling `next.run(req)`. This is the
   *only* place any `AuthContext::ApiKey` is constructed; a handler never sees anything but the identity
   the middleware actually verified.
3. Every handler that touches a specific collection, or a project-wide resource, extracts
   `Extension(ctx): Extension<AuthContext>` and calls `ctx.authorize_collection(name)` (a specific
   collection), `ctx.authorize_collection_opt(Option<&str>)` (same, when the request's own field is
   optional), or `ctx.authorize_project_wide()` (an operation that spans every collection) — **before**
   touching any state. `AuthContext` and these methods live in `crates/valori-node/src/api_keys.rs`.

`AuthContext::LegacyToken` and `AuthContext::Unauthenticated` are always fully unrestricted — this
preserves every pre-existing deployment's behavior exactly (B3's explicit requirement): a node with no
keys configured, or authenticated via the static token, behaves identically to before this work package.

## API-key scopes

Unchanged from the pre-existing (uncommitted) work this package builds on:

| Scope | Meaning |
|---|---|
| `read_only` | GET-shaped operations only |
| `read_write` | `read_only` + mutating operations |
| `admin` | everything `read_write` can do, plus key management and project-wide operations — **but see below: `admin` scope does not override a collection restriction** |

Orthogonal to scope: `restricted_to_route` (exact `"METHOD /path"` fence), `restricted_to_project_id`
(for shared-worker `x-valori-project-id` fencing), `expires_at`, and revocation (`DELETE /v1/keys/:id`)
— all pre-existing, all independently enforced, all unaffected by this work package.

## Collection authorization

`ApiKeyRecord.collections: Vec<String>` (new in this work package) is the authoritative scope:

- **Empty** — unrestricted. The key may reach any collection its scope tier otherwise permits. This is
  the default for every key created with no `collections`/`collection` field, preserving existing
  behavior exactly.
- **One or more names** — the key may only reach collections in this exact set. `ApiKeyRecord.collection:
  Option<String>` (the pre-existing single-value field) is kept, always in sync with `collections`
  (`Some(c)` ⇔ `collections == [c]`), so the create-key request/response shape most existing callers use
  is unchanged. `POST /v1/keys` additionally accepts `collections: [...]` (plural) directly, which wins
  when both are given — this is what makes "a customer-support application has `products` and
  `customer_data` but not `financial_records`" representable in the data model today (B6), even though
  WP2 does not build the application-runtime/multi-collection-retrieval-planner layer that would consume
  it (explicitly out of scope).

**`admin` scope never overrides a collection restriction.** A key with `scope: admin` and
`collections: ["products"]` can manage keys and perform admin-tier *mutations within `products`*, but
cannot touch `financial_records`, and cannot reach any project-wide operation (snapshot, proof, timeline,
crypto-shred, index rebuild, shard routing) — those require an *unrestricted* key regardless of scope
tier, enforced by `AuthContext::authorize_project_wide()`. This is deliberate: a collection-scoped
credential's whole purpose is to bound what it can reach, and a project-wide operation by definition
touches or exposes every collection.

**A request that omits `collection` entirely** is authorized via `authorize_collection_omitted()` —
equivalent to `authorize_project_wide()`. A collection-scoped key has no implicit default namespace to
fall back to; it must always name a collection in its permitted set.

## Where this is enforced

- **Shared-handler modules** (`crates/valori-node/src/routes/{collections,graph,records,memory}.rs`) —
  each module's internal `resolve()` helper now takes `ctx: &AuthContext` and authorizes the resolved
  collection in the one place every caller already goes through. Adding the check here covers every route
  that dispatches into these shared functions on **both** routers at once (collections create/list/drop;
  graph create-node/create-edge/get-node/delete-node/list-nodes/get-edges/get-subgraph/query; record
  delete/soft-delete; memory upsert/search/consolidate/contradict).
- **`crates/valori-node/src/routes/meta.rs`** — `meta_set`/`meta_get` require an unrestricted key. See
  "Known gaps" below for why.
- **Non-shared handlers** (each router has its own separate implementation): insert, batch-insert,
  search, multi-search, get-record-by-id, update-record-metadata, and GraphRAG are patched individually
  in both `server.rs` and `cluster_server.rs`, using the same `AuthContext` methods.
- **Project-wide/admin handlers**: `authorize_project_wide()` gates, on both routers where the operation
  exists on both: snapshot save/restore, the legacy `/v1/snapshot/download`+`/v1/snapshot/upload`
  download/upload pair, every `/v1/storage/*` object-store endpoint (remote-snapshot listing, upload,
  manifest, restore-from-store, remote-WAL listing, WAL archive, project-data delete), `/v1/proof/*`,
  `/v1/timeline`, the raw WAL stream, crypto-shred/status, index rebuild, and shard routing. (`cluster_
  snapshot_restore`/`cluster_storage_restore` are already an unconditional `501`, so they needed no
  change.) The storage/snapshot-download group was found missing this gate during a later verification
  pass — see `docs/phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md`'s "WP2 follow-up" section for exactly what was missed
  and when it was fixed.
- **Key creation itself** (`POST /v1/keys`, both routers) — `AuthContext::authorize_delegation(&requested_collections)`
  checks the CALLER's own scope before minting a new key: a restricted key may only delegate a non-empty
  subset of its own `collections`, never an unrestricted key and never a collection it doesn't itself
  hold. `/v1/keys` already requires Admin scope at the route level, so this specifically stops a
  collection-scoped *Admin* key from escalating past its own boundary by creating a more broadly-scoped
  replacement for itself.

## Resource-ID authorization (no client-supplied collection name trusted)

For every endpoint addressed by a record/node/edge id (not a collection name), authorization is checked
against the collection the caller's *own request* names — never against a value read back from the
resolved record — and the resolved record's own `namespace_id` is cross-checked against that same
resolved namespace before any data is returned (this cross-check against the stored `namespace_id` on
the record/node itself is pre-existing, unchanged tenant-isolation logic; WP2 adds the authorization check
in front of it, in the same place). This means:
- A caller cannot use ID-guessing to read a record outside their authorized collection, even if they
  correctly guess a valid ID that belongs to a different collection — the existing namespace cross-check
  already 404s a lookup across collection boundaries, and WP2's check now also 403s if the caller isn't
  authorized for whichever collection they claimed, before that lookup even runs.
- Authorization never depends on trusting a claim about *which* collection an already-resolved record
  belongs to; it only depends on the collection the caller explicitly named in the request.

## Multi-collection / batch requests fail closed

`POST /v1/search/multi` (`collections: [...]`) rejects the **whole request** if any named collection is
outside the key's authorized set — never silently drops the unauthorized ones and returns partial
results. Returning partial results would both leak which collections exist and make "forbidden" visually
indistinguishable from "fewer matches than expected."

## Project isolation

- **Shared-worker hosting** (`VALORI_SHARED_ROOT`): each hosted project is a fully separate `Engine`
  instance behind its own token hash (`shared.rs::dispatch`'s `authorized()` check), entirely independent
  of the worker's own admin token (`SharedHost::check_admin`). A project's data token is structurally
  incapable of reaching worker-administration endpoints (`/v1/keys`, `/v1/storage/*`, `/internal/*`,
  export) — confirmed pre-existing, unchanged by this work package, and covered by
  `shared_hosting.rs::shared_data_credentials_cannot_access_worker_administration`. The worker admin
  token is never returned to a customer and is never accepted as a project token (different hash
  comparisons against different secrets entirely).
- **Collection-level authorization** (this work package) is independent, identical infrastructure within
  each shared-worker project's own `Engine` — a restricted key created inside one shared project behaves
  exactly as it would standalone.

## Cluster behavior

API keys are **per-node, never Raft-replicated**:
- A key created via one cluster node's `/v1/keys` is invisible to every other node — it authenticates
  only on the node that created it.
- Revoking a key on one node does **not** revoke it on any other node that already has it.
- **Fixed in this work package**: the real cluster entrypoint (`run_cluster` → `build_cluster_router`)
  previously hardcoded `KeyStore::new(None)` regardless of `VALORI_KEYS_PATH` — every cluster-node key was
  lost on that node's own next restart, strictly worse than "not replicated" (it wasn't even durable on
  the node that created it). It now passes `VALORI_KEYS_PATH` through exactly like the standalone path, so
  a key now survives a restart of the node that created it — it is still not visible to any other node.
- A loud `tracing::warn!` fires at cluster startup stating this plainly and recommending the shared
  `VALORI_AUTH_TOKEN` (identical on every node by construction) for cluster deployments that need
  consistent authentication across all nodes.
- **Deliberately not built**: full Raft-replicated key storage. This would be a new `ClientRequest`
  variant, state-machine changes, and a wire-format consideration — real, bounded-but-nontrivial
  distributed-systems work, and the brief explicitly asks not to build "a large distributed authentication
  subsystem solely for the initial single-VM deployment." The static token remains the only
  cluster-wide-consistent authentication mechanism today.

## Authorization matrix (representative)

| Endpoint | Unrestricted key | Collection-scoped key, authorized collection | Collection-scoped key, other collection | Collection-scoped key, project-wide op |
|---|---|---|---|---|
| Insert/search/delete (named collection) | ✅ | ✅ | ❌ 403 | n/a |
| Collection list | sees all | sees only its own | (filtered out, not an error) | n/a |
| Collection create/drop | ✅ (if scope permits) | ❌ 403 (always — collection lifecycle is project-wide) | ❌ 403 | ❌ 403 |
| Graph node/edge create, read, traverse | ✅ | ✅ | ❌ 403 | n/a |
| GraphRAG | ✅ | ✅ | ❌ 403 | n/a |
| Memory upsert/search/consolidate/contradict | ✅ | ✅ | ❌ 403 | n/a |
| `/v1/memory/meta/{set,get}` | ✅ | ❌ 403 (no collection concept exists to authorize against — see "Known gaps") | ❌ 403 | ❌ 403 |
| Snapshot save/restore, `/v1/proof/*`, `/v1/timeline`, WAL stream, crypto-shred/status, index rebuild, shard routing | ✅ (if scope permits) | ❌ 403 | ❌ 403 | ❌ 403 |

## Supported vs. unsupported

**Supported**: single-collection-at-a-time scoping (one or more named collections per key); project-wide
unrestricted keys; the pre-existing scope tiers, route/project fencing, expiry, revocation; fail-closed
multi-collection batch requests; resource-ID requests authorized against the caller's own claimed
collection with the pre-existing namespace cross-check still in force.

**Explicitly not supported / out of scope for this work package** (named, not silently dropped):
- Application-specific or agent-specific credentials (the brief names this out of scope for WP2).
- A multi-collection *retrieval planner* or *application runtime* that consumes the `collections: Vec<String>`
  scope to serve a single logical application across several collections — the data model supports it
  (B6); the runtime that would use it does not exist yet.
- Raft-replicated API keys (see "Cluster behavior").
- Per-collection "admin" as a scope tier distinct from project-admin — today a key is Admin project-wide
  or not Admin at all; collection restriction is an orthogonal, separate axis, not a finer-grained scope
  level.

## Local vs. cloud authentication

Unchanged, explicitly preserved per B3: a node with `VALORI_AUTH_TOKEN` unset and no keys configured
serves every request as `AuthContext::Unauthenticated` — fully unrestricted, matching
`docs/THREAT_MODEL.md`'s documented local-dev/embedded posture exactly. This repository has no SaaS
control plane (`valori-ui` is the separate repo for that) — nothing here enforces that a Cloud-hosted
deployment actually sets `VALORI_AUTH_TOKEN` or configures keys; that is an operational requirement on the
provisioner, not something Valori-Kernel's own code can check for itself.

## Remaining limitations

1. **Collection scoping matches by name, not by a stable namespace id.** This extends the pre-existing
   (uncommitted) `ApiKeyRecord.collection: Option<String>` design — a name-based field — rather than
   introducing a new ID-based one, per B1's "preserve existing user changes" and because resolving a name
   to an id at key-creation time would break the ability to pre-create a key for a collection that doesn't
   exist yet. The consequence, named directly by B3 and locked in by
   `collection_authorization.rs::name_based_scoping_reattaches_to_a_same_named_collection_after_drop_and_recreate`:
   if an operator drops a collection and later creates an unrelated new collection with the *same name*,
   a key that was scoped to the old collection by name transparently regains access to the new one (the
   underlying namespace id is never reused by `CollectionRegistry::create`, but enforcement never looks at
   it). A future fix would resolve and pin each permitted name to its namespace id at first successful
   use, falling back to name-matching only for a name that doesn't exist yet.
2. **`/v1/memory/meta/{set,get}` cannot be scoped to a collection at all** — the underlying metadata store
   (`KernelState.meta`/`Engine.metadata`) is a single flat, project-wide map keyed by an opaque
   `target_id` string, with no namespace partition anywhere in its implementation to check a caller's
   permitted collections against. Gating it behind `authorize_project_wide()` is a real, intentional
   fail-closed choice (a collection-scoped key cannot use these endpoints at all today), not a guess at
   partial authorization that could be wrong.
3. **A handful of cluster-only admin endpoints remain ungated**: `cluster_shred_key`,
   `cluster_crypto_status`, `cluster_index_config`/`cluster_index_rebuild`, `cluster_shard_routing`,
   `get_operation_by_id`/`get_operation_execution`, and assertions-verification-by-id were not given
   `authorize_project_wide()` on the cluster router (the standalone equivalents all were, and the
   cluster snapshot/storage/proof/timeline surface was fixed in the WP2 follow-up pass — see
   `docs/phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md`). None of these leak collection-scoped data to an *unrestricted*
   key (already Admin-gated); the gap is specifically a collection-scoped Admin key on the cluster path.
4. **Cluster API keys remain per-node** (see "Cluster behavior") — durability within one node is fixed;
   cross-node replication is not.
