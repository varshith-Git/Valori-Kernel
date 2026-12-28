// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 3 WP3.2/WP3.3/WP3.4/WP3.6/WP3.7 — statistics API, shared bodies for
//! `GET /v1/namespaces/{name}/stats` and `GET /v1/stats`.
//!
//! Authorization is the existing, centralized `AuthContext` machinery — no
//! new authorization logic:
//!   - Collection stats: `ctx.authorize_collection(name)`, identical to
//!     every other collection-scoped read.
//!   - Node stats: `ctx.authorize_project_wide()` — a collection-scoped key
//!     is rejected (403) regardless of its scope tier (`read_only` included
//!     satisfies `required_scope`'s GET-is-ReadOnly rule, but
//!     `authorize_project_wide` is a SEPARATE, orthogonal check this
//!     handler calls explicitly — exactly why `/v1/usage` is NOT safe to
//!     imitate as-is: it predates this authorization model and has no such
//!     call, so a collection-scoped key CAN read it today. Left unchanged
//!     for backward compatibility per this phase's own instruction; this is
//!     a disclosed, pre-existing gap, not silently inherited here).
//!
//! Project-boundary note: within one `valori-node` process (standalone or
//! cluster), every collection visible to `StatsOps` belongs to exactly one
//! project — there is no second project's data reachable from this engine
//! at all, so "a project-scoped key must never cross project boundaries"
//! holds by construction for these two endpoints specifically. Multi-project
//! isolation across SEPARATE projects is a different layer's job (the
//! shared-hosting worker, `shared.rs`, which routes by project before ever
//! reaching one of these routers) and does not need enforcing again here.
//! `ApiKeyRecord.restricted_to_project_id` is already checked generically by
//! `auth_guard_v2`/`cluster_auth_guard` before any handler runs, so that
//! fencing applies to these endpoints too, unconditionally.
//!
//! Cost discipline (WP3.4/WP3.8 — "do not scan all records/traverse the
//! entire graph on every request"):
//!   - `records` (collection-scoped): `KernelState::iter_records_in_ns` —
//!     O(records in that collection), the intrusive per-namespace linked
//!     list already maintained for this purpose.
//!   - `graph.nodes` (collection-scoped): `KernelState::node_count_in_ns`
//!     (new in this phase) — O(nodes in that collection), same linked-list
//!     pattern.
//!   - `graph.edges` (collection-scoped): **not exposed** (`null`). No
//!     O(ns) edge-count mechanism exists (edges have no per-namespace
//!     linked list — see `node_count_in_ns`'s own doc comment in
//!     `valori-kernel`); the only existing method is O(total edges), which
//!     this phase's brief explicitly forbids paying per stats request.
//!   - Node-wide counts (`/v1/stats`): `Engine::record_count`/`node_count`/
//!     `edge_count` — these ARE whole-database scans, but at the exact same
//!     cost `/health` already pays on every call (reused, not duplicated,
//!     per WP3.6's "Prometheus and JSON statistics should consume shared
//!     underlying measurements"). One call, not one per collection.
//!   - `created_at`/`updated_at` (collection-scoped): **not exposed**
//!     (`null`) — `CollectionRegistry` carries no timestamp field today;
//!     see docs/OBSERVABILITY.md.

use axum::response::Response;

use crate::api::{
    CollectionStatsResponse, NodeStatsResponse, ReadyResponse, StatsGraphCounts, StatsIndexInfo,
    StatsStorageInfo,
};
use crate::api_keys::AuthContext;
use crate::error_codes::{collection_not_found, forbidden};

pub const SCHEMA_VERSION: u32 = 1;

/// One collection's measurable statistics. Already-computed values only —
/// never a handle back into live state (the implementation, standalone or
/// cluster, does its own reads and hands back plain data).
pub struct CollectionStatsData {
    pub namespace_id: u16,
    pub records: usize,
    pub dimension: Option<u32>,
    pub metric: Option<String>,
    pub graph_nodes: usize,
    pub index_type: Option<String>,
    pub index_ready: bool,
    pub logical_vector_bytes: u64,
    pub metadata_bytes: u64,
}

/// Node-wide statistics.
pub struct NodeStatsData {
    pub mode: &'static str,
    pub collections: usize,
    pub records: usize,
    pub graph_nodes: usize,
    pub graph_edges: usize,
    pub event_log_bytes: u64,
    pub snapshot_bytes: u64,
    pub ready: ReadyResponse,
    pub replication: Option<serde_json::Value>,
}

#[async_trait::async_trait]
pub trait StatsOps: Send + Sync {
    async fn resolve_collection(&self, name: &str) -> Option<u16>;
    async fn collection_stats(&self, namespace_id: u16) -> CollectionStatsData;
    async fn node_stats(&self) -> NodeStatsData;
}

/// `GET /v1/namespaces/{name}/stats`
pub async fn collection_stats<O: StatsOps>(
    ops: &O,
    ctx: &AuthContext,
    name: &str,
) -> Result<axum::Json<CollectionStatsResponse>, Response> {
    ctx.authorize_collection(name).map_err(|_| forbidden())?;
    let ns = ops
        .resolve_collection(name)
        .await
        .ok_or_else(|| collection_not_found(Some(name)))?;
    let d = ops.collection_stats(ns).await;
    Ok(axum::Json(CollectionStatsResponse {
        schema_version: SCHEMA_VERSION,
        scope: "collection".to_string(),
        name: name.to_string(),
        namespace_id: d.namespace_id,
        records: d.records,
        dimension: d.dimension,
        metric: d.metric,
        graph: StatsGraphCounts {
            nodes: d.graph_nodes,
            edges: None,
        },
        index: StatsIndexInfo {
            index_type: d.index_type,
            ready: d.index_ready,
        },
        storage: StatsStorageInfo {
            logical_vector_bytes: d.logical_vector_bytes,
            metadata_bytes: d.metadata_bytes,
            physical_storage_bytes: None,
        },
        created_at: None,
        updated_at: None,
    }))
}

/// `GET /v1/stats`
pub async fn node_stats<O: StatsOps>(
    ops: &O,
    ctx: &AuthContext,
) -> Result<axum::Json<NodeStatsResponse>, Response> {
    ctx.authorize_project_wide().map_err(|_| forbidden())?;
    let d = ops.node_stats().await;
    Ok(axum::Json(NodeStatsResponse {
        schema_version: SCHEMA_VERSION,
        scope: "node".to_string(),
        mode: d.mode.to_string(),
        collections: d.collections,
        records: d.records,
        graph: StatsGraphCounts {
            nodes: d.graph_nodes,
            edges: Some(d.graph_edges),
        },
        storage: crate::api::UsageStorage {
            event_log_bytes: d.event_log_bytes,
            snapshot_bytes: d.snapshot_bytes,
            total_bytes: d.event_log_bytes + d.snapshot_bytes,
        },
        ready: d.ready,
        replication: d.replication,
    }))
}
