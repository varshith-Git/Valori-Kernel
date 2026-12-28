// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.5 — index lifecycle instrumentation, at the shared
//! `routes/index_lifecycle.rs` handler boundary (covers both standalone and
//! cluster, same shared-handler pattern as `routes/graph.rs`/`records.rs`).
//!
//! `valori_index_builds_total{operation,outcome}` (operation ∈
//! {create, drop}) and `valori_index_build_duration_seconds{operation}`
//! cover the HTTP REQUEST that starts or stops a build, for both routers
//! uniformly — this is intentionally NOT the same thing as the actual
//! asynchronous build's own duration/outcome on the cluster path, which is
//! already covered by the pre-existing, unchanged
//! `valori_cluster_ann_build_started_total`/`_completed_total`/
//! `_failed_total`/`_duration_seconds` family in `cluster_server.rs` (per
//! this phase's brief: "Reuse existing cluster ANN instrumentation where
//! appropriate" — those metrics already measure exactly the actual
//! build-in-progress work; duplicating them here under a new name would be
//! redundant, not additive). On the standalone path, `start_build` currently
//! builds synchronously inside the request (no separate async completion
//! event exists to instrument), so there this guard's duration IS the
//! build's real duration.
//!
//! **Deliberately not added**: `valori_index_builds_in_flight` and
//! `valori_index_build_records_total` as new, separately-tracked metrics.
//! Cluster already exposes `valori_cluster_ann_generation_active` (an active
//! generation number, not quite an in-flight count, but the closest
//! authoritative signal that already exists); a genuine in-flight gauge or a
//! records-processed counter would need new bookkeeping inside the index
//! build implementations themselves, which is out of proportion to what
//! this verification/instrumentation phase should add without a dedicated
//! design pass — flagged as a Phase 3 prerequisite, not silently dropped.

use std::time::Instant;

pub struct IndexOpGuard {
    operation: &'static str,
    start: Instant,
    outcome: &'static str,
}

impl IndexOpGuard {
    pub fn new(operation: &'static str) -> Self {
        Self {
            operation,
            start: Instant::now(),
            outcome: "error",
        }
    }

    pub fn mark_success(&mut self) {
        self.outcome = "success";
    }
}

impl Drop for IndexOpGuard {
    fn drop(&mut self) {
        metrics::counter!(
            "valori_index_builds_total",
            1u64,
            "operation" => self.operation,
            "outcome" => self.outcome
        );
        metrics::histogram!(
            "valori_index_build_duration_seconds",
            self.start.elapsed().as_secs_f64(),
            "operation" => self.operation
        );
    }
}
