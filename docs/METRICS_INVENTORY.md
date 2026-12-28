# Metrics inventory (Phase 4 WP4.1)

Ground truth for every metric this process can export, verified three ways: reading every
`metrics::describe_*!`/`metrics::counter!`/`gauge!`/`histogram!` call site in `crates/valori-node/src`
(72 distinct metric names found — a plain-text, multi-line-aware regex scan, not a manual list), starting
a real release binary with a private metrics listener and driving representative traffic (inserts,
batch insert, search, graph node/edge create, traversal, GraphRAG, index build, proof/state), and reading
the rendered `/metrics` output directly. **Every dashboard built in this phase queries only names in this
table — nothing here was invented.** `docs/OBSERVABILITY.md`'s "Metric catalog" section is the prose
narrative (why each metric exists, its semantics); this table is the flat reference a dashboard author
or a PromQL query actually needs: exact name, type, unit, labels, bucket ladder, and — critically — the
*condition* under which the series exists at all, since several of these simply never appear unless a
specific feature is configured or has fired at least once.

## How to read "Appears when"

`metrics-exporter-prometheus` only renders a series once the corresponding `counter!`/`gauge!`/
`histogram!` macro has fired at least once in this process's lifetime (a `describe_*!` call alone
registers HELP/TYPE text but emits no series). A dashboard panel for a metric whose "Appears when" column
names a condition that hasn't happened yet (no WAL configured, no cluster mode, no proof call made) will
correctly show **no data**, not zero — these are two different things, and every dashboard in this phase
distinguishes them (see `docs/MONITORING.md`'s "no data vs. zero" note).

## Event log / WAL / snapshot / replay

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_events_committed_total` | counter | events | none | — | yes | no¹ | an event log is configured and at least one event committed |
| `valori_event_commit_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | no¹ | same as above; single-event commits only, not batch |
| `valori_wal_fsync_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | no¹ | a physical fsync(2) of the live WAL segment has occurred |
| `valori_wal_fsync_total` | counter | fsyncs | none | — | yes | no¹ | same |
| `valori_wal_fsync_failures_total` | counter | failures | none | — | yes | no¹ | an fsync returned an I/O error (rare; healthy systems never populate this) |
| `valori_wal_write_failures_total` | counter | failures | none | — | yes | no¹ | a WAL append failed before fsync (rare) |
| `valori_snapshot_size_bytes` | gauge | bytes | none | — | yes | yes² | a snapshot has been successfully written (local disk or object-store) |
| `valori_snapshot_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | yes² | the object-store snapshot-upload path has run |
| `valori_restore_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | yes | an object-store snapshot restore has run |
| `valori_restore_size_bytes` | gauge | bytes | none | — | yes | yes | same |
| `valori_replay_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | n/a³ | the canonical event-log replay path ran at startup/recovery |
| `valori_replay_failures_total` | counter | failures | none | — | yes | n/a³ | a replay attempt failed (malformed log, chain break, rejected event) |
| `valori_wal_replay_duration_seconds` | histogram | seconds | none | `DURATION_BUCKETS` | yes | n/a³ | legacy WAL-only fallback replay (no event log configured) |
| `valori_index_size_bytes` | gauge | bytes | none | — | yes | n/a | a standalone snapshot-save call has run (reports combined ANN index bytes at that moment) |

¹ Cluster mode's logical-commit path is Raft (`ValoriStateMachine::apply`), not `EventCommitter` —
these specific counters are a standalone-only code path. Cluster's own audit-log writes exist but are not
surfaced through this metric family; see `docs/OBSERVABILITY.md`'s "Known limitations."
² Cluster's `/v1/snapshot/save` does not write a local snapshot file at all (see
`docs/OBSERVABILITY.md`'s "Architecture investigations" §A) — `valori_snapshot_size_bytes` in cluster
mode reflects only an object-store upload, if one has run.
³ Replay happens once, before the HTTP listener binds and before any metrics recorder would have a
scrape target yet in a typical container start — these can appear in `/metrics` after the fact (the
value is retained), but will never be "live" during a scrape in the way a request-driven counter is.

## Proof / receipts

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_proofs_generated_total` | counter | proofs | `kind` ∈ `state`, `event_log` | — | yes | yes | `GET /v1/proof/state` or `/v1/proof/event-log` called |
| `valori_proofs_served_total` | counter | proofs | `kind` = `receipt` | — | yes | yes | a receipt was found and returned from the in-process `ReceiptStore` |

## Raft / cluster

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_raft_term` | gauge | term number | `shard` (only when `VALORI_SHARD_COUNT>1`) | — | no | yes | cluster mode, refreshed by the periodic metrics watcher |
| `valori_raft_current_leader` | gauge | node id (0=none) | `shard` (conditional) | — | no | yes | same |
| `valori_raft_is_leader` | gauge | 0/1 | `shard` (conditional) | — | no | yes | same |
| `valori_raft_last_log_index` | gauge | index | `shard` (conditional) | — | no | yes | same |
| `valori_raft_last_applied_index` | gauge | index | `shard` (conditional) | — | no | yes | same |
| `valori_raft_snapshot_index` | gauge | index | `shard` (conditional) | — | no | yes | same |
| `valori_raft_purged_index` | gauge | index | `shard` (conditional) | — | no | yes | same |
| `valori_raft_state_hash_match` | gauge | 0/1 | `shard` (conditional) | — | no | yes | `VALORI_STATE_HASH_CHECK_SECS>0` (default 30) |
| `valori_raft_divergence_detections_total` | counter | detections | `shard` (conditional) | — | no | yes | a state-hash mismatch with a peer was ever detected |
| `valori_cluster_ann_build_started_total` | counter | builds | `collection`⁴, `index_type` | — | no | yes | an async ANN index build started on this node |
| `valori_cluster_ann_build_completed_total` | counter | builds | `collection`⁴, `index_type` | — | no | yes | a build activated |
| `valori_cluster_ann_build_failed_total` | counter | builds | `collection`⁴, `index_type` | — | no | yes | a build failed |
| `valori_cluster_ann_build_duration_seconds` | histogram | seconds | `collection`⁴ | `DURATION_BUCKETS` | no | yes | a build completed |
| `valori_cluster_ann_generation_active` | gauge | generation number | `collection`⁴ | — | no | yes | a build activated |
| `valori_cluster_ann_stale_activation_skipped_total` | counter | builds | `collection`⁴ | — | no | yes | a finished build was discarded (desired generation advanced) |
| `valori_cluster_ann_search_fallback_total` | counter | searches | `collection`⁴ | — | no | yes | a cluster search fell back to brute-force (no active ANN index) |

⁴ **The `collection` label on every `valori_cluster_ann_*` metric is the numeric `namespace_id`
(`namespace_id.to_string()`), not the collection's human-readable name.** A dashboard legend showing
`collection="3"` is correct, not a bug — map it back via `GET /v1/namespaces` if a name is needed. This
is a small, bounded integer (≤1024, the per-process collection lifetime cap), never customer-controlled
text.

## Capacity / engine state gauges (standalone only — see note)

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_records_live` | gauge | records | none | — | yes | **no** | every `/health` or `/metrics` call (refreshed on scrape) |
| `valori_records_capacity` | gauge | records | none | — | yes | **no** | same |
| `valori_record_fill_ratio` | gauge | ratio 0–1 | none | — | yes | **no** | same |
| `valori_nodes_live` | gauge | graph nodes | none | — | yes | **no** | same |
| `valori_nodes_capacity` | gauge | graph nodes | none | — | yes | **no** | same |
| `valori_node_fill_ratio` | gauge | ratio 0–1 | none | — | yes | **no** | same |
| `valori_edges_live` | gauge | graph edges | none | — | yes | **no** | same |
| `valori_edges_capacity` | gauge | graph edges | none | — | yes | **no** | same |
| `valori_edge_fill_ratio` | gauge | ratio 0–1 | none | — | yes | **no** | same |
| `valori_collections` | gauge | collections | none | — | yes | **no** | same — **off by one**: this gauge is `registry.len() + 1` (an "implicit default namespace" adjustment made only here, not in `/v1/usage`/`/v1/stats`'s own `collections` field — a pre-existing, disclosed inconsistency, see `docs/OBSERVABILITY.md`) |
| `valori_event_log_height` | gauge | events | none | — | yes | **no** | an event log is configured |

**Verified by reading the code, not assumed**: `Engine::update_prometheus_metrics()` (the function that
emits every gauge in this table) is called only from `server.rs`'s standalone `/health` and `/metrics`
handlers — `cluster_server.rs` has no call to it and no equivalent of its own. **In cluster mode, this
entire table is permanently absent from `/metrics`** — not zero, not stale, simply never emitted. The
overview dashboard (WP4.6) must show these panels as "not applicable in cluster mode," never as 0
activity. Cluster's own capacity/collection-count view exists only via `GET /v1/stats`/`/v1/usage` (JSON,
authenticated, Phase 3) — not through Prometheus.

## Liveness

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_node_up` | gauge | 1.0 constant | none | — | yes | yes | always, from process start (`init_telemetry()`'s last line) — the one metric guaranteed present before any request arrives |

## HTTP (shared middleware, both routers)

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_http_requests_total` | counter | requests | `method`, `route` (matched template), `status_class` | — | yes | yes | any request to a route other than `/metrics`/`/health` |
| `valori_http_request_duration_seconds` | histogram | seconds | `method`, `route`, `status_class` | `DURATION_BUCKETS` | yes | yes | same |
| `valori_http_requests_in_flight` | gauge | requests | none | — | yes | yes | any in-progress request (drops back toward 0 via `Drop`, leak-proof even on client disconnect) |

`route` is the **axum-matched template** (e.g. `/v1/namespaces/:name/stats`), never the literal path —
confirmed bounded, no collection name or id ever appears here.

## Vector engine

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_vector_operations_total` | counter | attempts | `operation` ∈ `insert`,`batch_insert`,`search`,`update`,`delete`; `outcome` ∈ `success`,`error` | — | yes | partial⁵ | any vector-handler attempt |
| `valori_vector_operation_duration_seconds` | histogram | seconds | `operation` | `DURATION_BUCKETS` | yes | partial⁵ | same |
| `valori_vector_inserted_records_total` | counter | records | none | — | yes | yes | a record actually inserted (not just attempted) |
| `valori_vector_deleted_records_total` | counter | records | none | — | yes | n/a⁶ | a record actually deleted |
| `valori_vector_batch_size` | histogram | records/call | none | `COUNT_BUCKETS` | yes | yes | a batch-insert call |
| `valori_vector_search_result_count` | histogram | hits/call | none | `COUNT_BUCKETS` | yes | yes | a successful search |

⁵ `VectorOpGuard` (the `operations_total`/`operation_duration_seconds` source) is used by handlers that
are not yet unified between standalone and cluster (see `AGENTS.md`'s shared-handler migration list) — it
fires wherever it's actually instantiated in the call path reached, which this phase confirmed includes
both routers' insert/search handlers via the live probe, but has not been exhaustively traced to every
single vector-mutating code path (update/delete) in cluster mode as part of this phase; not claimed as
100% parity without that trace.
⁶ No `valori_vector_deleted_records_total` call site was found in `cluster_server.rs` by the exhaustive
scan above — cluster-mode deletes, if they exist, do not currently increment this counter. Named here,
not silently assumed to exist.

## Graph engine

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_graph_operations_total` | counter | attempts | `operation` ∈ `node_create`,`edge_create`,`node_delete`,`traversal`; `outcome` | — | yes | yes | shared `routes/graph.rs` handler, either router |
| `valori_graph_operation_duration_seconds` | histogram | seconds | `operation` | `DURATION_BUCKETS` | yes | yes | same |
| `valori_graph_node_create_total` | counter | nodes | none | — | yes | yes | a node created — **no `describe_*!` registration anywhere; renders with no `# HELP` line** (a real, pre-existing gap, not introduced this phase) |
| `valori_graph_edge_create_total` | counter | edges | none | — | yes | yes | an edge created — same undocumented-HELP gap |
| `valori_graph_query_total` | counter | queries | none | — | yes | yes | a graph traversal/query call — same undocumented-HELP gap |
| `valori_graph_rerank_total` | counter | reranks | none | — | yes | yes | the GraphRAG-adjacent graph-aware reranking step ran — same gap |
| `valori_graph_traversal_nodes` | histogram | nodes/call | none | `COUNT_BUCKETS` | yes | yes | a traversal/query call, value = returned node count |
| `valori_graph_traversal_edges` | histogram | edges/call | none | `COUNT_BUCKETS` | yes | yes | same, edge count |
| `valori_graphrag_total` | counter | requests | none | — | yes | yes | a `/v1/graphrag` request — undocumented-HELP gap |
| `valori_graphrag_no_graph_seed` | counter | requests | none | — | yes | yes | a GraphRAG request found no graph seed nodes — undocumented-HELP gap |
| `valori_graphrag_seed_count` | **summary**⁷ | seeds/call | none | none (not in `COUNT_METRIC_NAMES`) | yes | yes | a GraphRAG request |
| `valori_graphrag_expanded_nodes` | **summary**⁷ | nodes/call | none | none | yes | yes | same |
| `valori_graphrag_expanded_edges` | **summary**⁷ | edges/call | none | none | yes | yes | same |

⁷ **These three render as Prometheus `summary` type, not `histogram`** — confirmed directly from the
live probe's `# TYPE` lines. They were never added to `telemetry.rs`'s `COUNT_METRIC_NAMES`/
`DURATION_BUCKETS` bucket configuration (a real, pre-existing gap this phase found, not one it
introduced), so `metrics-exporter-prometheus` falls back to its default summary rendering — exactly the
failure mode `telemetry.rs`'s own top comment warns about ("without this, every histogram renders as a
summary with only quantile 0/1 — i.e. min/max, not real quantiles"). **`histogram_quantile()` does not
work against these three series at all** (no `_bucket` suffix exists) — no dashboard panel in this phase
queries a quantile on them; where shown, only the summary's own `_sum`/`_count` (for an average) is used.
Named as a Phase 5 prerequisite below, not silently worked around by inventing fake bucket data.

## Index lifecycle

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_index_builds_total` | counter | requests | `operation` ∈ `create`,`drop`; `outcome` | — | yes | yes | an index create/drop HTTP request |
| `valori_index_build_duration_seconds` | histogram | seconds | `operation` | `DURATION_BUCKETS` | yes | yes | same — standalone: the real build time (synchronous); cluster: only the request that starts/stops the async build, not the build's own progress (see `valori_cluster_ann_build_*` for that) |

## Lock contention

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_lock_wait_duration_seconds` | histogram | seconds | `lock` (only value today: `engine`) | `DURATION_BUCKETS` | yes | **no** | any standalone request that waits for the `SharedEngine` lock — three call sites only (`batch_insert`, `update_record_metadata`, `search`), not every lock in the codebase |

## Process

| Metric | Type | Unit | Labels | Buckets | Standalone | Cluster | Appears when |
|---|---|---|---|---|---|---|---|
| `valori_process_memory_rss_bytes` | gauge | bytes | none | — | yes | yes | always, refreshed every 10s by a background task (`process_metrics.rs`) |
| `valori_process_memory_virtual_bytes` | gauge | bytes | none | — | yes | yes | same |
| `valori_process_cpu_percent` | gauge | percent of one core | none | — | yes | yes | same (first sample is always 0 — `sysinfo` needs two refreshes to compute a delta) |

## Totals

**72 distinct metric names** found in `crates/valori-node/src` (counter/gauge/histogram emission or
`describe_*!` registration sites), covering standalone and cluster modes. Of these, **11 gauges are
standalone-only with no cluster equivalent** (the capacity/engine-state table above), **17 are
cluster-only** (Raft + cluster ANN), and the remainder (HTTP, vector, graph, index, proof, process) are
shared across both modes, either via the shared-handler pattern or by being emitted independently in
both `server.rs` and `cluster_server.rs`.

## What this phase does NOT add

No new metric was added to `valori-node`'s instrumentation to "populate a dashboard" — every panel in
every dashboard this phase ships queries only a name in this table, confirmed present in a real scrape.
Where the brief's candidate dashboard measurements (WP4.6–4.11) have no corresponding real metric —
database-wide record/vector/collection counts in cluster mode, node/edge counts in the graph dashboard
beyond what's already exported, "last successful snapshot" timestamp, uptime — the relevant dashboard
panel is either omitted or explicitly marked unsupported, never backed by a fabricated query. See
`docs/MONITORING.md`'s per-dashboard sections for exactly which candidate measurements from the brief
were dropped and why.
