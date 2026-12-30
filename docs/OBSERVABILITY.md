# Observability

This document describes the metrics, logging, statistics API, and health/readiness surfaces
`valori-node` exposes today, and the semantics behind each one. It is written as of **Phase 3** of the
observability initiative ("readiness, authenticated statistics and tenant isolation"), building on
Phase 1 ("repair existing instrumentation"), Phase 1.5 ("verification"), and Phase 2 ("secure metrics
exposure and database performance instrumentation" — private metrics listener, HTTP/vector/graph/index
instrumentation, lock contention, count-shaped histogram buckets). Phase 3 adds: `GET /ready`
(standalone + cluster); an authenticated, versioned statistics API (`GET /v1/stats`,
`GET /v1/namespaces/{name}/stats`) with per-credential tenant isolation; exact O(n)-in-collection-size
storage accounting (logical vector + metadata bytes) with no fabricated estimates; and a review of five
specific Phase 2 follow-up items (see "Phase 2 follow-up review" below). Dashboards, a Docker Compose
monitoring profile, Grafana, alert rules, and OpenTelemetry are **not** covered here; they remain out of
scope for this initiative so far.

**Scope note, same spirit as `docs/DURABILITY.md`:** this document states exactly what each metric means
and when it fires — not what a future dashboard should show. If a metric's semantics are unclear from its
Prometheus `HELP` text and this document together, that is a documentation bug; file it as one.

## Architecture

- **Logging**: `tracing` + `tracing-subscriber` (`RUST_LOG`, default `valori_node=debug,tower_http=debug`).
- **Metrics**: the `metrics` facade crate, with `metrics-exporter-prometheus` as the one and only
  recorder, installed once at startup (`telemetry::init_telemetry()`,
  `crates/valori-node/src/telemetry.rs`). No new observability framework was introduced at any point in
  this initiative — every phase wires up or corrects metrics on top of this same stack.
- **Exposition**: `GET /metrics` on the main data-plane router (both standalone and cluster), **unless**
  the private metrics listener is enabled (`VALORI_METRICS_ENABLED=1`), in which case it is reachable
  only on the separate listener — see "Private metrics listener" below. Renders the Prometheus text
  format via `telemetry::get_metrics()`.
- **HTTP request instrumentation**: `crates/valori-node/src/http_metrics.rs` — one middleware, applied to
  both routers, recording every request's method/matched-route/status-class, duration, and in-flight
  count. See "HTTP request instrumentation" below.
- **Process metrics**: `crates/valori-node/src/process_metrics.rs` samples this process's own RSS,
  virtual memory, and CPU% every 10 seconds via `sysinfo`, independent of request traffic.

## Metric catalog

### Logical commit path (`EventCommitter` — `valori-storage`)

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_events_committed_total` | counter | — | Once per `KernelEvent` that reaches `commit_event_ns` or `commit_batch_ns` successfully (shadow-apply passed, live-apply succeeded, entry buffered/written). **Not** incremented on a rejected event (duplicate id, dimension mismatch, etc.) — nothing was committed. |
| `valori_event_commit_duration_seconds` | histogram | — | Once per `commit_event_ns` call (single-event path only), covering shadow apply + live apply + buffer + the inline fsync if the write buffer happens to fill on this call. **Deliberately excludes `commit_batch_ns`** — a batch always fsyncs immediately regardless of `VALORI_WAL_FLUSH_EVERY` and has a different latency shape; mixing the two into one histogram would make its buckets mean two different things depending on the caller. `commit_batch_ns`'s events are still counted in `valori_events_committed_total` above. |

### Physical WAL durability path (`EventLogWriter` — `valori-storage`)

This is the layer that actually calls `fsync(2)`. It is intentionally a separate set of metrics from the
logical counter above, because the two are **not** 1:1 under `VALORI_WAL_FLUSH_EVERY > 1` — see
`docs/DURABILITY.md`'s "Opt-in batching" section for the durability tradeoff this setting makes. This was
the specific "N committed events must not report N fsyncs" correctness requirement for Phase 1.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_wal_fsync_total` | counter | — | Once per actual `fsync(2)` syscall against the live WAL segment (centralized in `EventLogWriter::sync_now`, the single place every commit/flush path funnels through — `commit_event_ns`'s inline flush, `commit_batch_ns`, `flush_log`, and `Drop` all count through here, so none of them need their own bookkeeping). Under the default `VALORI_WAL_FLUSH_EVERY=1` this tracks `valori_events_committed_total` 1:1. Under an operator's explicit batching opt-in, it is correctly **lower** — e.g. 3 buffered single-event commits followed by one `flush_pending()` add 3 to `valori_events_committed_total` and exactly **1** to this counter. |
| `valori_wal_fsync_duration_seconds` | histogram | — | Same call sites as above — one sample per actual fsync, not per committed event. |
| `valori_wal_fsync_failures_total` | counter | — | An `fsync(2)` call returned an I/O error. |
| `valori_wal_write_failures_total` | counter | — | A failure on the write-*before*-fsync path: entry serialization (`encode_entry`) or the `write(2)`/buffer-flush step, distinct from an fsync failure proper. |

`valori_wal_fsync_total`/`_duration_seconds` deliberately **exclude** the `fsync` calls inside
`EventLogWriter::rotate()` (segment rollover). Rotation is an administrative operation, not a commit
durability event, and folding it in would make this counter no longer correspond to "how many times did
a commit/flush physically sync" — which is exactly what `VALORI_WAL_FLUSH_EVERY` tuning is reasoned about
against.

### Recovery / replay

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_replay_duration_seconds` | histogram | — | A successful `recover_from_event_log` call — the **canonical event-log recovery path** (see `docs/architecture/layers.md` / `bootstrap.rs`'s priority order: event log first, snapshot as cache, WAL-only as legacy fallback). |
| `valori_replay_failures_total` | counter | — | `recover_from_event_log` returned an error (malformed/truncated header, broken hash chain, or a rejected event during replay). The function's returned `Result` is unchanged by this instrumentation — the metric is a side effect, not a behavior change. |
| `valori_wal_replay_duration_seconds` | histogram | — | The **legacy WAL-only fallback** path (`valori-state`'s `bootstrap::replay_wal`), used only when a deployment has no event log configured. This metric already existed before Phase 1; it was simply undocumented (no `describe_histogram!` call, so `/metrics` rendered it with no `HELP`/`TYPE` line). A given node restart uses exactly one of this metric or `valori_replay_duration_seconds`, never both, depending on which persistence mode it's running. |

### Snapshots

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_snapshot_size_bytes` | gauge | — | The size, in bytes, of the most recently **successfully** written snapshot — whichever happened last: a local-disk save (`Engine::save_snapshot`, used by both the periodic `VALORI_SNAPSHOT_INTERVAL` autosave and the manual `POST /v1/snapshot/save` HTTP route) or an object-store upload (`server.rs`'s `/v1/storage/snapshots/upload`-style handlers, both routers). Read via a single `fs::metadata()` stat of the file just renamed into place — not a scan — and only reached after the write+rename has already succeeded, so a failed save never overwrites this gauge with a misleading size. |
| `valori_snapshot_duration_seconds` | histogram | — | Wall-clock time of a full object-store snapshot operation (encode, upload, and prune). Pre-existing; documented here for the first time. |

Both routers' `/v1/snapshot/save` handlers run the write through the same planner task,
`TaskKind::SnapshotArtifact` (`valori-effect/src/tasks/snapshot.rs`), which calls
`ctx.capabilities.kernel.save_snapshot(shard_id, path)` — a capability trait implemented once per router
in `valori-node/src/capabilities.rs`.

- **Standalone's** implementation (`capabilities.rs:~290`) calls `Engine::save_snapshot`, which now gauges
  `valori_snapshot_size_bytes` after a successful write+rename (Phase 1). This covers both the manual
  `POST /v1/snapshot/save` route and the periodic `VALORI_SNAPSHOT_INTERVAL` autosave task, since both go
  through the same function.
- **Cluster's** implementation (`capabilities.rs:~1185`) does **not** write a snapshot to local disk at
  all: it clones the shard's `KernelState` and returns its BLAKE3 hash, and nothing else. There is no
  file write, no path, no size to gauge.

**Phase 1.5 correction:** Phase 1's report characterized this as "the cluster local-disk save path has no
size gauge" — a parity gap to close with instrumentation. Re-inspecting the actual cluster
`save_snapshot` implementation (required before touching anything, per this phase's brief) shows that
framing was wrong: there is no cluster-mode local-disk snapshot *write* reachable via this HTTP path to
attach a gauge to, so Phase 1.5 added none — a gauge with no write behind it would misreport. Cluster-mode
durability instead comes from the per-shard BLAKE3-chained audit log (`events-shardN.log`) plus, where
configured, the genuinely file-writing **object-store** upload path (`POST
/v1/storage/snapshots/upload`, `cluster_server.rs:~7154`), which already has its own
`valori_snapshot_size_bytes` gauge and is unaffected by this finding. Whether cluster mode should also
gain a `/v1/snapshot/save`-triggered local-disk write is a product/durability decision, not an
observability one — deepened further in "Architecture investigations" §A below (Phase 2's own
investigation into this exact endpoint), flagged under "Phase 3 prerequisites," not implemented here
(this phase's brief: "do not modify snapshot persistence... semantics").

### Proof / receipt endpoints

`generated` and `served` are deliberately separate counters, because the two proof-adjacent endpoint
families do genuinely different work:

- **Generated** (`GET /v1/proof/state`, `GET /v1/proof/event-log`, `GET /v1/cluster/proof`): every call
  computes a fresh BLAKE3 hash — over the live `KernelState` (an O(n)-in-record-count scan,
  `hash_state_blake3`) or by reading and hashing the entire event-log file from disk
  (`compute_event_log_hash`). Nothing is cached; "generated" means exactly that.
- **Served** (`GET /v1/proof/receipt`, `GET /v1/proof/receipt/:id`): reads an already-assembled receipt
  back from the in-process `ReceiptStore` — no recomputation at all.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_proofs_generated_total` | counter | `kind` ∈ {`state`, `event_log`} | A fresh hash was actually computed and returned 200. For the multi-shard cluster `event_log_proof` endpoint, incremented once **per shard successfully hashed**, not once per request — a partial per-shard failure doesn't inflate or hide the count of shards that did succeed. |
| `valori_proofs_served_total` | counter | `kind` = `receipt` | A receipt was found in the `ReceiptStore` and returned 200. **Never** incremented on a 404 (no receipt available / unknown id) or a 403 — nothing was served. |

`valori_proof_generation_failures_total` was considered for Phase 1 and deliberately **not**
implemented: there is no genuine failure path to observe without fabricating one.
`hash_state_blake3`/`cluster_proof`'s hash computation are infallible (`[u8; 32]`, no `Result`); the one
real failure mode in this family — "event log not configured" on `/v1/proof/event-log` — is a
precondition/validation failure (the caller asked for something that isn't enabled), not a proof that was
attempted and failed, so counting it as a generation failure would be misleading in the opposite
direction from the bug this metric family exists to avoid.

### Collections

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_collections` | gauge | — | The current number of registered collections (including the implicit `default` namespace), refreshed on every `GET /health` and `GET /metrics` call via `Engine::update_prometheus_metrics()` — O(1), reads `self.namespaces.map.len()`, never a scan. |

**Phase 1 fix:** this gauge's actual emission previously used the name `valori_collections_total`, while
`telemetry.rs`'s `describe_gauge!` call registered help text for `valori_collections` (no `_total`) — the
two had drifted apart, so `/metrics` rendered a sample with no matching `HELP`/`TYPE` line. The existing
regression test only checked `text.contains("valori_collections")`, which passed against either spelling
(`valori_collections_total` contains `valori_collections` as a substring) and so never caught the drift.
Fixed by renaming the emission to match the description — `valori_collections` is the current-state gauge
name, full stop; the test was tightened to an exact `# TYPE valori_collections gauge` check so a
reintroduction of the `_total` spelling fails it again.

**Compatibility note (Phase 1.5 migration record) — `valori_collections_total` → `valori_collections`:**
this is a **breaking rename**, not an additive change. Any external Prometheus scrape config, alert rule,
or dashboard panel built against the old (buggy) name `valori_collections_total` will stop matching after
this change — the old series name no longer appears in `/metrics` output at all. **No legacy alias was
added**, per this phase's explicit instruction not to add one "unless a concrete consumer requires it" —
but the absence of a dashboard *inside this repository* is not proof no external consumer exists; it is
only proof none is checked into this codebase. If an operator has a standing scrape config or dashboard
referencing `valori_collections_total`, it must be updated to `valori_collections` (same gauge semantics,
current collection count, no label) when upgrading past this change. No other metric in this phase's
scope was renamed; the proof-metric split (`valori_proofs_generated_total`/`valori_proofs_served_total`
below) is additive — the pre-existing `valori_proofs_generated_total` name and its `kind` label values are
unchanged, a second metric name was added alongside it, so nothing that scraped the old name stops
matching.

### Graph / cluster ANN index lifecycle

Unchanged by Phase 1 — verified, not modified, and documented here for completeness:

| Metric | Type | Labels |
|---|---|---|
| `valori_graph_node_create_total`, `valori_graph_edge_create_total` | counter | none |
| `valori_graphrag_total`, `valori_graph_rerank_total` | counter | none |
| `valori_cluster_ann_build_started_total` / `_completed_total` / `_failed_total` | counter | `collection`, `index_type` |
| `valori_cluster_ann_build_duration_seconds` | histogram | `collection` |
| `valori_cluster_ann_generation_active` | gauge | `collection` |
| `valori_cluster_ann_stale_activation_skipped_total`, `valori_cluster_ann_search_fallback_total` | counter | `collection` |

**Cardinality correction to the Phase 0 audit:** the Phase 0 audit (performed against a different branch)
flagged the `collection` label on the cluster ANN metrics and the graph-create counters as an unbounded,
customer-controlled cardinality risk, and the Phase 1 brief granted explicit approval to remove it.
Re-inspecting the actual code on `main` before making that change (as the brief itself required) shows
this was **not accurate**: `collection` is `namespace_id.to_string()` — the internal `u16` collection
identifier — never the raw, customer-chosen collection name string. `index_type` is a closed 3-value enum
(`hnsw`/`ivf`/`bq`). The `routes/graph.rs` node/edge-create counters carry **no labels at all**. A
repo-wide grep of every `metrics::{counter,gauge,histogram,increment_counter}!` call site with a label
(`cluster_server.rs`'s ANN metrics and `cluster.rs`'s Raft `shard` label, which is likewise a small
operator-configured integer, not a customer value) confirms there is no unbounded, customer-controlled
label anywhere in this codebase today. **No label was removed in Phase 1** — there was nothing to fix.
`valori-node/tests/observability_metrics.rs` adds a regression guard: it creates 25 distinctly-named
collections and asserts none of those names appear anywhere in rendered `/metrics` output, so a future
change that *did* introduce a name-based label would fail this test.

**Phase 1.5 cardinality budget — a hard bound, not just "it's a u16":** Phase 1.5's brief correctly
pointed out that "bounded by a u16" alone is insufficient — a label can still be unbounded in practice if
ids are reused unboundedly or never released. Re-inspecting `CollectionRegistry` (`valori-metadata/src/
collection.rs`) resolves this precisely:

- `CollectionRegistry::create`'s `next_id` field **only ever increments**; `CollectionRegistry::drop`
  removes the name→id mapping and the id's `configs`/`index_kind` entries, but never decrements or
  recycles `next_id`. **Namespace ids are never reused**, including after a collection is dropped.
- `create` refuses once `next_id >= MAX_COLLECTIONS` (1024, same constant as `valori_kernel::types::id::
  MAX_NAMESPACES`). This is a hard cap on **collections ever created in a project's lifetime**, deleted
  ones included — not merely a concurrent-collection limit. A project that creates and drops 1024
  collections one at a time cannot create a 1025th, ever, regardless of how many are currently live.
- Consequently, **any metric family labeled by `namespace_id` has an exact, provable upper bound of 1024
  distinct label values for the entire lifetime of a project** — this is not an estimate, it is the same
  limit the system already enforces for collection creation itself, so metric cardinality can never
  exceed a cap the database already has independent of metrics.
- `metrics-exporter-prometheus` 0.12's `PrometheusRecorder` has no API this codebase calls to deregister a
  series, so a dropped collection's prior series values (e.g. `valori_cluster_ann_build_started_total
  {collection="5",index_type="hnsw"}`) **do stay registered** for the life of the process. This is the
  one real, disclosed limitation: metric memory for this family is bounded by the 1024-collection cap, not
  by the number of *currently live* collections — a project that churns through its full 1024-collection
  lifetime allocation leaves all 1024 (× up to 4 `index_type` values × a handful of metric names) series
  registered even if only a few collections are live at any moment. See the budget table below.

**Cardinality budget by metric family** (per project, worst case = the full 1024-collection lifetime
allocation has been used):

| Metric family | Labels | Distinct label combinations (hard max) | Series (counters/gauges: 1 per combo; histograms: + bucket count) |
|---|---|---|---|
| `valori_collections` | none | 1 | 1 (single gauge regardless of collection count — verified below) |
| `valori_cluster_ann_build_started_total` / `_completed_total` / `_failed_total` | `collection` (≤1024), `index_type` (≤4) | ≤4096 | ≤4096 each |
| `valori_cluster_ann_build_duration_seconds` | `collection` | ≤1024 | ≤1024 × (16 buckets + `_sum` + `_count`) ≈ 18k samples max |
| `valori_cluster_ann_generation_active` | `collection` | ≤1024 | ≤1024 |
| `valori_cluster_ann_stale_activation_skipped_total`, `valori_cluster_ann_search_fallback_total` | `collection` | ≤1024 | ≤1024 each |
| `valori_graph_node_create_total`, `valori_graph_edge_create_total` | none | 1 | 1 each |
| `valori_proofs_generated_total`, `valori_proofs_served_total` | `kind` (closed, ≤2) | ≤2 | ≤2 each |
| `valori_raft_*` | `shard` (operator-configured, small) | `VALORI_SHARD_COUNT` | same |
| `valori_http_requests_total`, `valori_http_request_duration_seconds` | `method` (≤9 HTTP methods in practice), `route` (≤ number of registered routes + 1 for `"unmatched"` — a fixed count, around 100 in this codebase today), `status_class` (4: 2xx/3xx/4xx/5xx) | ≤~3600 | ≤3600 each — measured, not just reasoned: 50 distinct garbage paths collapse to 1 `unmatched` series (`http_metrics.rs` test) |
| `valori_vector_operations_total`, `valori_vector_operation_duration_seconds` | `operation` (5), `outcome` (2) | ≤10 | ≤10 each |
| `valori_vector_inserted_records_total`, `valori_vector_deleted_records_total`, `valori_vector_batch_size`, `valori_vector_search_result_count` | none | 1 | 1 each |
| `valori_graph_operations_total`, `valori_graph_operation_duration_seconds` | `operation` (4), `outcome` (2) | ≤8 | ≤8 each |
| `valori_index_builds_total`, `valori_index_build_duration_seconds` | `operation` (2), `outcome` (2) | ≤4 | ≤4 each |
| `valori_lock_wait_duration_seconds` | `lock` (1 today: `"engine"`) | 1 | 1 |

Total worst case across the `collection`-labeled ANN family: on the order of 10⁴ series for a single
project at the absolute lifetime cap — each series is a label-string key plus one or two 8-byte atomics in
`metrics-exporter-prometheus`'s internal map (a few hundred bytes including the label string), so the
absolute worst case is low single-digit megabytes, not a memory risk, even before considering that no real
project is likely to churn through its entire 1024-collection allocation.

**Measured, not just reasoned:** `valori-node/tests/observability_metrics.rs` creates collections up to
the exact 1024 cap via the standalone HTTP path and asserts, against the real rendered `/metrics` output:
the 1024th collection succeeds, the 1025th is rejected (`InvalidInput`/non-200) — proving the cap is real
and enforced today, not theoretical — and `valori_collections` stays exactly **one** series at the cap,
not 1024 (it carries no per-collection label). Exercising the cluster-only `collection`-labeled ANN family
at the same scale was not done: it requires a running Raft cluster, which no test in this workspace stands
up today (confirmed — `grep` for `cluster_ann_build`/`ClusterCollectionIndex` across
`crates/valori-node/tests/` returns nothing); the bound above is therefore analytical (grounded in the
registry's actual allocation code), not measured end-to-end. Building that harness is out of proportion to
this verification pass and is named as a Phase 2 prerequisite below.

### HTTP requests (Phase 2 WP2.2 — `http_metrics.rs`)

One middleware, applied once, used by **both** routers (`server.rs`'s `build_router_with_keys` and
`cluster_server.rs`'s `build_cluster_router_with_keys`) — not two parallel implementations.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_http_requests_total` | counter | `method`, `route`, `status_class` | Every request reaching the data-plane router, **except** `/metrics` and `/health` (monitoring traffic, not database traffic). |
| `valori_http_request_duration_seconds` | histogram | `method`, `route`, `status_class` | Same exclusions. Measures from middleware entry to the handler producing a `Response` — response **creation**, not necessarily complete body delivery to the client (axum's middleware model has no post-delivery hook without wrapping the `Body` type, which this phase does not do). |
| `valori_http_requests_in_flight` | gauge | none | Incremented on entry, decremented via `Drop` — a cancelled (client-disconnected) request cannot leak this gauge, because dropping the request's future runs the guard's `Drop` regardless of why the future was dropped. |

`route` is the axum-**matched route template** (`MatchedPath`, e.g. `/v1/namespaces/:name`), never the
literal request path — a collection name, record id, or any other customer-controlled path segment can
never become a label value. A request that matches no route at all (a genuine 404, no `MatchedPath`
extension present) is labeled `route="unmatched"` — a single, fixed bounded value, confirmed by a test
that sends 50 distinct garbage paths and asserts they produce exactly one `unmatched` series, not 50
(`crates/valori-node/tests/http_metrics.rs`).

### Vector engine operations (Phase 2 WP2.3 — `vector_metrics.rs`)

Instrumented at the HTTP handler boundary in both routers (insert/batch-insert/search/update are not a
shared implementation between standalone and cluster yet — see `AGENTS.md`'s "Shared-handler pattern"
section — so each router's handler carries its own call to the same `VectorOpGuard`); delete **is**
already shared (`routes/records.rs::delete_record`), so that one has a single instrumentation point for
both routers.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_vector_operations_total` | counter | `operation` ∈ {insert, batch_insert, search, update, delete}, `outcome` ∈ {success, error} | Once per HTTP attempt, regardless of outcome — an `RAII` guard (`VectorOpGuard`) defaults to `outcome="error"` and is explicitly flipped to `"success"` only at the handler's actual success point(s); its `Drop` impl fires the increment on every path, so a multi-branch handler doesn't need every `return Err(...)` touched individually. |
| `valori_vector_operation_duration_seconds` | histogram | `operation` | Same guard, one sample per attempt. |
| `valori_vector_inserted_records_total` | counter | none | Records **actually inserted**, counted only on success, after the mutation is known to have happened. A batch of N adds N here and 1 to `_operations_total`. An idempotent replay (standalone's `request_id` dedup-hit path, cluster's `resp.deduplicated`) is still a successful HTTP attempt but adds **0** here — it did not insert anything new. |
| `valori_vector_deleted_records_total` | counter | none | Same shape, for `delete`. |
| `valori_vector_batch_size` | histogram | none | One observation per `batch_insert` call, value = batch size. |
| `valori_vector_search_result_count` | histogram | none | One observation per successful search, value = hit count returned. |

**Idempotent retries, replication, and mutation counts** (per this phase's own explicit requirements):
`_operations_total` is the attempt counter; `_inserted_records_total`/`_deleted_records_total` are the
mutation counters — they are deliberately two different metrics for exactly this reason. Standalone has
no concept of "retry" distinct from "a second request" at this layer at all; its own `request_id`-based
idempotency decides whether a second identical request actually mutates anything, and this layer reflects
that decision (0 added on a dedup hit) rather than hiding it. In cluster mode, Raft's own
`request_id` dedup happens inside `ValoriStateMachine::apply()`, below this HTTP layer; a retried write
the state machine recognizes as a duplicate still counts once here (one HTTP attempt) and the mutation
counters follow `resp.deduplicated` the same way. Replication does not multiply these counts: they are
recorded once, at the HTTP handler that received the client's request — never inside the Raft apply path,
and never on a follower replaying an already-committed entry.

### Graph engine operations (Phase 2 WP2.4 — `graph_metrics.rs`)

Instrumented **once**, in `routes/graph.rs` — already a shared handler body used by both routers (see
AGENTS.md's "Shared-handler pattern" section), so this single instrumentation point covers standalone and
cluster identically.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_graph_operations_total` | counter | `operation` ∈ {node_create, edge_create, node_delete, traversal}, `outcome` ∈ {success, error} | Same `GraphOpGuard` RAII pattern as vector operations, applied to `create_node`/`create_edge`/`delete_node`/`get_subgraph`/`query`. |
| `valori_graph_operation_duration_seconds` | histogram | `operation` | Same guard. |

Pre-existing `valori_graph_node_create_total`/`valori_graph_edge_create_total`/
`valori_graph_traversal_nodes`/`valori_graph_traversal_edges`/`valori_graphrag_total`/
`valori_graph_rerank_total` are **completely unchanged** by this phase.

**Deliberately not added**: `valori_graph_traversal_visited_nodes` and
`valori_graph_traversal_limit_hits_total`, as literally proposed in the WP2.4 brief. There is no existing
"nodes visited before a `max_nodes`/`max_edges` budget truncated the traversal" count surfaced anywhere
in the current subgraph-expansion path — every `GraphOps::subgraph` implementation returns only the
final, already-budgeted node/edge set. Fabricating a "visited" number identical to the returned count
would misrepresent exactly the distinction this metric is supposed to show; computing a genuinely separate
visited-count would need new bookkeeping inside the traversal implementation itself, which this phase's
own brief says not to do ("do not perform database scans or additional graph traversals for monitoring
purposes"). Named as a Phase 3 prerequisite below, not silently dropped.

**GraphRAG and nested operations**: `/v1/graphrag` and the hybrid vector+graph retrieval path call
`KernelState`/`GraphOps` implementation methods directly for their internal vector-search and
graph-traversal sub-steps — not the HTTP handlers this phase instruments. One GraphRAG request therefore
increments `valori_graphrag_total` exactly once; it does **not** also increment
`valori_vector_operations_total`/`valori_graph_operations_total` for its internal sub-steps, because
there is no double-counting to avoid in the first place — the code paths are simply different, by
construction, not by added bookkeeping.

### Index lifecycle (Phase 2 WP2.5 — `index_metrics.rs`)

Instrumented once, in `routes/index_lifecycle.rs` — shared between both routers.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_index_builds_total` | counter | `operation` ∈ {create, drop}, `outcome` ∈ {success, error} | The HTTP request that starts or stops an index build/drop. |
| `valori_index_build_duration_seconds` | histogram | `operation` | Same. |

**Standalone vs. cluster — these are NOT the same thing as the build's own progress.** On the cluster
path, `start_build` only queues an asynchronous build; `valori_index_builds_total` here measures the
**request** that queues or drops it, not the build itself — the build's actual progress is already
covered, unchanged, by the pre-existing `valori_cluster_ann_build_started_total`/`_completed_total`/
`_failed_total`/`_duration_seconds` family (reused, per this phase's brief, rather than duplicated under
a new name). On the standalone path, `start_build` runs synchronously inside the request, so there this
metric's duration **is** the real build duration.

**Deliberately not added**: `valori_index_builds_in_flight`, `valori_index_build_records_total` — no
existing authoritative, inexpensive counter for either exists today; adding one needs new bookkeeping
inside the index-build implementations, a dedicated design pass this phase's proportionality does not
justify. Named as a Phase 3 prerequisite below.

### Lock contention (Phase 2 WP2.6 — `lock_metrics.rs`)

Deliberately small, per this phase's own instruction not to instrument every lock unnecessarily.

| Metric | Type | Labels | Fires when |
|---|---|---|---|
| `valori_lock_wait_duration_seconds` | histogram | `lock` (today: only `"engine"`) | Time spent BLOCKED waiting to acquire the standalone `SharedEngine` (`Arc<RwLock<Engine>>`) — at 3 representative call sites: `batch_insert`'s write lock, `update_record_metadata`'s write lock, `search`'s read lock. |

**What this does NOT measure, and why**: lock **hold** time (`valori_lock_hold_duration_seconds`, as
literally proposed) is not implemented. Measuring it correctly needs to know when the returned guard is
eventually dropped — either wrapping the guard in a newtype with its own `Drop` (non-trivial
`Deref`/`DerefMut` boilerplate across every one of the engine's existing `.read()`/`.write()` call sites,
real risk of a lifetime/aliasing mistake in code this phase is told not to destabilize) or manually
bracketing every critical section with a second timestamp (easy to apply inconsistently). This phase's
own brief explicitly allows deferring exactly this: "if instrumentation materially changes execution
behavior, document the limitation and defer that measurement." For the common case in this codebase —
the lock is held for essentially the whole handler body — the handler-level
`valori_vector_operation_duration_seconds`/`valori_graph_operation_duration_seconds` already report a
very similar signal.

**Cluster mode is out of scope here, not silently skipped.** A cluster write does not take a simple
in-process `RwLock` the HTTP handler itself waits on — it goes through Raft consensus
(`raft.client_write`), a fundamentally different latency source (network round-trips to a quorum, not a
mutex) that this wait-time model does not fit. Cluster-side consensus latency already has its own, more
appropriate instrumentation surface (`valori_raft_*`); mislabeling that as a "lock" would be wrong, not
additive.

### Raft replication (unchanged)

`valori_raft_term`, `valori_raft_current_leader`, `valori_raft_is_leader`, `valori_raft_last_log_index`,
`valori_raft_last_applied_index`, `valori_raft_snapshot_index`, `valori_raft_purged_index`,
`valori_raft_state_hash_match`, `valori_raft_divergence_detections_total` — all labeled only by the
small, operator-configured `shard` integer where sharding is enabled. Not touched in Phase 1, 1.5, or 2.

### Process / capacity (unchanged)

`valori_process_memory_rss_bytes`, `valori_process_memory_virtual_bytes`, `valori_process_cpu_percent`
(sampled every 10s, `process_metrics.rs`); `valori_records_live/_capacity`, `valori_record_fill_ratio`,
`valori_nodes_live/_capacity`, `valori_node_fill_ratio`, `valori_edges_live/_capacity`,
`valori_edge_fill_ratio`, `valori_event_log_height` (all O(1), refreshed on `/health`/`/metrics`,
`engine.rs`'s `update_prometheus_metrics`). Not touched in Phase 1, 1.5, or 2.

## Histogram shape and bucket configuration (Phase 1.5 / Phase 2 WP2.7)

**Correction to this document's own earlier (Phase 1) claim:** this document previously stated that
`metrics-exporter-prometheus` renders every histogram as a bucketed Prometheus `histogram` by default.
That was wrong. Inspecting the vendored `metrics-exporter-prometheus` 0.12.2 source
(`builder.rs`/its own test suite) and `telemetry.rs`'s actual `PrometheusBuilder::new()` call (no
`.set_buckets()`/`.set_buckets_for_metric()`) shows the library's real default: with **no** buckets
configured, every `histogram!` call renders as a Prometheus **summary** carrying only
`quantile="0"`/`quantile="1"` samples (i.e. min/max of whatever was recorded) — not real quantiles, and
**not** the `_bucket{le=...}` form `histogram_quantile()` in PromQL requires. Every `_duration_seconds`
metric in this catalog was in that state before this phase.

**Fix:** `telemetry.rs` now defines `DURATION_BUCKETS` — `[0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025,
0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0]` seconds — and a `configure_histogram_buckets()`
helper that applies it to every metric whose name ends in `_duration_seconds` via
`.set_buckets_for_metric(Matcher::Suffix(...))`. `init_telemetry()` calls this helper; tests call the same
function (not a re-typed copy) so what's tested is the exact production configuration. The suffix match
intentionally does not apply to count-shaped histograms (they don't end in `_duration_seconds`).

**Phase 2 WP2.7 addition — `COUNT_BUCKETS`:** a second, separate ladder — `[1, 2, 5, 10, 25, 50, 100, 250,
500, 1000, 2500, 5000]` (items/records, 5000 = `server.rs::MAX_SEARCH_K`, the largest count any of these
metrics can legitimately report) — applied via `Matcher::Full` (not a suffix rule; these names don't
share a naming convention) to exactly four metrics: `valori_vector_batch_size`,
`valori_vector_search_result_count`, `valori_graph_traversal_nodes`, `valori_graph_traversal_edges`. These
now render as real bucketed histograms too, with a **different** ladder from the duration metrics — mixing
seconds-shaped buckets into a count distribution (or vice versa) would make every bucket boundary
meaningless. `valori_graphrag_seed_count`/`_expanded_nodes`/`_expanded_edges` and
`valori_vector_operation_duration_seconds`'s sibling count metrics not in that explicit list are
untouched — out of scope for this phase, not forgotten; see `telemetry.rs`'s `COUNT_METRIC_NAMES` for the
exact, closed list, and `crates/valori-node/tests/histogram_buckets.rs` for a test against the real
`configure_histogram_buckets()` function proving both ladders render correctly and never cross-contaminate
(a count metric must never pick up a `le="0.0001"` bucket from the duration ladder, and vice versa).

**Why this one bucket ladder for every duration metric, not one per metric:** every current
`_duration_seconds` metric's real range — from `valori_event_commit_duration_seconds` (microseconds,
in-memory kernel apply) to `valori_replay_duration_seconds`/`valori_cluster_ann_build_duration_seconds`
(up to tens of seconds for a large WAL replay or ANN build on a slow disk) — fits inside 100µs–60s. A
second, metric-specific bucket set was not introduced because no current metric's real distribution falls
outside this range; `Matcher::Prefix`/`Matcher::Full` are available in `metrics-exporter-prometheus` if a
future metric needs a different ladder.

**Real rendered output, captured by `crates/valori-storage/tests/commit_metrics.rs`** after one real WAL
commit with `DURATION_BUCKETS` configured (the exact assertions the test makes, not a hand-written
example):

```
# TYPE valori_event_commit_duration_seconds histogram
valori_event_commit_duration_seconds_bucket{le="0.0001"} 1
...
valori_event_commit_duration_seconds_bucket{le="+Inf"} 1
valori_event_commit_duration_seconds_sum 0.0000...
valori_event_commit_duration_seconds_count 1
```

`histogram_quantile()` works against this shape; it did not work against the pre-Phase-1.5 summary shape.

## Determinism regression testing (Phase 1.5)

The brief correctly pointed out that an empty `git diff --stat -- crates/valori-kernel` is evidence the
*kernel* wasn't touched, not evidence that the *database's observable output* is unaffected by the
`metrics::` calls Phase 1 added elsewhere (`valori-storage`). `crates/valori-storage/tests/
determinism_vs_instrumentation.rs` tests that directly: it runs an identical workload (single-event
inserts, a batch insert, graph node/edge creation) twice in one process — once before any `metrics`
recorder is installed (the crate's global default is a no-op recorder, so Phase 1's calls are true no-ops)
and once after a real `PrometheusBuilder` recorder is installed — and asserts, between the two runs:

- the logical WAL operation sequence (`read_all_segments()`'s `Vec<(namespace_id, KernelEvent)>` —
  deliberately *not* raw WAL bytes, since each on-disk entry also carries a real `wall_time_secs` and a
  timestamp-derived chain hash that legitimately differ between any two real-time runs regardless of
  instrumentation; comparing those would conflate non-deterministic operational metadata with
  deterministic state, which the brief explicitly warns against)
- the BLAKE3 state hash (`hash_state_blake3`) of the `KernelState` **independently recovered** from each
  run's own WAL via `recover_from_event_log` — the project's own canonical reconstruction path
  (`docs/architecture/invariants.md` I-11), not a private field read off the committer
- the raw snapshot-encoded bytes (`encode_state`) of that same recovered state — a second, stronger,
  byte-for-byte check covering records, graph nodes/edges, and namespace state at once
- `search_l2_ns()` results and their ordering

All four are identical between the two runs (`cargo test -p valori-storage --test
determinism_vs_instrumentation` — 1 passed). This is the specific risk surface Phase 1 actually had (every
edit landed in `valori-storage`, never `valori-kernel`), tested for real rather than inferred from a diff.

## Instrumentation overhead (Phase 1.5)

`crates/valori-storage/tests/instrumentation_overhead.rs` (`#[ignore]`d — timing, not correctness; run
explicitly with `cargo test -p valori-storage --test instrumentation_overhead -- --ignored --nocapture`)
measures, using the same before/after-recorder-install trick, two things in one process on one run (single
run, environment-dependent — not a claim of a precise universal number):

| Measurement | No recorder | Real recorder installed | Delta |
|---|---|---|---|
| Pure macro dispatch, 1,000,000× (`counter!`+`histogram!`) | 14.3 ns/iter | 149.2 ns/iter | ~135 ns/iter absolute; the facade+exporter's own dispatch cost, isolated from everything else |
| Real commit path (kernel apply + WAL append + fsync), 20,000 single-event commits | 6320.6 µs/commit (158/s) | 6383.5 µs/commit (157/s) | ~63 µs/commit (~1%) — within the noise band of a single run on a shared machine |

The real commit path is fsync-dominated on this machine (~6.3ms/commit) — the ~135ns/call macro cost is
roughly five orders of magnitude smaller than the dominant I/O cost, which is exactly why the end-to-end
delta is noise-level rather than a measurable regression. **Not measured, and explicitly declared as a
limitation**: concurrent HTTP requests, concurrent `/metrics` scrapes, and P50/P95/P99 under load. Those
need a live `valori-node` process under real concurrency; a one-off run of that on a shared, noisy dev
machine would be exactly the kind of unreliable single-run number `.claude/skills/benchmark/SKILL.md`
warns against, and this workspace's HTTP-level benchmark scripts (`benchmarks/run_benchmark.py`,
`local_perf.py`) need a built Python FFI extension (`pip install -e python/`) that this verification pass
did not build. Reproducible command for a reader with a quiet, dedicated machine: build and run
`valori-node` from `main` and from this branch each on `:3000`, then run
`python3 benchmarks/run_benchmark.py` against each and diff the reported throughput/latency.

## Concurrent benchmark results (Phase 2 WP2.9)

Closes the limitation above: real, compiled **release** binaries (`cargo build --release -p valori-node`,
LTO + `codegen-units=1` as configured workspace-wide), `main` (pre-Phase-1, via a temporary `git
worktree`) vs. this branch, benchmarked with `ab` (Apache Bench — already installed on this machine;
avoids the Python FFI extension prerequisite entirely, per this phase's brief). No event log/snapshot
configured (in-memory only) — deliberately, to isolate HTTP+handler+metrics overhead from WAL fsync cost,
which Phase 1.5 already showed dominates by ~5 orders of magnitude and would hide any handler-level signal.

**Reproducible command** (`benchmarks/http_ab_bench.sh`, checked into this repo):
```bash
git worktree add /tmp/valori-main-baseline main
cargo build --release -p valori-node
(cd /tmp/valori-main-baseline && cargo build --release -p valori-node)
./benchmarks/http_ab_bench.sh target/release/valori-node 3301 after /tmp/bench_out
./benchmarks/http_ab_bench.sh /tmp/valori-main-baseline/target/release/valori-node 3302 before /tmp/bench_out
```

**Scope actually run** (reduced from the brief's full 6-workload × 4-concurrency × 3-condition matrix,
per the brief's own "adjust according to machine capacity" allowance): 2 workloads (search, single
insert) × 3 concurrency levels (1, 8, 32 — 64 dropped, limited by this machine's core count) × conditions
A (`main`) and B (this branch); condition C (concurrent `/metrics` scraping) run once, at search/c=8.
Graph traversal, batch insert, and mixed read/write were not benchmarked — named as a Phase 3
prerequisite below, with the same reproducible harness (`run_bench.sh`, described above) extensible to
them.

| Workload | Concurrency | `main` (req/s) | this branch (req/s) | Δ |
|---|---|---|---|---|
| GET /v1/namespaces (baseline sanity) | 8 | 8767 | 8376 | −4.5% |
| search | 1 | 6019 | 5743 | −4.6% |
| search | 8 | 9689 | 8617 (9574 after a fix below) | −11.1% (−1.2% after fix) |
| search | 32 | 9714 | 8746 | −10.0% |
| insert | 1 | 1161 | 1140 | −1.9% |
| insert | 8 | 987 | 953 | −3.4% |
| insert | 32 | 698 | 688 | −1.4% |

P99 latency: search stayed at 1ms (c=1/8) and 5ms (c=32) on both; insert P99 went from 13ms→15ms at c=8
(+15%, single run) and 65ms→64ms at c=32 (−1.5%, noise). `/metrics` payload grew from 1577 bytes/28
series to 18435 bytes/192 series (expected, from every new metric family — not a leak). RSS grew from
21.4MB to 22.8MB (+6.4%). A single `/metrics` scrape took ~87ms on both binaries (unaffected by the
metrics growth at this series count); concurrent scraping during a search benchmark dropped throughput
from ~9700 to ~3300 req/s on **both** binaries equally (`ab`'s own HTTP/1.1 connection handling
contending with the scrape's connections — a benchmark-harness artifact, not an instrumentation cost,
confirmed by it affecting the baseline identically).

**A real regression was found and partially fixed, not hidden.** The first search measurement showed a
9–11% throughput drop at concurrency 8/32 — exceeding this phase's own 3% target. Investigating (not
just reporting) found the cause: `http_metrics_middleware` allocated 6 owned Rust `String`s per request
(`method`/`status_class` built fresh every time, each cloned once for a second `metrics::` macro call) —
proportionally significant overhead on top of an operation (in-memory search) that is itself only
microseconds. Fixed by making `method`/`status_class` `&'static str` via a match over their small, fixed
value sets (zero allocation); `route` still allocates once (the real matched-route string only exists
borrowed from the request, which is consumed before the metric is recorded — removing that allocation
would need a startup-time route-name interning cache, out of proportion to this fix). Re-measured:
search/c=8 improved from −11.1% to −1.2%. **Caveat, stated plainly**: a repeat run of the *unchanged*
baseline binary alone, back-to-back, showed ~4.5% difference from its own first run — this machine's
own measurement noise floor is in that range, so a single-digit-percent delta cannot be cleanly
separated from noise with single runs here. This is reported as the actual, honest result, not smoothed
over; a quieter/dedicated machine with repeated runs (per `.claude/skills/benchmark/SKILL.md`'s own
"never claim [a result] from one noisy run") would be needed to confirm whether any residual regression
remains below the noise floor.

**No uncontrolled memory growth observed** (RSS +6.4%, proportional to the new metric series, not
unbounded). **No new determinism failures** — the full `valori-node` test suite (85 "test result: ok")
passed both before and after the allocation fix.

## Private metrics listener (Phase 2 WP2.1 — implemented)

`VALORI_METRICS_ENABLED` (default `false`/unset) + `VALORI_METRICS_BIND` (default `127.0.0.1:9091`;
`0.0.0.0:9091` in the Docker image, for reachability from other containers on the same private Docker
network — see the Dockerfile's own comment).

**Default (unset): zero behavior change.** `/metrics` stays on the main data-plane router exactly as
before, on `VALORI_BIND`. Nothing breaks for any existing deployment's monitoring on upgrade.

**When `VALORI_METRICS_ENABLED=1`:**
- `/metrics` is **removed from the public router** via a thin blocking middleware
  (`private_metrics::block_public_metrics`, applied only in `main.rs` — never inside
  `build_router`/`build_cluster_router` themselves, so every test that calls those directly keeps
  unconditional `/metrics` access regardless of this production-only, env-gated behavior). A request to
  `GET /metrics` on the main port now 404s.
- A second, independent `axum::serve` task is spawned on `VALORI_METRICS_BIND`, carrying **only**
  `/metrics` (`server::build_metrics_only_router`/`cluster_server::build_metrics_only_router` — reusing
  the exact same handler functions the public router used to carry, so gauge-refresh behavior and
  rendered output are identical).
- **Migration for existing `/metrics` clients**: point the scrape config at
  `http://<host>:<VALORI_METRICS_BIND port>/metrics` instead of the main API port. This is a **breaking**
  change for anyone who enables the flag — intentionally; the whole point is that `/metrics` stops being
  reachable on the public port.
- **Bind failure on the metrics port is non-fatal**: logged (`tracing::error!`), the task simply ends —
  metrics become unreachable on *either* surface until fixed, which is correct: "do not silently fall
  back to publicly exposing metrics." The main database process is completely unaffected; verified by
  `crates/valori-node/tests/private_metrics_listener.rs::occupied_port_is_handled_safely_not_fatally`.
- **`GET /health` is unaffected either way** — it stays on the main router regardless of
  `VALORI_METRICS_ENABLED`, since load-balancer/orchestrator liveness probes expect it on the known API
  port; only `/metrics` moves.
- **Graceful shutdown**: the private listener uses the same ctrl-c/SIGTERM `tokio::select!` pattern as
  the main process's shutdown signal (it holds no state of its own to flush). Not exercised by an
  OS-signal-driven test (sending a real signal from inside a test binary would affect the whole process) —
  a declared limitation, not a skipped assertion; both signal-handler registrations (main + private
  listener) are independent and `tokio::signal` supports multiple listeners for the same signal.
- **Standalone and cluster parity**: both call the identical `private_metrics::spawn_private_metrics_listener`
  function from `main.rs`, each with its own router builder — verified by
  `private_metrics_listener.rs::standalone_and_cluster_private_routers_both_serve_metrics_only`.

Lives in a library module (`crates/valori-node/src/private_metrics.rs`), not `main.rs` itself,
specifically so it is reachable from integration tests.

## Health and readiness

- `GET /health` (both routers): **always unauthenticated**. Standalone returns `503` only when a kernel
  pool is at 100% capacity; cluster returns `503` only when no Raft leader is currently visible. Refreshes
  the capacity/collections gauges on every call (O(1)).
- `GET /ready` (both routers, Phase 3 WP3.1): **always unauthenticated**, same rationale as `/health` —
  readiness must answer "can a load balancer send traffic here" independent of whether monitoring, auth,
  or anything else is configured. Distinct question from `/health`: `/health` reports *capacity*
  (never 503s standalone below 100% pool fill); `/ready` reports *"should a load balancer send traffic
  here right now."* Response: `{"ready": bool, "reason": string | null}`, 200 when ready, 503 otherwise —
  no internal paths, credentials, topology, or customer ids in the body, per the brief's "minimal
  response" requirement.
  - **Standalone**: ready unless the kernel pool is at 100% capacity (`reason: "capacity_full"`).
    Standalone's WAL/snapshot/event-log recovery (`engine.try_recover()`) runs **synchronously to
    completion before the HTTP listener ever binds** (confirmed by reading `main.rs`'s startup sequence)
    — there is no post-bind "still starting up" window reachable over HTTP, so capacity is the only
    dimension that applies. This is a real, verified absence of a code path, not an unimplemented check.
  - **Cluster**: ready only when both (a) the pre-existing startup `ReadinessGate` has latched open
    (this node's state machine has caught up to its own startup-committed index — `reason:
    "catching_up"` otherwise) and (b) a Raft leader is currently visible cluster-wide (`reason:
    "no_leader"` otherwise, the same condition `/health` already uses). These are orthogonal: a node can
    be individually caught up while a cluster-wide election is still settling.
  - **Shutdown**: no explicit "shutting down" flag was added. `axum`'s `.with_graceful_shutdown()` stops
    accepting new TCP connections the instant the shutdown signal fires, so a `/ready` request cannot
    arrive during the shutdown window in the first place — a flag would be redundant with what the
    transport layer already guarantees, and would have required threading a new parameter through every
    router-builder signature for no behavioral gain.
  - Tested end-to-end against a **real** single-node Raft cluster (not a mock) —
    `crates/valori-node/tests/readiness.rs`'s `cluster_ready_after_self_election` bootstraps via
    `bootstrap_cluster` and waits for genuine self-election before asserting 200.

## Statistics API (Phase 3 WP3.2–3.8, 3.10)

**Why this exists alongside Prometheus `/metrics`, not instead of it**: `/metrics` is the
operator-level monitoring interface (unauthenticated when `VALORI_METRICS_ENABLED` is unset, or reachable
only on the private listener when it is — see above) — it is not something a tenant/customer credential
should ever see, and its payload shape (Prometheus text exposition) is wrong for programmatic consumption
by an SDK or a Cloud dashboard. The statistics endpoints below are a separate, **authenticated**,
versioned JSON contract for that use case. Both surfaces read the *same* underlying measurements
(`engine.record_count()`, `namespaces.len()`, etc.) — neither parses the other's output.

### Endpoints

| Endpoint | Scope | Required authorization |
|---|---|---|
| `GET /v1/namespaces/{name}/stats` | One collection | `authorize_collection(name)` — same per-collection check `/v1/namespaces/{name}/index` already uses |
| `GET /v1/stats` | Whole node | `authorize_project_wide()` — rejects **any** collection-scoped key regardless of scope tier (`read_only`/`read_write`/`admin`) |

`/v1/usage` (pre-existing, Phase 1) is **unchanged and kept** for backward compatibility — it has no
per-collection view and, notably, enforces **no authorization check beyond a valid credential at all**
(a pre-existing gap from before the centralized `AuthContext` model existed, not something this phase
silently inherited into the new endpoint: `/v1/stats` does enforce `authorize_project_wide()`).
`GET /v1/collections/{id}/stats` (the brief's alternate-naming candidate) was **not** added as a second
route — `/v1/namespaces/{name}/stats` matches the existing `/v1/namespaces/{name}/index` convention
exactly, and `valori-node` has no stable numeric/opaque collection id distinct from its (mutable) name;
see "Project/tenant identity boundary" below.

### Authorization matrix

| Credential | `GET /v1/namespaces/{name}/stats` | `GET /v1/stats` |
|---|---|---|
| Unauthenticated (no `VALORI_AUTH_TOKEN` configured) | 200 (unrestricted, explicit local-dev posture) | 200 |
| Legacy `VALORI_AUTH_TOKEN` bearer | 200 (unrestricted) | 200 |
| Admin key, no `collections` restriction | 200 | 200 |
| Key scoped to `collections: ["name"]`, any scope tier | 200 for `name`, **403** for any other collection | **403**, always — a collection-scoped key is project-wide-rejected regardless of tier |
| Key with `restricted_to_project_id` set, wrong `x-valori-project-id` header | 403 (generic project-fencing, enforced by the auth guard for every route, not special-cased here) | 403 |
| Expired or revoked key | 401 | 401 |
| Unknown collection name | 404 (after authorization passes — a key not authorized for the name gets 403 first, never leaking whether the name exists; see `authorize_collection`'s own "never leaks existence via status-code distinction" contract) | n/a |

Verified by `crates/valori-node/tests/stats_api.rs` (9 tests) and
`crates/valori-node/tests/cluster_stats_api.rs` (1 test): accurate counts, 404-after-403 ordering,
cross-collection rejection, node-stats rejection of an admin-tier-but-collection-scoped key with no
leakage of totals in the 403 body, expired/revoked-key rejection, and a stale key surviving a
collection's deletion-and-recreation under the same name without ever seeing the deleted collection's
state (the new collection gets a new `namespace_id` — ids are never reused, see `CollectionRegistry`).

### Project/tenant identity boundary (WP3.3 — stated plainly, not assumed)

One `valori-node` process serves **one project**. Multi-project isolation across several *different*
`valori-node` processes on the same host is the separate shared-hosting worker's job
(`VALORI_SHARED_ROOT`/`shared.rs`), not this process's. Within one process, `restricted_to_project_id` +
the `x-valori-project-id` header (pre-existing, generic to every route via the auth guards) is the only
project-level fence available — this phase did **not** invent a second, narrower project-identity
mechanism, because the kernel/node has no additional project-identity concept to enforce beyond what the
auth guard already checks for every route. A collection's **name** is mutable (rename exists) and is
**never** treated as an authorization identity on its own merit — `authorize_collection` resolves the
current `namespace_id` for the name at request time and checks the credential's `collections` list by
name, which is the same identity model every other collection-scoped endpoint in this codebase already
uses (not a new, weaker check introduced for stats).

### Collection statistics — field sources and complexity

| Field | Source | Complexity | Availability |
|---|---|---|---|
| `namespace_id` | `CollectionRegistry::resolve` | O(1) | always |
| `records` | `KernelState::iter_records_in_ns` | **O(n)** in this collection's own record count — never a whole-database scan | always |
| `dimension`, `metric` | `CollectionRegistry::config` | O(1) | always |
| `graph.nodes` | `KernelState::node_count_in_ns` (new, Phase 3 — see below) | **O(n)** in this collection's own graph-node count | always |
| `graph.edges` | — | would require an O(total edges) scan (no per-namespace edge linked list exists — edge namespace membership is derived indirectly via the edge's `from` node) | **always `null`** — not fabricated as `0` |
| `index.index_type`, `index.ready` | `IndexOps::get_index_state` (pre-existing) | O(1) | always |
| `storage.logical_vector_bytes` | summed in the same O(n) pass as `records` (`vector.len() * 4`, Q16.16) | O(n), same pass, no extra scan | always |
| `storage.metadata_bytes` | summed in the same O(n) pass (`metadata` byte length) | O(n), same pass | always |
| `storage.physical_storage_bytes` | — | WAL/snapshot artifacts are shared across every collection in the process; no proportional-multiplication estimate is used (explicitly prohibited by this phase's brief — it would be wrong whenever collections differ in dimension, metadata size, index type, or graph density) | **always `null`** |
| `created_at`, `updated_at` | — | `CollectionRegistry` carries no such field today (confirmed absent, not merely unwired) | **always absent from the response** (an `Option`, serialized as omitted, not a fabricated `0`) |

A new kernel method, `KernelState::node_count_in_ns` (`crates/valori-kernel/src/state/kernel.rs`), was
added specifically so `graph.nodes` could be O(n) instead of O(total nodes in the whole database): it
walks the pre-existing per-namespace intrusive linked list (`namespace_node_heads`, already correctly
maintained by `CreateNode`'s apply branch and unlinked on delete) the same way `iter_records_in_ns`
already does for records — the equivalent list for records already existed and was already O(n); only
the graph-node count needed a new accessor. `iter_nodes_in_ns` itself (O(total), pre-existing, used by
GraphRAG traversal) was left completely unchanged — this is a pure addition, not a replacement.
`graph.edges` has no equivalent cheap path today: edges carry no per-namespace linked list at all, so an
exact per-collection edge count would need either a new data-model addition (out of this phase's scope)
or an O(total edges) scan (explicitly prohibited by WP3.4) — reported as `null`, not `0`.

### Node-wide statistics — field sources and complexity

| Field | Source | Complexity |
|---|---|---|
| `mode` | `"standalone"` or `"cluster"`, a compile-time-known literal | O(1) |
| `collections` | `namespaces.len()` (standalone) / `sm.list_namespaces().len()` (cluster, shard-0-authoritative — see below) | O(1) |
| `records`, `graph.nodes`, `graph.edges` | standalone: `engine.record_count()`/`node_count()`/`edge_count()` (pre-existing O(1) counters); cluster: summed across every shard's own `state_machine.with_state(...)` | O(1) standalone; O(shard count) cluster, same pattern the pre-existing cluster `/v1/usage` handler already uses |
| `storage.event_log_bytes`, `storage.snapshot_bytes` | `UsageStorage` — the exact same struct and computation `/v1/usage` already uses (no duplicated accounting, per WP3.6's "Prometheus and JSON statistics should consume shared underlying measurements") | same as `/v1/usage` |
| `ready` | the exact same readiness computation `/ready` returns (`compute_readiness`, shared function in cluster mode) | O(1) |
| `replication` | cluster only: current leader, role, term from `raft.metrics()`; **always `null` on standalone** (there is no replication to report) | O(1) |

**Cluster-mode caveats, inherited from the pre-existing `/v1/usage` cluster handler, not newly
introduced**: `collections` is shard-0-authoritative (`CollectionRegistry` itself is not sharded — see
`DataPlaneState.sm` vs `.shards` in `AGENTS.md`'s cluster architecture notes); `storage.snapshot_bytes`
is always `0` in cluster mode (cluster-mode durability is Raft's own log-compaction mechanism, not a
single stat-able file — the same documented reason `/v1/usage` already gives).

**WP3.6 candidate fields evaluated but not implemented**: `uptime` and `last successful snapshot
timestamp` were in the brief's candidate list. Neither has an existing authoritative source today —
confirmed by checking: there is no process-start `Instant` or "last snapshot succeeded at" timestamp
tracked anywhere in `valori-node` to reuse. Adding either would mean introducing new state-tracking (a
started-at `Instant` stored on `Engine`/`DataPlaneState`; a timestamp set wherever a snapshot write
currently succeeds), not just wiring up something that already exists — out of proportion to what this
phase's brief asked for ("reuse existing authoritative sources," not "add new ones"). Named explicitly
as a Phase 4 prerequisite below rather than silently dropped or faked with a `0`/`null` that looks like
real data.

### Storage accounting (WP3.5) — what is and is not measured

Exact, computed from real per-record data, no estimation:
- **`logical_vector_bytes`**: `records_in_this_namespace * dimension * 4` (Q16.16 is always 4 bytes/dim).
- **`metadata_bytes`**: the sum of each record's stored metadata byte length.

Deliberately `null`, not estimated:
- **`physical_storage_bytes`** (collection scope): the WAL and any snapshot are **shared** across every
  collection in the process. A proportional estimate (`total_bytes * this_collection's_record_count /
  total_record_count`) was considered and explicitly rejected — it would misrepresent any collection
  whose dimension, metadata size, index type, or graph density differs from the process average, which
  is the common case, not an edge case. Making this field exact would need a storage-layer redesign
  (per-namespace WAL segmentation or an on-disk accounting pass) — out of this phase's scope, named as a
  Phase 4 prerequisite below.
- **`storage.snapshot_bytes`** (node scope, cluster mode only): see the cluster caveat above.

### Example requests

```bash
# OSS admin / unrestricted identity — node-wide totals
curl -s -H "Authorization: Bearer $VALORI_AUTH_TOKEN" http://localhost:3000/v1/stats

# Project-scoped credential — same call, same shape; a credential restricted to one
# project via `restricted_to_project_id` additionally needs the project header:
curl -s -H "Authorization: Bearer $TOKEN" -H "x-valori-project-id: proj_123" \
  http://localhost:3000/v1/stats

# Collection-scoped credential — only its own collection's stats, 403 on any other name
curl -s -H "Authorization: Bearer $COLLECTION_SCOPED_TOKEN" \
  http://localhost:3000/v1/namespaces/tenant-acme/stats
```

```python
from valoricore.remote import SyncRemoteClient
c = SyncRemoteClient("http://localhost:3000", token=COLLECTION_SCOPED_TOKEN)
# Note: the embedded SDK documented in AGENTS.md (python/valoricore) does not yet
# expose stats()/ready() as of this phase — see "Known limitations" below. The
# generated/handwritten SDK under sdk/python does:
from valori import ValoriClient
client = ValoriClient(base_url="http://localhost:3000", api_key=COLLECTION_SCOPED_TOKEN)
client.collection("tenant-acme").stats()
client.meta.ready()        # unauthenticated
client.meta.stats()        # requires an unrestricted/project-wide identity
```

```typescript
import { ValoriClient } from "@valori/sdk";
const client = new ValoriClient({ endpoint: "http://localhost:3000", apiKey: TOKEN });
await client.collection("tenant-acme").stats();
await client.meta.ready();
await client.meta.stats();
```

**Valori Cloud integration boundary**: these endpoints answer "what does this node/collection contain,"
authenticated the same way every other data-plane call is. They do **not** implement, and are not a
substitute for, a billing/quota/usage-metering system — no quota enforcement, rate limiting, or
billing-period aggregation was added or implied (per the brief's explicit "no billing changes" exclusion).
A Cloud control plane wanting a billing signal should treat these as a point-in-time read, polled at
whatever cadence it needs, the same way it would poll any other data-plane endpoint.

### Concurrency (WP3.8)

Every stats read takes only the same short-lived lock every other read handler already takes (a
`tokio::sync::RwLock` read guard for the duration of the O(n)-in-collection-size iteration, never held
across an `.await`). `crates/valori-node/tests/stats_api.rs`'s
`stats_requests_do_not_deadlock_with_concurrent_inserts_and_searches` runs 100 concurrent inserts, 100
concurrent stats reads, and 100 concurrent searches against the same collection via `tokio::task::JoinSet`
and asserts: no deadlock, no panic, every observed `records` count is within the range the insert loop
could have actually produced (never more than the total ever inserted), and the final count is exact
once every insert has landed. No dedicated throughput benchmark was run for this phase specifically —
Phase 2's WP2.9 benchmark harness (`benchmarks/http_ab_bench.sh`) was not re-run for the two new read-only
endpoints, since their complexity bound (O(n) in one collection, not the whole database) and lock
discipline (shared with every pre-existing read handler) give no reason to expect a different latency
profile than `/v1/search`'s existing benchmarked numbers above; re-running the full harness for two
additive GET endpoints was judged disproportionate to this phase's scope.

## Determinism guarantees

Every metric call added across Phase 1/1.5/2 reads already-computed, already-mutated state **after** the
deterministic kernel call returns (the same pattern `Engine::update_prometheus_metrics` already used
before any of this), or wraps a `std`-side I/O or HTTP-handler boundary that has no bearing on the BLAKE3
state hash. None of it feeds into `KernelEvent` construction, the audit log, or anything replayed.
`crates/valori-kernel` itself was **not modified** by any phase of this initiative — confirmed via
`git diff --stat main -- crates/valori-kernel` returning empty on this branch — so the `no_std` boundary,
the WAL wire format, write-acknowledgement semantics, flush cadence, synchronization policy, event
ordering, and error-propagation types are all unchanged. `metrics::counter!`/`gauge!`/`histogram!` calls
are infallible, lock-free, no-ops when no recorder is installed, which is what makes "monitoring
availability is not a dependency of database availability" true without any extra code to enforce it.

Phase 2's RAII operation guards (`VectorOpGuard`/`GraphOpGuard`/`IndexOpGuard`) and the lock-wait wrapper
(`timed_write`/`timed_read`) follow the same rule: they read `Instant::now()` and call `metrics::` macros
only, never touch `KernelState`, and — for the lock wrapper specifically — return the exact same guard
type the wrapped `.write()`/`.read()` call already produced, with no change to when it is dropped (no
wrapper type, no extended lifetime). `crates/valori-storage/tests/determinism_vs_instrumentation.rs`
(Phase 1.5) remains the test that proves this for the WAL commit/replay path specifically; Phase 2's
additions sit entirely above that layer (HTTP handlers) and were verified by running every existing
`valori-node` test (84 "test result: ok", zero regressions) after each change, rather than a dedicated
second determinism test — these additions have no code path back into anything `determinism_vs_
instrumentation.rs` already covers.

## PromQL examples

All of these assume `histogram_quantile()`-compatible output, which requires `DURATION_BUCKETS`/
`COUNT_BUCKETS` to be configured (true for every production-started node via `init_telemetry()`; a
hand-built test recorder that skips `configure_histogram_buckets()` gets the library's summary-only
default instead — see "Histogram shape and bucket configuration" above).

```promql
# P95 HTTP latency, by route, over the last 5 minutes
histogram_quantile(0.95, sum by (le, route) (rate(valori_http_request_duration_seconds_bucket[5m])))

# HTTP error rate (4xx+5xx) as a fraction of all requests
sum(rate(valori_http_requests_total{status_class=~"4xx|5xx"}[5m]))
  / sum(rate(valori_http_requests_total[5m]))

# Requests currently in flight
valori_http_requests_in_flight

# Vector insert throughput vs. error rate
sum(rate(valori_vector_operations_total{operation="insert",outcome="success"}[5m]))
sum(rate(valori_vector_operations_total{operation="insert",outcome="error"}[5m]))

# Records actually inserted per second (mutation rate, not request rate)
rate(valori_vector_inserted_records_total[5m])

# P99 graph traversal latency
histogram_quantile(0.99, sum by (le) (rate(valori_graph_operation_duration_seconds_bucket{operation="traversal"}[5m])))

# Engine lock contention — P95 wait time
histogram_quantile(0.95, sum by (le) (rate(valori_lock_wait_duration_seconds_bucket{lock="engine"}[5m])))

# WAL fsync rate vs. logical commit rate — how much batching is actually happening
rate(valori_wal_fsync_total[5m]) / rate(valori_events_committed_total[5m])
```

## Security considerations

**Default behavior is unchanged**: `GET /metrics` is still unauthenticated on the main router by default
(same rationale as `GET /health` — load balancer / orchestrator probes must work without a bearer token),
exactly as before Phase 2. An operator who needs it off the public API port now has a real, implemented
option: `VALORI_METRICS_ENABLED=1` (see "Private metrics listener" above) removes it from the public
router entirely and serves it only on `VALORI_METRICS_BIND` (loopback by default, private-Docker-network
by default in the container image) — this is no longer deferred.

- The root `Dockerfile` exposes port `3000` (HTTP, carries `/metrics` unless the private listener is
  enabled), `3100` (Raft gRPC), and now `9091` (the private metrics listener, advisory `EXPOSE` only —
  nothing publishes it to the host automatically). An operator who exposes port 3000 publicly, without
  enabling the private listener, still exposes `/metrics` publicly — this default did not change, and
  enabling the private listener is an explicit operator action, not automatic.
- No metric added or modified anywhere in this initiative carries customer-controlled data: no collection
  name, record id, request id, query text, raw URL, or API key ever appears as a label value or in a
  metric name. Every new label added in Phase 2 (`method`, `route`, `status_class`, `operation`,
  `outcome`, `lock`) is a small, closed enumeration — verified, not assumed, by the cardinality tests
  listed in "Cardinality budget by metric family" below. Prometheus's text exposition format for every
  metric in this catalog reveals only aggregate operational counts/durations/sizes.
- A production deployment that still cannot tolerate `/metrics` reachable on its public network
  interface at all (not even behind the private listener's own exposure) should also bind `VALORI_BIND`
  itself to a private interface and front the public API through a reverse proxy — this document does not
  prescribe a specific network topology, only what the node itself does.

## Known limitations

- `valori_event_commit_duration_seconds` only covers `commit_event_ns` (single-event commits); batch
  commits are counted toward `valori_events_committed_total` but have no duration histogram of their own.
- Cluster mode's `/v1/snapshot/save` does not write a snapshot to local disk at all — see "Architecture
  investigations" below for the full finding. There is no size to gauge, and no fix was implemented
  (investigation only, per this phase's own instruction).
- `metrics-exporter-prometheus` has no API this codebase calls to deregister a series: a dropped
  collection's prior `collection`-labeled series (cluster ANN metrics) stay registered for the life of
  the process. Bounded by the same 1024-collection **lifetime** cap as collection creation itself —
  confirmed durable across a process restart, see "Architecture investigations" below — not unbounded,
  but not released early either.
- `valori_vector_operation_duration_seconds`/`valori_graph_operation_duration_seconds`/
  `valori_index_build_duration_seconds` measure the HTTP request, not necessarily the full underlying
  work for every case — see each metric's own section above for the standalone-vs-cluster distinction
  (most notably index builds, where the async cluster build's actual progress is tracked separately by
  the pre-existing `valori_cluster_ann_build_*` family).
- `valori_lock_wait_duration_seconds` measures only lock **wait** time, for one lock category
  (`"engine"`, standalone only); hold time is not measured, and cluster-mode consensus latency is out of
  scope for this metric shape entirely — see "Lock contention" above.
- `valori_graph_traversal_visited_nodes`/`_limit_hits_total` and `valori_index_builds_in_flight`/
  `_build_records_total`, as literally proposed in this phase's brief, were not implemented — no existing
  authoritative, inexpensive counter exists for any of them today; see each metric family's section above.
- No alert rules exist anywhere in this repository. Sensible thresholds (e.g. `valori_record_fill_ratio >
  0.9`, no Raft leader for >60s, `valori_raft_state_hash_match == 0`) are a product/ops decision this
  document does not invent values for.
- `storage.physical_storage_bytes` (collection scope) and `created_at`/`updated_at` (both scopes) are
  always `null`/absent — see the "Statistics API" section's field tables above for exactly why each one
  cannot be measured today without either a storage-layer redesign or a data-model addition neither of
  which this phase implements.
- `graph.edges` (collection scope) is always `null` — no per-namespace edge linked list exists today (see
  the "Statistics API" section above); only `graph.nodes` got a new O(n) accessor this phase.
- `python/valoricore` (the embedded/FFI SDK `AGENTS.md`'s own "Python SDK quick reference" documents) was
  **deliberately not updated** with `ready()`/`stats()` methods this phase. It predates the OpenAPI
  generation pipeline entirely (no `api-coverage.yaml`, no `sdk-coverage-check.py` gate, no
  `sdk/generator.lock.json` entry — confirmed by checking what that pipeline actually covers), is not
  itself generated from the contract, and carries legacy surface (`list_contradictions`/
  `resolve_contradiction`) already marked deprecated for a different reason. `sdk/python` (generated +
  handwritten wrapper layer, `ValoriClient`) is the SDK this phase's WP3.9 work actually extends, and is
  the one the mechanical coverage/reproducibility gates hold accountable to the contract. Naming this
  explicitly rather than silently leaving `python/valoricore` stale: a future phase that wants readiness/
  stats on that surface too should treat it as its own, separate task.

## Architecture investigations (Phase 2 WP2.11 — investigation only, no behavior changed)

### A. Cluster snapshot persistence

**Finding: `/v1/snapshot/save` in cluster mode does not create a recoverable snapshot artifact. It only
computes and returns a state hash.** Tracing the actual call path:

`cluster_snapshot_save` (`cluster_server.rs`) → `TaskKind::SnapshotArtifact` (the same planner task the
standalone path uses) → `ctx.capabilities.kernel.save_snapshot(shard_id, path)` → the **cluster**
`EngineKernelCapability` implementation (`capabilities.rs:~1185`):

```rust
async fn save_snapshot(&self, shard_id: u8, _path: Option<&str>) -> Result<String, EffectError> {
    let kernel_state = shard.state_machine.clone_state().await;
    let hash: String = hash_state_blake3(&kernel_state)...;
    Ok(hash)   // <- nothing else happens. No file is written. `_path` is unused.
}
```

Compare the **standalone** implementation of the same trait method (`capabilities.rs:~290`), which does
call `eng.save_snapshot(path...)` — a real file write + atomic rename, gauged by
`valori_snapshot_size_bytes` since Phase 1. Cluster's version never reaches anything resembling that.

Answering the brief's specific questions:
- **Does it trigger OpenRaft's own snapshot persistence?** No. OpenRaft's internal log-compaction
  snapshot mechanism (`RaftSnapshotBuilder::build_snapshot`,
  `crates/valori-consensus/src/state_machine.rs`) is triggered by OpenRaft's own internal policies (log
  growth, membership changes), independently, and persists into the **same redb file** as the Raft log
  store (`VALORI_RAFT_LOG_PATH`, keyed `sm_snapshot_meta`) — a completely separate code path from the HTTP
  endpoint, never invoked by it.
- **Where are actual cluster snapshots persisted?** Two places, neither reachable via
  `/v1/snapshot/save`: (1) OpenRaft's own redb-backed snapshot, above; (2) the per-shard BLAKE3-chained
  audit log (`events-shardN.log`), which is what a full replay-based recovery actually uses. The
  genuinely file-writing **object-store upload** endpoint (`POST /v1/storage/snapshots/upload`,
  `cluster_server.rs:~7154`) is a third, real mechanism — but it's a different endpoint, not this one.
- **How does recovery work after a complete process restart?** Via the Raft log store (redb) replaying
  from its own last persisted snapshot/log entries, or via a full replay of the per-shard event log — both
  independent of whether `/v1/snapshot/save` was ever called.
- **Is the current API contract misleading?** Yes. The path, the name, and the standalone router's real
  behavior on the identical path all suggest this creates a durable, recoverable artifact in cluster mode
  too. It does not — it is, today, a `GET`-shaped operation (compute and return a hash) wearing a
  `POST .../save` name.

**Recommendation** (not implemented, per this phase's "investigate without changing behavior"
instruction): either (a) make cluster's `/v1/snapshot/save` actually trigger and wait for an OpenRaft
snapshot, returning a real reference to it, or (b) rename/document the cluster response to state plainly
that it returns a verification hash, not a persisted artifact, and point operators at the object-store
upload endpoint for an actual durable snapshot. This is a product/durability decision — named below as a
Phase 3 prerequisite.

### B. Namespace lifetime exhaustion

**Finding: the 1024-collection limit is a true lifetime-allocation cap, durable across a process
restart — not merely an in-memory, crash-resettable count of concurrently active collections.**

`CollectionRegistry::create`'s `next_id` (`valori-metadata/src/collection.rs`) only increments and is
never reused on `drop` — Phase 1.5 established this by reading the code directly. This phase's addition,
`crates/valori-node/tests/namespace_exhaustion_restart.rs`, closes the one question reading the code
alone couldn't answer: does that property survive a crash/restart, or could a restart silently reset
`next_id` and let a dropped collection's id be handed out again?

The test: creates collections `a`/`b`/`c` (ids 1/2/3), drops `b`, drops the `Engine` (simulating process
exit — the default synchronous flush cadence means everything is already fsynced), builds a **fresh**
`Engine` from the same event log, calls `try_recover()` (confirmed to take the `EventLog` recovery path),
and creates a new collection `d`. **Result: `d` gets id 4 — never reclaiming `b`'s id 2.** This is because
`Engine::rebuild_namespaces_from_journal` (landed in this repository's own
`fix/namespace-registry-restore-next-id` branch, commit `ffc4e81`) replays every
`AutoCreateNamespace`/`DropNamespace` event in the durable journal on recovery and advances `next_id` past
every id it has ever seen — dropped ones included, and even pre-fix legacy entries with an empty name
(their id is still skipped, per that function's own doc comment).

So: (a) is not the right characterization — a restart does **not** reset the counter to "however many are
currently live." It is (b): a hard cap on collections ever created in a project's lifetime, enforced
durably, confirmed by a real restart-and-recover test, not just in-process reasoning. No namespace-id
reuse behavior was implemented or changed — this was investigation only, as instructed.

## Phase 2 follow-up review (Phase 3 WP3.11 — review only, no rewrite)

Five specific items this phase was asked to review, not redesign:

1. **Residual HTTP perf regression** (Phase 2 WP2.9's own finding): still accurately described above —
   search/c=8 improved from −11.1% to −1.2% after the allocation fix, with a disclosed ~4.5%
   single-machine noise floor making anything smaller than that unconfirmable without a quieter/dedicated
   machine. Nothing new found on review; the caveat stands as written. Not re-benchmarked this phase
   (see "Concurrency" in the Statistics API section above for why the two new endpoints weren't judged to
   need it).
2. **Private listener deployment defaults**: still accurate — `VALORI_METRICS_ENABLED` unset is zero
   behavior change, `/metrics` stays on the main port. Newly verified this phase (not merely re-asserted):
   `/ready` and `/v1/stats` do **not** leak onto the private, metrics-only listener either — extended
   `crates/valori-node/tests/private_metrics_listener.rs`'s existing exclusivity probe
   (`standalone_and_cluster_private_routers_both_serve_metrics_only`) to assert 404 for both new paths on
   `build_metrics_only_router()`.
3. **Missing cluster lock instrumentation**: the "Lock contention" section's existing rationale (cluster
   writes go through Raft consensus, not a simple `RwLock` the HTTP handler waits on — `valori_raft_*` is
   the correct existing signal, not a mislabeled "lock" metric) was re-read and confirmed still correct;
   nothing to change. Phase 4 prerequisite 5 below still stands.
4. **Handler-level vs. executor-level instrumentation**: today, every metric in the "Metric catalog"
   above is **handler-level** (measured in the axum handler function, around the direct
   `engine.read()/.write()` call or — for the one migrated write path — around the whole
   `run_graph_inline` call). There is currently no **executor-level** (per-`TaskSpec`, inside the
   `Operation → Planner → ExecutionGraph → Executor` pipeline) instrumentation at all, because — per
   `AGENTS.md`'s "Crate layout" table (`valori-planner`/`valori-effect` rows) — only `POST /v1/records`'s
   standalone path is wired through that pipeline today (Phase A12); every other handler still calls the
   engine directly. The concrete future
   hook point, reviewed but **not implemented** this phase (no task asked for it, and adding a metric to
   a hot per-task loop inside the one orchestration path this codebase is actively migrating onto is the
   kind of change that needs its own design pass, not a drive-by addition): `TaskRunner::run`'s per-task
   loop in `crates/valori-node/src/runner.rs` (`for task_id in sorted_task_ids { ... self.run_with_retry
   (task_impl, ...).await? ... }`) is where a `valori_task_execution_duration_seconds{kind}` histogram
   would go, labeled by `TaskSpec.kind` (a bounded `TaskKind` enum — low cardinality, same shape as
   `valori_vector_operation_duration_seconds`'s `op` label) and outcome (ok/retried/failed, from
   `run_with_retry`'s own retry loop). This would sit *underneath* the existing handler-level metric for
   the same request (both would fire for `POST /v1/records` today), not replace it — the handler-level
   metric answers "how long did this HTTP request take," the executor-level one would answer "which task
   kind, inside a multi-task graph, is slow," a question only the planner's plans actually need answered.
   **Do not bypass the planner for a complex (multi-task) operation to make this easier to instrument
   later** — the planner/executor split exists for reasons independent of observability (caching,
   determinism, capability-gating), and an `OperationKind` variant with no handler wired to it yet is an
   intentional integration point for a future phase, not dead code to delete (see the "Planner
   Architecture Decision" note this repository's own agent-memory already carries, consistent with this
   finding).
5. **Remaining cluster integration-test coverage**: this phase corrects a stale claim from Phase 2's own
   "Phase 3 prerequisites" (now below) that no cluster integration-test harness existed in this
   workspace — it does (`valori_node::cluster::bootstrap_cluster`, used by 18 existing test files, e.g.
   `cluster_boot.rs`, `cluster_api.rs`, `cluster_data_plane.rs`), and this phase used it directly, for
   real (not mocked) cluster readiness and stats tests (`readiness.rs`'s
   `cluster_ready_after_self_election`, `cluster_stats_api.rs`). What genuinely remains missing,
   confirmed by reading every `bootstrap_cluster` call site in this workspace: **every one of them
   bootstraps a single-node Raft "cluster"** (one member, self-elected leader) — real multi-node (3+)
   replication, failover, and quorum-loss behavior has no integration-test coverage anywhere in this
   repository today. That gap is renumbered into the prerequisites list below (item 4), corrected rather
   than left as a stale "no harness" claim.

## Phase 4 prerequisites

(Phase 3's own open items; anything from Phase 1/1.5/2 not yet done is folded in here too. Items 1–2
below are what Phase 2's own list called "Phase 3 prerequisites" 1–2 — both delivered this phase, kept
here crossed out for continuity rather than silently deleted.)

1. ~~A dedicated `GET /ready` endpoint exposing the cluster `ReadinessGate`'s internal state.~~ **Done —
   Phase 3 WP3.1.**
2. ~~A tenant-scoped statistics API (`/v1/stats` or similar).~~ **Done — Phase 3 WP3.2–3.8**
   (`GET /v1/stats`, `GET /v1/namespaces/{name}/stats`); `/v1/usage` kept unchanged for compatibility.
3. A product/durability decision on cluster mode's `/v1/snapshot/save` (see "Architecture
   investigations" §A above) — whether to make it actually persist, or to document/rename it to match
   what it really does. Still open; Phase 3 preserved this finding without implementing either option,
   per this phase's own "preserve, don't redesign" instruction.
4. A genuinely **multi-node** (3+) cluster integration-test harness — the single-node harness
   (`bootstrap_cluster`, used by 18 test files including this phase's own `readiness.rs`/
   `cluster_stats_api.rs`) exists and is actively used, but real replication, failover under node loss,
   and quorum-loss behavior have no test coverage anywhere in this repository (see WP3.11 review, item 5,
   above — this corrects Phase 2's stale "no harness exists" framing of the same underlying gap). Would
   also let `collection`-labeled ANN metric series growth be measured end-to-end across real nodes
   instead of the analytical bound in "Cardinality budget by metric family" above.
5. `valori_lock_hold_duration_seconds`, and cluster-mode lock/contention instrumentation (its locks differ
   in kind from standalone's single engine `RwLock` — e.g. the per-shard `cluster_indexes` map) — both
   still need item 4's harness to validate against, and a dedicated design pass for hold-time measurement
   without the lifetime/aliasing risk raised in "Lock contention" above.
6. An executor-level (`TaskRunner`-loop) per-task-kind duration metric — see WP3.11 review item 4 above
   for the concrete hook point and label shape. Deferred, not forgotten: today only one write path routes
   through the planner/executor at all, so this metric would cover a small fraction of traffic until more
   handlers migrate onto that pipeline.
7. `storage.physical_storage_bytes` made exact for collection scope — needs a storage-layer redesign
   (per-namespace WAL segmentation or an on-disk accounting pass), named in the "Statistics API" section
   above; explicitly not attempted this phase (no proportional estimate was used as a substitute).
8. `python/valoricore` (the embedded/FFI SDK) does not expose `ready()`/`stats()` — a deliberate scope
   boundary this phase, not an oversight; see "Known limitations" above.
9. `uptime` and "last successful snapshot timestamp" on `GET /v1/stats` — evaluated this phase (WP3.6),
   not implemented: no existing authoritative source to reuse; would need new state-tracking, which is a
   small but real design decision (where does the clock live in cluster mode, across shards?) better
   made deliberately than as a drive-by addition.
10. ~~Dashboards, Docker Compose monitoring profile, Grafana, alert rules — out of scope through Phase 3.~~
    **Done — Phase 4** (`docker compose -f docker-compose.yml -f docker-compose.monitoring.yml --profile monitoring`, six Grafana dashboards, 9 alert rules with
    unit tests, `scripts/monitoring-smoke-test.sh`; see `docs/MONITORING.md` and
    `docs/phases/phase-4-monitoring-grafana.md`). OpenTelemetry remains out of scope and unstarted.
