# WP3 — API Contract Convergence — Implementation Report

Full requirement-by-requirement tracking: the "Work Package 3" section of `PHASE_1_IMPLEMENTATION_TRACKER.md`.
This is the standalone summary deliverable the brief asked for.

## Starting point

WP1 and WP2 (plus the CI follow-up round between them) had already brought the mechanical contract to a
clean state before WP3 began:

```
scripts/verify-api-route-contract.py   → 77 Rust public routes == 77 utoipa operations == 77 OpenAPI
                                          operations; 0 missing, 0 unexpected, 0 operationId mismatches
scripts/audit-public-api-operations.py → 77/77 complete (requests, responses, parameters, security)
tests/route_parity.rs                  → all 77 /v1 paths exist on both routers with identical methods,
                                          modulo 5 explicit, reasoned exceptions (STANDALONE_ONLY/CLUSTER_ONLY)
```

This meant WP3's real work was not "find missing endpoints" (there weren't any) but the harder, less
mechanically-checkable layer section 2/3 of the brief actually describes: **behavioral** parity, where a
route exists identically on both routers but one router's request struct silently accepts a field the
other one drops.

## Changes made

1. **Cluster `/search` now rejects `as_of`/`as_of_log_index` instead of silently ignoring them.**
   `crates/valori-node/src/cluster_server.rs` — added both fields to cluster's `SearchRequest` and a
   400 rejection at the top of `search()` naming the standalone-only capability by name.
2. **Cluster `/v1/vectors/batch_insert` now honors `request_ids` (per-item idempotency).**
   `crates/valori-node/src/cluster_server.rs` — added `request_ids: Option<Vec<Option<String>>>` to
   cluster's local `BatchInsertRequest`, parsed per item via `api::RequestId::parse_hex`, and threaded
   through to each item's own `ClientRequest.request_id` (previously hardcoded to `None`).
3. **Corrected a stale `AGENTS.md` note** claiming `/v1/proof/event-log` and `/v1/timeline` read shard 0's
   log only — re-verified against current code: both already aggregate every shard.
4. **Two new test files**: `crates/valori-node/tests/cluster_as_of_rejection.rs` (3 tests),
   `crates/valori-node/tests/cluster_batch_insert_idempotency.rs` (2 tests).

## Files modified

```
crates/valori-node/src/cluster_server.rs              as_of rejection; request_ids wiring
crates/valori-node/tests/cluster_as_of_rejection.rs    new (3 tests)
crates/valori-node/tests/cluster_batch_insert_idempotency.rs   new (2 tests)
AGENTS.md                                               stale shard-0 note corrected
PHASE_1_IMPLEMENTATION_TRACKER.md                       WP3 section added
```

No change to `crates/valori-node/src/api.rs`, `server.rs`'s public types, `openapi.rs`, or
`api/openapi/valori-v1.yaml` — neither fix touches a utoipa-registered/public-contract type (cluster's
`SearchRequest` and `BatchInsertRequest` are both private structs, never scanned for OpenAPI generation;
only `server.rs` carries `#[utoipa::path]`). The committed OpenAPI contract and generated SDK types are
therefore unchanged and did not need regeneration.

## Security/correctness defects fixed

Both are the same class of bug — a client-supplied field that changes correctness, silently dropped by
one router's struct, with no error and no indication anything was skipped:

1. **Point-in-time search silently became a live-state search on cluster.** A caller doing a historical
   audit (e.g. "what did this record look like before the incident at 14:02 UTC") against a cluster node
   would get back *current* state with a 200 OK and no warning — the worst kind of wrong answer, one that
   looks correct. Now a 400 with an explicit message.
2. **Batch-insert idempotency keys were a no-op on cluster.** A client retrying a batch insert after a
   timeout or connection drop — the exact scenario idempotency keys exist to make safe — would get
   duplicate records on cluster while the identical client code was safe on standalone. Now deduplicates
   identically to standalone and to cluster's own single-record insert path.

## Before / after behavior

| Scenario | Before | After |
|---|---|---|
| `POST /search` (cluster) with `as_of: "2020-01-01T00:00:00Z"` | 200 OK, current-state results, field silently dropped | 400, explicit "not supported in cluster mode" |
| `POST /search` (cluster) with `as_of_log_index: 5` | Same as above | Same as above |
| `POST /v1/vectors/batch_insert` (cluster) with `request_ids: [rid]`, submitted twice | Two distinct records created | Second call returns the first call's record ID, no second write |
| `POST /v1/vectors/batch_insert` (cluster) without `request_ids` | Unaffected | Unaffected (field is optional, default behavior unchanged) |
| Same two scenarios on standalone | Already correct | Unchanged |

## Tests executed

```
cargo fmt --all -- --check                                                  → clean
cargo clippy -p valori-node --all-targets -- -D warnings                    → clean, 0 warnings
cargo test -p valori-node --test cluster_as_of_rejection                    → 3 passed, 0 failed
cargo test -p valori-node --test cluster_batch_insert_idempotency           → 2 passed, 0 failed
cargo test -p valori-node --test route_parity --test api_contract           → 2 + 25 passed, 0 failed
cargo test -p valori-node (full)                                            → 75 test binaries, 0 failed
cargo test -p valori-kernel (full)                                          → 16 passed, 0 failed
python3 scripts/verify-api-route-contract.py                                → 77/77, 0 discrepancies
python3 scripts/audit-public-api-operations.py                              → 77/77 complete, 0 defects
```

## API compatibility impact

- **Additive only.** Both fixes add previously-silently-dropped optional fields to two *private*,
  router-internal structs — no public type, no OpenAPI schema, no SDK-generated type changes. A client
  that was already sending `as_of`/`request_ids` to cluster and getting the old (wrong) silent behavior
  now gets a clear error (as_of) or correct dedup (request_ids) instead — a behavior change, but one that
  replaces a silent-wrong-answer with either an explicit error or the originally-intended-but-never-
  working behavior. No existing client that was *not* sending these fields is affected at all.
- No regeneration of `api/openapi/valori-v1.yaml`, `ui/api-types`, or either SDK was needed — confirmed by
  inspection (neither struct is utoipa-registered) and by re-running the three-way contract check, which
  is unchanged (77/77, same as before this work package).

## Deliverables checklist (against the brief's own "Definition of Done")

- Endpoint completeness inventory — ✅ done via the mechanical tools above (77/77, pre-existing from
  WP1/WP2's work plus the CI follow-up round; no new endpoint needed building)
- Standalone/cluster parity — ✅ route-level parity already complete; two real behavioral gaps found and
  fixed (above); remaining asymmetries confirmed architecturally justified and documented, not faked into
  artificial symmetry
- OpenAPI specification — ✅ unchanged and still accurate (nothing in this work package touched a public
  type); re-verified 77/77 after the fixes
- Capability discovery (`/health`, `/v1/version`) — ✅ verified, not rebuilt: both already report
  `mode`/`version`/`shard_count`/`embed_enabled` via a single shared `HealthResponse` type with
  mode-conditional fields (no separate `/v1/capabilities` endpoint exists or was needed — `reuse existing
  capability structures` per the brief, not build a new discovery service)
- Error contract — ✅ spot-checked via the pre-existing `attach_error_code` middleware (both routers) and
  `every_error_response_carries_a_code_on_both_paths` test; both new fixes use the existing
  `{"error": "..."}` convention and inherit the correct `code` automatically
- Regression tests — ✅ 5 new tests across 2 new files, extending the existing test-file-per-concern
  pattern rather than a new framework
- `WP3_IMPLEMENTATION_REPORT.md` — this document
- Separate WP3-only commit — done (see commit message); zero overlap with WP1/WP2's already-committed diffs

## Remaining blockers / deferred (named, not silently dropped)

1. **`docs/endpoints.md` is substantially stale** (hand-written, pre-dates the generated OpenAPI contract
   becoming the source of truth) — several example payloads no longer match real wire shapes. Flagged as
   technical debt; a full rewrite is a separate, larger effort than WP3's bounded scope.
2. **No mechanical tool catches the "field present on one router's struct, absent on the other's" class of
   bug.** The two real findings in this work package were located by manual inspection of the domains most
   likely to carry independently-defined per-router structs (search, memory, graph, batch-insert) — not an
   exhaustive diff across all 77 operations. A genuine, scoped follow-up: a script that, for every shared
   `operationId`, diffs the standalone handler's deserialize type against the cluster handler's (by field
   name/type, not just route existence) would close this gap mechanically. Not built in WP3 — described
   here as the next, well-defined piece of work rather than attempted partially.
3. **Full line-by-line domain audit not performed** for ingest, community detection, tree-RAG, assertions,
   and index-lifecycle beyond confirming their documented 501s are legitimate — WP3 time was spent on the
   domains judged highest-risk for silent field drift (anything with an independently-defined per-router
   struct) rather than spread thin across all 14 domains the brief lists. Named explicitly per the brief's
   own "do not declare unsupported endpoints implemented" instruction — these domains are not claimed
   fully audited.
4. **`git commit`/push are not blocked in this session** (unlike WP1/WP2's A5 note) — this work package's
   commit was made directly; see the commit itself for the message and file list.
