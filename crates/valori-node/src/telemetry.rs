// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use std::sync::OnceLock;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

static PROM_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

/// Bucket boundaries, in seconds, applied to every metric whose name ends in
/// `_duration_seconds` (Phase 1.5 verification finding: without this,
/// `metrics-exporter-prometheus` 0.12 renders every histogram as a
/// Prometheus *summary* with only a `quantile="0"`/`quantile="1"` sample —
/// i.e. min/max, not real quantiles — and `histogram_quantile()` in PromQL
/// does not work against it at all, since that function requires `_bucket`
/// series). Span: 100µs (in-memory kernel apply, NVMe fsync) to 60s (a full
/// WAL replay or snapshot write on a large, slow-disk deployment at
/// startup/shutdown). One shared ladder across every duration metric in the
/// workspace, denser at the low end where commit/fsync operations live,
/// because every current duration metric's real range fits inside it and a
/// second, metric-specific bucket set isn't justified by any metric actually
/// falling outside this range.
pub const DURATION_BUCKETS: &[f64] = &[
    0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
    60.0,
];

/// Bucket boundaries for COUNT-shaped histograms (items/records/nodes, never
/// seconds) — Phase 2 WP2.7: "duration and count distributions must use
/// different appropriate bucket configurations." Spans 1 to 5000 — 5000 is
/// `MAX_SEARCH_K`/`MAX_SEARCH_K`-equivalent elsewhere (`server.rs`'s hard
/// ceiling on a single search's `k`), the largest count any of these metrics
/// can legitimately report today.
pub const COUNT_BUCKETS: &[f64] = &[
    1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0,
];

/// Every metric name this bucket ladder applies to. Listed explicitly
/// (`Matcher::Full`, not a suffix/prefix rule) because these names don't
/// share a naming convention the way every duration metric ends in
/// `_duration_seconds` — `valori_graph_traversal_nodes`/`_edges` predate
/// this phase and were never going to be renamed just to fit a suffix rule.
pub const COUNT_METRIC_NAMES: &[&str] = &[
    "valori_vector_batch_size",
    "valori_vector_search_result_count",
    "valori_graph_traversal_nodes",
    "valori_graph_traversal_edges",
];

/// Apply [`DURATION_BUCKETS`] to every `_duration_seconds` metric and
/// [`COUNT_BUCKETS`] to every name in [`COUNT_METRIC_NAMES`]. Shared between
/// `init_telemetry()` and tests so a test verifies the exact production
/// bucket configuration, not a re-typed copy of it.
pub fn configure_histogram_buckets(builder: PrometheusBuilder) -> PrometheusBuilder {
    let mut builder = builder
        .set_buckets_for_metric(
            Matcher::Suffix("_duration_seconds".to_string()),
            DURATION_BUCKETS,
        )
        .expect("DURATION_BUCKETS is a non-empty, valid static bucket list");
    for name in COUNT_METRIC_NAMES {
        builder = builder
            .set_buckets_for_metric(Matcher::Full(name.to_string()), COUNT_BUCKETS)
            .expect("COUNT_BUCKETS is a non-empty, valid static bucket list");
    }
    builder
}

/// Initialize telemetry (logs + metrics)
pub fn init_telemetry() {
    // 1. Initialize Tracing (Logs)
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            std::env::var("RUST_LOG")
                .unwrap_or_else(|_| "valori_node=debug,tower_http=debug".into()),
        ))
        .with(tracing_subscriber::fmt::layer())
        .init();

    // 2. Initialize Metrics (Prometheus)
    let builder = configure_histogram_buckets(PrometheusBuilder::new());
    let handle = builder
        .install_recorder()
        .expect("failed to install Prometheus recorder");

    // Store handle for /metrics endpoint
    if PROM_HANDLE.set(handle).is_err() {
        tracing::warn!("Prometheus handle already set. Telemetry re-initialized?");
    }

    // ── Event / WAL metrics ───────────────────────────────────────────────────
    // Logical commit path (EventCommitter::commit_event_ns / commit_batch_ns).
    metrics::describe_counter!(
        "valori_events_committed_total",
        "Total number of events committed to the event log (logical count — \
         one per event, whether written via a single commit or as part of a \
         batch). Does not by itself imply the event has been fsynced to \
         disk; see valori_wal_fsync_total/VALORI_WAL_FLUSH_EVERY."
    );
    metrics::describe_histogram!(
        "valori_event_commit_duration_seconds",
        "Time to commit a single event via commit_event_ns (shadow apply, \
         live apply, and the inline fsync when the write buffer is full). \
         Batch commits (commit_batch_ns) are counted in \
         valori_events_committed_total but not in this histogram — a batch \
         always fsyncs immediately regardless of VALORI_WAL_FLUSH_EVERY and \
         has a different latency shape."
    );
    // Physical WAL durability path (EventLogWriter). Distinct from the
    // logical counter above: under VALORI_WAL_FLUSH_EVERY > 1, N committed
    // events can share a single fsync.
    metrics::describe_histogram!(
        "valori_wal_fsync_duration_seconds",
        "Wall-clock time of one physical fsync(2) of the live WAL segment. \
         One sample per actual fsync syscall, not per committed event."
    );
    metrics::describe_counter!(
        "valori_wal_fsync_total",
        "Number of physical fsync(2) calls against the live WAL segment. \
         Under the default VALORI_WAL_FLUSH_EVERY=1 this tracks \
         valori_events_committed_total 1:1; under an operator's explicit \
         batching opt-in it is lower, by design. Excludes fsyncs performed \
         during log rotation."
    );
    metrics::describe_counter!(
        "valori_wal_fsync_failures_total",
        "Number of physical fsync(2) calls that returned an I/O error."
    );
    metrics::describe_counter!(
        "valori_wal_write_failures_total",
        "Number of WAL append failures on the write-before-fsync path \
         (entry serialization or the write(2)/flush before fsync), distinct \
         from an fsync failure proper."
    );
    metrics::describe_gauge!(
        "valori_snapshot_size_bytes",
        "Size in bytes of the most recently, successfully written snapshot \
         — local disk (EventCommitter/Engine::save_snapshot) or object-store \
         upload, whichever happened last. Never updated on a failed save, so \
         it always reflects the last snapshot actually on disk/in the store."
    );
    // Snapshot encode+write duration for the local-disk and object-store
    // snapshot paths respectively. Already emitted before this phase
    // (server.rs's object-store upload handlers); documented here so
    // /metrics carries correct HELP/TYPE for them.
    metrics::describe_histogram!(
        "valori_snapshot_duration_seconds",
        "Wall-clock time of a full snapshot operation (encode, upload, and \
         prune where applicable) — the object-store snapshot-upload path."
    );
    // Proof/receipt endpoints. `generated` = freshly computed on this call
    // (a BLAKE3 hash over current state, or over the event-log file);
    // `served` = read back from the in-process ReceiptStore without
    // recomputing anything. These are never the same request.
    metrics::describe_counter!(
        "valori_proofs_generated_total",
        "Number of proofs computed fresh on this request (state hash or \
         event-log hash), labeled by kind. Does not include receipts read \
         from the ReceiptStore — see valori_proofs_served_total."
    );
    metrics::describe_counter!(
        "valori_proofs_served_total",
        "Number of already-generated receipts returned from the in-process \
         ReceiptStore (GET /v1/proof/receipt[/:id]), labeled by kind. Only \
         incremented when a receipt was actually found and returned (never \
         on a 404/forbidden response)."
    );
    metrics::describe_histogram!(
        "valori_replay_duration_seconds",
        "Time spent replaying the event log on startup/recovery \
         (recover_from_event_log — the canonical event-log path). Distinct \
         from valori_wal_replay_duration_seconds, which covers the legacy \
         WAL-only fallback; a given recovery uses exactly one of the two."
    );
    metrics::describe_counter!(
        "valori_replay_failures_total",
        "Number of event-log recovery attempts that failed (malformed log, \
         chain break, or a rejected event during replay)."
    );
    metrics::describe_histogram!(
        "valori_wal_replay_duration_seconds",
        "Time spent replaying the legacy WAL-only fallback path \
         (valori-state's replay_wal) — used only when a deployment has no \
         event log configured. See valori_replay_duration_seconds for the \
         canonical event-log path."
    );

    // ── Raft cluster gauges (Phase 2.10c; updated by the metrics watcher) ─────
    metrics::describe_gauge!("valori_raft_term", "Current Raft term on this node");
    metrics::describe_gauge!(
        "valori_raft_current_leader",
        "Node id of the leader this node currently sees (0 = none)"
    );
    metrics::describe_gauge!(
        "valori_raft_is_leader",
        "1 when this node is the leader, else 0"
    );
    metrics::describe_gauge!(
        "valori_raft_last_log_index",
        "Highest Raft log index appended on this node"
    );
    metrics::describe_gauge!(
        "valori_raft_last_applied_index",
        "Highest Raft log index applied to the kernel; the gap to last_log_index is apply lag"
    );
    metrics::describe_gauge!(
        "valori_raft_snapshot_index",
        "Log index covered by the most recent Raft snapshot"
    );
    metrics::describe_gauge!(
        "valori_raft_purged_index",
        "Highest Raft log index removed by compaction"
    );

    // ── KernelState capacity gauges (updated on /health and /metrics) ─────────
    metrics::describe_gauge!(
        "valori_records_live",
        "Number of live (non-deleted) records in the store"
    );
    metrics::describe_gauge!(
        "valori_records_capacity",
        "Maximum records allowed (VALORI_MAX_RECORDS)"
    );
    metrics::describe_gauge!(
        "valori_record_fill_ratio",
        "Live records divided by capacity (0.0–1.0); alert above 0.9"
    );
    metrics::describe_gauge!("valori_nodes_live", "Number of live graph nodes");
    metrics::describe_gauge!(
        "valori_nodes_capacity",
        "Maximum nodes allowed (VALORI_MAX_NODES)"
    );
    metrics::describe_gauge!(
        "valori_node_fill_ratio",
        "Live nodes divided by capacity (0.0–1.0)"
    );
    metrics::describe_gauge!("valori_edges_live", "Number of live graph edges");
    metrics::describe_gauge!(
        "valori_edges_capacity",
        "Maximum edges allowed (VALORI_MAX_EDGES)"
    );
    metrics::describe_gauge!(
        "valori_edge_fill_ratio",
        "Live edges divided by capacity (0.0–1.0)"
    );
    metrics::describe_gauge!("valori_collections", "Number of registered collections");
    metrics::describe_gauge!(
        "valori_event_log_height",
        "Number of committed events in the event journal"
    );

    // ── Cross-replica state-hash agreement ────────────────────────────────────
    metrics::describe_gauge!(
        "valori_raft_state_hash_match",
        "1 when all reachable peers agree on this node's BLAKE3 state hash, 0 on divergence"
    );
    metrics::describe_counter!(
        "valori_raft_divergence_detections_total",
        "Number of times this node detected a state-hash mismatch with any peer"
    );

    // ── Cluster ANN index lifecycle (Phase 4.4) ──────────────────────────────
    metrics::describe_counter!(
        "valori_cluster_ann_build_started_total",
        "Number of node-local ANN index builds started (labels: collection, index_type)"
    );
    metrics::describe_counter!(
        "valori_cluster_ann_build_completed_total",
        "Number of node-local ANN index builds that completed and activated (labels: collection, index_type)"
    );
    metrics::describe_counter!(
        "valori_cluster_ann_build_failed_total",
        "Number of node-local ANN index builds that failed (labels: collection, index_type)"
    );
    metrics::describe_histogram!(
        "valori_cluster_ann_build_duration_seconds",
        "Wall-clock seconds for a node-local ANN build (labels: collection)"
    );
    metrics::describe_gauge!(
        "valori_cluster_ann_generation_active",
        "Currently active local ANN index generation number (labels: collection)"
    );
    metrics::describe_counter!(
        "valori_cluster_ann_stale_activation_skipped_total",
        "Number of builds that finished but were discarded because the desired generation advanced (labels: collection)"
    );
    metrics::describe_counter!(
        "valori_cluster_ann_search_fallback_total",
        "Number of cluster searches that fell back to exact brute-force because no ANN index was active (labels: collection)"
    );

    // ── Phase 2 WP2.2: HTTP request instrumentation (http_metrics.rs) ──────────
    metrics::describe_counter!(
        "valori_http_requests_total",
        "Total HTTP requests reaching the data-plane router (labels: method, route, \
         status_class — route is the axum-matched route template, never a literal path). \
         Excludes /metrics and /health, which are monitoring traffic, not database traffic."
    );
    metrics::describe_histogram!(
        "valori_http_request_duration_seconds",
        "Seconds from middleware entry to the handler producing a Response — response \
         creation, not necessarily complete body delivery to the client (see http_metrics.rs). \
         Same exclusions as valori_http_requests_total."
    );
    metrics::describe_gauge!(
        "valori_http_requests_in_flight",
        "Number of requests currently being handled by the data-plane router. \
         Decremented via Drop, so a cancelled (client-disconnected) request cannot leak this gauge."
    );

    // ── Phase 2 WP2.3: vector engine operation instrumentation (vector_metrics.rs) ──
    metrics::describe_counter!(
        "valori_vector_operations_total",
        "Vector-operation attempts reaching an HTTP handler (labels: operation ∈ \
         {insert, batch_insert, search, update, delete}, outcome ∈ {success, error}). \
         One per attempt, whether or not it mutated anything — see \
         valori_vector_inserted_records_total/valori_vector_deleted_records_total for \
         actual mutation counts."
    );
    metrics::describe_histogram!(
        "valori_vector_operation_duration_seconds",
        "Seconds per vector-operation attempt (labels: operation). One sample per attempt \
         regardless of outcome."
    );
    metrics::describe_counter!(
        "valori_vector_inserted_records_total",
        "Records actually inserted (unlabeled). A successful batch insert of N adds N here \
         and 1 to valori_vector_operations_total. An idempotent replay of an already-applied \
         request_id does not add here (no new record was inserted), even though the HTTP \
         request itself still succeeds."
    );
    metrics::describe_counter!(
        "valori_vector_deleted_records_total",
        "Records actually (soft- or hard-) deleted (unlabeled)."
    );
    metrics::describe_histogram!(
        "valori_vector_batch_size",
        "Number of records in a batch-insert call (unlabeled). One observation per \
         batch-insert call, value = batch size."
    );
    metrics::describe_histogram!(
        "valori_vector_search_result_count",
        "Number of hits returned by a search call (unlabeled). One observation per \
         successful search."
    );

    // ── Phase 2 WP2.4: graph engine operation instrumentation (graph_metrics.rs) ──
    metrics::describe_counter!(
        "valori_graph_operations_total",
        "Graph-operation attempts reaching the shared routes/graph.rs handlers (labels: \
         operation ∈ {node_create, edge_create, node_delete, traversal}, outcome ∈ \
         {success, error}). One instrumentation point covers both standalone and cluster, \
         since these handlers are already shared between both routers."
    );
    metrics::describe_histogram!(
        "valori_graph_operation_duration_seconds",
        "Seconds per graph-operation attempt (labels: operation)."
    );

    // ── Phase 2 WP2.5: index lifecycle instrumentation (index_metrics.rs) ──────
    metrics::describe_counter!(
        "valori_index_builds_total",
        "Index create/drop requests reaching the shared routes/index_lifecycle.rs handler \
         (labels: operation ∈ {create, drop}, outcome ∈ {success, error}). On the cluster \
         path this covers the request that STARTS or STOPS an async build, not the build's \
         own progress — see valori_cluster_ann_build_started_total/_completed_total/ \
         _failed_total for that. On the standalone path, start_build runs synchronously, so \
         this IS the real build outcome there."
    );
    metrics::describe_histogram!(
        "valori_index_build_duration_seconds",
        "Seconds for the create/drop HTTP request itself (labels: operation) — see the \
         valori_index_builds_total description above for the standalone-vs-cluster \
         distinction."
    );

    // ── Phase 2 WP2.6: lock contention monitoring (lock_metrics.rs) ────────────
    metrics::describe_histogram!(
        "valori_lock_wait_duration_seconds",
        "Seconds spent BLOCKED waiting to acquire a lock, for a small static allowlist of \
         lock categories (label: lock — today, only \"engine\", the standalone SharedEngine). \
         Does NOT cover how long the lock is then held — see lock_metrics.rs's module doc for \
         why that's deferred. Cluster mode is out of scope: cluster writes go through Raft \
         consensus, not an in-process lock this model fits."
    );

    // ── Liveness sentinel ─────────────────────────────────────────────────────
    // Ensure at least one gauge exists at startup before any request arrives.
    metrics::gauge!("valori_node_up", 1.0);
}

/// Get the Prometheus handle to render metrics
pub fn get_metrics() -> String {
    if let Some(handle) = PROM_HANDLE.get() {
        handle.render()
    } else {
        "# metrics not initialized".to_string()
    }
}
