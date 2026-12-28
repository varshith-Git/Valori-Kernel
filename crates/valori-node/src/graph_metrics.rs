// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.4 — graph engine operation instrumentation.
//!
//! Same RAII pattern as `vector_metrics::VectorOpGuard`, instrumented in
//! `routes/graph.rs` — the SHARED handler bodies already used by both
//! `server.rs` and `cluster_server.rs` (see AGENTS.md's "Shared-handler
//! pattern" section), so one instrumentation point here covers both
//! routers, unlike the vector-operation handlers which aren't unified yet.
//!
//! `valori_graph_node_create_total`, `valori_graph_edge_create_total`,
//! `valori_graph_traversal_nodes`, `valori_graph_traversal_edges`, and the
//! pre-existing `valori_graphrag_total` are PRE-EXISTING metrics and are
//! left completely unchanged by this phase — their semantics are exactly
//! what they were before.
//!
//! **Deliberately not added**: `valori_graph_traversal_visited_nodes` and
//! `valori_graph_traversal_limit_hits_total` (as literally proposed in the
//! WP2.4 brief). The brief itself qualifies this: "Expose accurate node and
//! edge counts where authoritative, inexpensive counters already exist" —
//! there is no existing "nodes visited before a max_nodes/max_edges budget
//! truncated the traversal" count surfaced anywhere in the current subgraph
//! expansion path (`GraphOps::subgraph`'s implementations return only the
//! final, already-budgeted node/edge sets). Fabricating a "visited" number
//! identical to the returned-count would misrepresent exactly the
//! distinction this metric exists to show, and computing a genuinely
//! separate visited-count would need re-deriving traversal internals this
//! phase is explicitly told not to touch ("do not perform database scans or
//! additional graph traversals for monitoring purposes"). Documented as a
//! Phase 3 prerequisite, not silently dropped.
//!
//! **GraphRAG / nested operations**: `/v1/graphrag` and the hybrid
//! vector+graph retrieval path call into the same vector-search and
//! graph-traversal code this phase instruments elsewhere, but do NOT also
//! increment `valori_graph_operations_total`/`valori_vector_operations_total`
//! for their internal sub-steps — only `valori_graphrag_total` (pre-existing,
//! unchanged) fires for the GraphRAG request itself. One GraphRAG request is
//! one GraphRAG-counter increment, not also one vector-search-counter
//! increment and one graph-traversal-counter increment, because GraphRAG's
//! internal vector/graph calls go through `KernelState`/`GraphOps`
//! implementation methods directly, not through the same HTTP handlers this
//! phase instruments — so there is no double-counting to avoid in the first
//! place, by construction, not by added bookkeeping.

use std::time::Instant;

pub struct GraphOpGuard {
    operation: &'static str,
    start: Instant,
    outcome: &'static str,
}

impl GraphOpGuard {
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

impl Drop for GraphOpGuard {
    fn drop(&mut self) {
        metrics::counter!(
            "valori_graph_operations_total",
            1u64,
            "operation" => self.operation,
            "outcome" => self.outcome
        );
        metrics::histogram!(
            "valori_graph_operation_duration_seconds",
            self.start.elapsed().as_secs_f64(),
            "operation" => self.operation
        );
    }
}
