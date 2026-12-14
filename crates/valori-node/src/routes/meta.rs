// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Metadata sidecar — shared bodies for `POST /v1/memory/meta/set` and
//! `GET /v1/memory/meta/get`.
//!
//! Canonical wire format (both paths, enforced here):
//! * set → `{"success": true}`. (The cluster path previously answered
//!   `{"ok": true}` — a silent wire divergence from standalone.)
//! * get → `{"target_id": …, "metadata": …}` with `metadata: null` when unset.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::api::{
    MetadataGetRequest, MetadataGetResponse, MetadataSetRequest, MetadataSetResponse,
};
use crate::api_keys::AuthContext;

fn forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": "forbidden" })),
    )
        .into_response()
}

#[async_trait::async_trait]
pub trait MetaOps: Send + Sync {
    /// Commit the metadata write (audited on both paths: standalone through
    /// `set_meta_audited`, cluster through `KernelEvent::SetMeta` via Raft).
    async fn set_meta(
        &self,
        target_id: String,
        metadata: serde_json::Value,
    ) -> Result<(), Response>;
    async fn get_meta(&self, target_id: &str) -> Option<serde_json::Value>;
}

/// WP2 B4/B5: the metadata sidecar has NO namespace/collection concept at
/// all — `target_id` is an opaque string key in a single flat, project-wide
/// map, not resolved against any collection (`Engine.metadata`/
/// `KernelState.meta` have no per-namespace partition to check a caller's
/// permitted collections against). A collection-scoped key therefore has no
/// way to be safely authorized for a *specific* `target_id` here, so both
/// endpoints require an unrestricted key — the same "project-wide
/// operation" gate used for snapshot/export/admin endpoints. This is a
/// real, documented limitation (see `docs/AUTHORIZATION.md`), not a silent
/// gap: it fails closed (reject) rather than guessing.
pub async fn meta_set<O: MetaOps>(
    ops: &O,
    ctx: &AuthContext,
    req: MetadataSetRequest,
) -> Result<Json<MetadataSetResponse>, Response> {
    ctx.authorize_project_wide().map_err(|_| forbidden())?;
    ops.set_meta(req.target_id, req.metadata).await?;
    Ok(Json(MetadataSetResponse { success: true }))
}

pub async fn meta_get<O: MetaOps>(
    ops: &O,
    ctx: &AuthContext,
    req: MetadataGetRequest,
) -> Result<Json<MetadataGetResponse>, Response> {
    ctx.authorize_project_wide().map_err(|_| forbidden())?;
    let metadata = ops.get_meta(&req.target_id).await;
    Ok(Json(MetadataGetResponse {
        target_id: req.target_id,
        metadata,
    }))
}
