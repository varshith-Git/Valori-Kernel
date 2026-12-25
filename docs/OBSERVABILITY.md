# Observability

This document describes the metrics, logging, and health/readiness surfaces `valori-node` exposes
today, and the semantics behind each one. It is written as of **Phase 1** of the observability
initiative ("repair existing instrumentation and establish metric correctness") — see the phase's
implementation notes for what changed and why. Dashboards, a Docker Compose monitoring profile,
tenant-scoped statistics APIs, and HTTP request-level middleware are **not** covered here; they are
later phases and do not exist in this codebase yet.

**Scope note, same spirit as `docs/DURABILITY.md`:** this document states exactly what each metric means
and when it fires — not what a future dashboard should show. If a metric's semantics are unclear from its
Prometheus `HELP` text and this document together, that is a documentation bug; file it as one.

## Architecture (unchanged by Phase 1)

- **Logging**: `tracing` + `tracing-subscriber` (`RUST_LOG`, default `valori_node=debug,tower_http=debug`).
- **Metrics**: the `metrics` facade crate, with `metrics-exporter-prometheus` as the one and only
  recorder, installed once at startup (`telemetry::init_telemetry()`,
  `crates/valori-node/src/telemetry.rs`). This was already the case before Phase 1 — no new
  observability framework was introduced; this phase wires up metrics that were already described but
  never recorded, and fixes two naming/parity bugs.
- **Exposition**: `GET /metrics` (both standalone and cluster routers) renders the Prometheus text
  format via `telemetry::get_metrics()`. **Always unauthenticated**, same as `GET /health` — see
  "Security considerations" below.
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

**Known gap, not addressed in Phase 1:** neither router's *local-disk* `/v1/snapshot/save` /
`cluster_snapshot_save` HTTP handler surfaces the written size directly (the actual write happens inside
a planner task, `TaskKind::SnapshotArtifact`, not in the handler body) — but `Engine::save_snapshot`
itself now gauges it, so the standalone HTTP path and the periodic autosave both get it "for free" via
that shared function. The cluster-mode local-disk save path does not go through `Engine` at all (cluster
mode has no `Engine` wrapper) and still has no size gauge for that specific path — this is a *symmetric*
gap (neither side had it before Phase 1 for this one path), not a parity regression, and is left for a
future phase if an operator actually needs it.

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
reintroduction of the `_total` spelling fails it again. **No legacy alias was added**: there are no
existing dashboards or scrape configs anywhere in this repository (confirmed during the Phase 0 audit —
no Prometheus/Grafana deployment exists yet), so there is nothing for an alias to preserve compatibility
with.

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
identifier, bounded by `MAX_NAMESPACES = 1024` (and in practice far smaller for any real project) — never
the raw, customer-chosen collection name string. `index_type` is a closed 3-value enum (`hnsw`/`ivf`/`bq`).
The `routes/graph.rs` node/edge-create counters carry **no labels at all**. A repo-wide grep of every
`metrics::{counter,gauge,histogram,increment_counter}!` call site with a label (`cluster_server.rs`'s ANN
metrics and `cluster.rs`'s Raft `shard` label, which is likewise a small operator-configured integer, not
a customer value) confirms there is no unbounded, customer-controlled label anywhere in this codebase
today. **No label was removed in Phase 1** — there was nothing to fix. `valori-node/tests/observability_metrics.rs` adds a regression guard: it creates 25 distinctly-named
collections and asserts none of those names appear anywhere in rendered `/metrics` output, so a future
change that *did* introduce a name-based label would fail this test.

### Raft replication (unchanged)

`valori_raft_term`, `valori_raft_current_leader`, `valori_raft_is_leader`, `valori_raft_last_log_index`,
`valori_raft_last_applied_index`, `valori_raft_snapshot_index`, `valori_raft_purged_index`,
`valori_raft_state_hash_match`, `valori_raft_divergence_detections_total` — all labeled only by the
small, operator-configured `shard` integer where sharding is enabled. Not touched in Phase 1.

### Process / capacity (unchanged)

`valori_process_memory_rss_bytes`, `valori_process_memory_virtual_bytes`, `valori_process_cpu_percent`
(sampled every 10s, `process_metrics.rs`); `valori_records_live/_capacity`, `valori_record_fill_ratio`,
`valori_nodes_live/_capacity`, `valori_node_fill_ratio`, `valori_edges_live/_capacity`,
`valori_edge_fill_ratio`, `valori_event_log_height` (all O(1), refreshed on `/health`/`/metrics`,
`engine.rs`'s `update_prometheus_metrics`). Not touched in Phase 1.

## Health and readiness

- `GET /health` (both routers): **always unauthenticated**. Standalone returns `503` only when a kernel
  pool is at 100% capacity; cluster returns `503` only when no Raft leader is currently visible. Refreshes
  the capacity/collections gauges on every call (O(1)).
- There is **no dedicated `/ready` endpoint**. Cluster mode has an internal startup `ReadinessGate`
  (`cluster_server.rs`) that every write/read handler checks before serving from a state machine that
  hasn't yet caught up to its own startup-committed index — but this gate's state is not exposed on any
  endpoint today. Adding one is explicitly out of scope for Phase 1 (see "Scope exclusions" in the phase
  brief) and is a Phase 3 candidate.

## Determinism guarantees (verified for every change in this phase)

Every metric call added or modified in Phase 1 reads already-computed, already-mutated state **after**
the deterministic kernel call returns (the same pattern `Engine::update_prometheus_metrics` already used
before this phase), or wraps a `std`-side I/O boundary (an `fsync` duration, a replay duration, an HTTP
handler's hash computation) that has no bearing on the BLAKE3 state hash. None of it feeds into
`KernelEvent` construction, the audit log, or anything replayed. `crates/valori-kernel` itself was **not
modified** in this phase — confirmed via `git diff --stat -- crates/valori-kernel` returning empty — so
the `no_std` boundary, the WAL wire format, write-acknowledgement semantics, flush cadence, synchronization
policy, event ordering, and error-propagation types are all unchanged. `metrics::counter!`/`gauge!`/
`histogram!` calls are infallible, lock-free, no-ops when no recorder is installed (confirmed by
`metrics` 0.21's own design — every call site added in this phase runs identically whether or not
`init_telemetry()` was ever called), which is what makes "monitoring availability is not a dependency of
database availability" true without any extra code to enforce it.

## Security considerations

`GET /metrics` is unauthenticated on both routers, by the same design rationale as `GET /health` (load
balancer / orchestrator probes must work without a bearer token). This was true before Phase 1 and is
**unchanged** — securing it would need either a separate, unauthenticated-probe-preserving mechanism
(e.g. a private listener bound to a different port/interface than the public API) or a documented
breaking change to how every existing deployment reaches `/metrics`. That decision is explicitly deferred
as a **Phase 2 prerequisite** (see below) rather than made unilaterally here. In the meantime:

- The root `Dockerfile` exposes port `3000` (HTTP, carries `/metrics`) and `3100` (Raft gRPC). Nothing in
  the provided `docker-compose*.yml` files puts a reverse proxy or network boundary between `/metrics` and
  the outside world — an operator who exposes port 3000 publicly exposes `/metrics` publicly.
- No metric added or modified in this phase carries customer-controlled data: no collection name, record
  id, request id, query text, raw URL, or API key ever appears as a label value or in a metric name (see
  the cardinality correction above). Prometheus's text exposition format for every metric in this catalog
  reveals only aggregate operational counts/durations/sizes.
- A production deployment that cannot tolerate an unauthenticated `/metrics` on its public network
  interface should bind `VALORI_BIND` to a private interface and front the public API separately, or wait
  for the dedicated metrics-auth/private-listener work this document flags as a Phase 2 prerequisite.

## Known limitations

- `valori_event_commit_duration_seconds` only covers `commit_event_ns` (single-event commits); batch
  commits are counted toward `valori_events_committed_total` but have no duration histogram of their own
  in this phase.
- Local-disk snapshot save on the **cluster** router's own save path has no size gauge (see "Snapshots"
  above) — a pre-existing, symmetric gap, not newly introduced.
- `GET /metrics` has no Prometheus `summary`/quantile output for any histogram in this catalog —
  `metrics-exporter-prometheus` renders every histogram as a fixed-bucket Prometheus `histogram` (`_bucket`
  /`_sum`/`_count` series, default bucket boundaries), never a `summary`. This is the correct shape for
  Grafana/PromQL `histogram_quantile()` queries; it is noted here only because a future phase's dashboard
  work should not assume quantile fields are already computed server-side.
- No alert rules exist anywhere in this repository. Sensible thresholds (e.g. `valori_record_fill_ratio >
  0.9`, no Raft leader for >60s, `valori_raft_state_hash_match == 0`) are a product/ops decision this
  document does not invent values for.

## Phase 2 prerequisites

1. A decision on securing `/metrics` (private listener vs. bearer-token exemption review vs. documented
   "expose only on a private network" operational guidance) before any Cloud-managed-worker deployment
   relies on scraping it over a shared network.
2. HTTP request-level middleware (route/method/status counters and latency histograms) — explicitly out
   of scope for Phase 1.
3. A dedicated `GET /ready` endpoint exposing the cluster `ReadinessGate`'s internal state.
4. A tenant-scoped statistics API (`/v1/stats` or similar) — `/v1/usage` today is whole-node, not
   per-collection/per-project.
