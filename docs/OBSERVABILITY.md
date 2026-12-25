# Observability

This document describes the metrics, logging, and health/readiness surfaces `valori-node` exposes
today, and the semantics behind each one. It is written as of **Phase 1.5** of the observability
initiative ("principal engineering review and verification" of Phase 1's "repair existing instrumentation
and establish metric correctness") — see the phase's implementation notes for what changed and why.
Phase 1.5 is a verification pass over Phase 1: it corrects two Phase-1-era claims that didn't survive
re-inspection (see "Histogram shape" below and the cardinality section), and closes the measurement gaps
Phase 1 left open (real cardinality numbers, real rendered histogram output, a real determinism
regression test, real instrumentation-overhead numbers) rather than re-auditing the whole repository.
Dashboards, a Docker Compose monitoring profile, tenant-scoped statistics APIs, and HTTP request-level
middleware are **not** covered here; they are later phases and do not exist in this codebase yet.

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
observability one — flagged below under "Phase 2 prerequisites," not implemented here (this phase's
brief: "do not modify snapshot persistence... semantics").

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

## Histogram shape and bucket configuration (Phase 1.5)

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
function (not a re-typed copy) so what's tested is the exact production configuration. The suffix match is
deliberate and narrow: count-shaped histograms in this codebase (`valori_graph_traversal_nodes/edges`,
`valori_graphrag_seed_count/expanded_nodes/expanded_edges`) do **not** end in `_duration_seconds` and are
untouched — they keep rendering as summaries, which is out of scope for this phase (the brief asked about
*duration* metrics specifically).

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
  (`INVARIANTS.md` I-11), not a private field read off the committer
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

## Private metrics listener — design (Phase 2 prerequisite, not implemented here)

Per this phase's brief: design only. `GET /metrics` and `GET /health` are registered as ordinary routes on
the same router (and therefore the same bound address, `VALORI_BIND`, default `0.0.0.0:3000`) as every
data-plane endpoint, in both `server.rs` and `cluster_server.rs` — there is currently no separate listener
for them.

**Proposed shape**, evaluated against the current startup lifecycle (`main.rs` builds one router, binds
one `TcpListener`, and calls `axum::serve` once per process — both standalone and cluster):

- Add a second, optional `axum::serve` task bound to a second address (`VALORI_METRICS_BIND`, proposed
  default `127.0.0.1:9091` — loopback, not `0.0.0.0`, so a container must explicitly map/expose it rather
  than inheriting the main port's exposure) carrying only `/health` and `/metrics`, built from the same
  `telemetry::get_metrics()`/health-handler functions already used on the main router (no duplicated
  logic — same handlers, second route table).
- **Backward compatibility**: `/metrics` and `/health` stay registered on the main router too, unchanged,
  by default. A new `VALORI_METRICS_PRIVATE_ONLY=1` (name tentative) would be the explicit, documented
  breaking opt-in to remove them from the public router — never the default, so no existing deployment's
  monitoring breaks on upgrade without an operator opting in.
- **Startup/shutdown**: spawn the second listener as a sibling `tokio::spawn`'d task alongside the main
  `axum::serve` future (the same pattern `main.rs` already uses for the process-metrics sampler and the
  snapshot-autosave task), joined via `tokio::select!` so either task exiting (error or graceful shutdown
  signal) triggers the other's shutdown — not two independent `.await`s where one leaking would leave the
  process half-alive.
- **Port conflicts**: `VALORI_METRICS_BIND` defaulting to a *different* port (9091) from `VALORI_BIND`
  (3000) means no conflict with the existing listener; a bind failure on the metrics port specifically
  (e.g. port already in use) must be distinguished from a bind failure on the main port — the main port
  failing is fatal (existing behavior, unchanged); the metrics port failing should **not** take down the
  database. Proposed: log an error and continue serving the main router without the private listener
  (metrics still reachable on the main router unless `VALORI_METRICS_PRIVATE_ONLY` was also set, in which
  case that combination is a startup-time configuration error worth failing fast on, since the operator
  explicitly asked for metrics to be private-only and that promise can't be kept).
- **Failure isolation**: a panic or hang inside the metrics listener's task (e.g. a slow Prometheus
  scraper) must not block the main router's `tokio::spawn`'d task from serving data-plane traffic — true
  today of any two independent `tokio::spawn` tasks sharing the same engine lock only via the handlers'
  own existing `RwLock`, not a new concern this design introduces, but worth stating as a requirement
  explicitly since it's exactly the thing a naive "just add another route to the same router" approach
  would violate the deployment defaults above (Docker/native default to loopback-private; the public
  router's existing `VALORI_CORS_ORIGIN` / `VALORI_AUTH_TOKEN` semantics are unaffected either way — this
  listener carries no data-plane routes to protect).
- **Docker/Cloud**: `Dockerfile`/`docker-compose*.yml` would need `EXPOSE 9091` added explicitly (not
  automatic) and a compose network note that only a monitoring-profile service, not the public-facing
  one, binds to it — this is Phase 2 Docker-Compose-monitoring-profile work, not implemented here.

This is a design, not code — no listener was added in this phase.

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
- Cluster mode's `/v1/snapshot/save` does not write a snapshot to local disk at all (see "Snapshots"
  above) — there is no size to gauge, and whether it should gain a write path is a Phase 2 decision, not
  an observability gap this phase closes.
- See "Histogram shape and bucket configuration" above for what every `_duration_seconds` histogram
  actually renders as today (a Phase 1.5 correction to this document's own earlier claim here).
- `metrics-exporter-prometheus` has no API this codebase calls to deregister a series: a dropped
  collection's prior `collection`-labeled series (cluster ANN metrics) stay registered for the life of the
  process. Bounded by the same 1024-collection lifetime cap as collection creation itself (see "Cardinality
  budget by metric family" above) — not unbounded, but not released early either.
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
5. Implement the private metrics listener design above (`VALORI_METRICS_BIND`), once the securing
   decision in (1) is made.
6. A product/durability decision on whether cluster mode's `/v1/snapshot/save` should gain an actual
   local-disk write path (today it only returns a hash — see "Snapshots" above); if it does, instrument
   it the same way `Engine::save_snapshot` is instrumented today.
7. A cluster integration-test harness (none exists in this workspace today) to measure the
   `collection`-labeled ANN metric family's real series growth end-to-end, rather than relying on the
   analytical bound in "Cardinality budget by metric family" above.
