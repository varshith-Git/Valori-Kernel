// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.3 — vector engine operation instrumentation.
//!
//! Instrumented at the HTTP handler boundary (same altitude as the
//! pre-existing `valori_graphrag_total`), never inside `valori-kernel` or
//! the index implementations themselves — no distance calculation, vector
//! component, or inner algorithm loop is touched, and no handler's
//! control flow, validation order, or returned `Result` value is changed by
//! using this guard; it only observes.
//!
//! `VectorOpGuard` is an RAII timer: created at the top of a handler
//! (default outcome `"error"`), `mark_success()` is called exactly at the
//! point the handler has decided to return success. Dropping it (on EITHER
//! path — explicit success marking or an early `?`/`return Err` that never
//! reaches `mark_success()`) records exactly one attempt and one duration
//! sample, which is what makes this safe to add to a multi-branch handler
//! without touching every one of its return points.
//!
//! Metrics: `valori_vector_operations_total{operation,outcome}`,
//! `valori_vector_operation_duration_seconds{operation}` (both via the
//! guard), plus call-site-specific mutation counters recorded only on the
//! success path, after the mutation has actually committed:
//! `valori_vector_inserted_records_total`, `valori_vector_deleted_records_total`
//! (both unlabeled — a count of records, not "customer requests": a batch
//! insert of 100 adds 100 here and 1 to `valori_vector_operations_total`,
//! never the reverse), `valori_vector_batch_size` (histogram, one
//! observation per batch call, value = batch size), and
//! `valori_vector_search_result_count` (histogram, one observation per
//! search call, value = number of hits returned).
//!
//! **Idempotent retries / replication**: this layer has no concept of a
//! "retry" to distinguish from a new request at all in standalone mode — a
//! retried HTTP POST looks exactly like a second request, and genuinely IS
//! a second attempt from this handler's point of view (the standalone
//! engine's own `request_id`-based idempotency, where it exists, decides
//! whether the mutation underneath actually re-applies; this layer counts
//! attempts, not post-dedup mutations, by design — see "Distinguish request
//! attempts... from actual database mutations" in the metric descriptions
//! above: `operations_total` IS the attempt counter, `inserted/deleted_total`
//! are the mutation counters, and they are already two different metrics
//! for exactly this reason). In cluster mode, `ClientRequest::request_id`
//! dedup happens inside `ValoriStateMachine::apply()` — below this HTTP
//! layer — so a retried write that the state machine recognizes as a
//! duplicate still counts once here (one HTTP attempt) and the
//! mutation-count metrics are incremented by the handler only when the
//! underlying call reports success, which a deduplicated retry still does
//! (idempotent success) — this layer cannot distinguish "newly applied" from
//! "already applied, returned the same success" without the state machine
//! surfacing that distinction, which it does not do today. Documented as a
//! known limitation, not silently assumed away.
//!
//! Replication does not multiply these counts: they are recorded once, at
//! the HTTP handler that received the client's request, never inside the
//! Raft apply path or on follower nodes replaying committed entries.

use std::time::Instant;

pub struct VectorOpGuard {
    operation: &'static str,
    start: Instant,
    outcome: &'static str,
}

impl VectorOpGuard {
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

impl Drop for VectorOpGuard {
    fn drop(&mut self) {
        metrics::counter!(
            "valori_vector_operations_total",
            1u64,
            "operation" => self.operation,
            "outcome" => self.outcome
        );
        metrics::histogram!(
            "valori_vector_operation_duration_seconds",
            self.start.elapsed().as_secs_f64(),
            "operation" => self.operation
        );
    }
}
