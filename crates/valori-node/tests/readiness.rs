// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 3 WP3.1/WP3.10 — `GET /ready`, both routers, real behavior.
//!
//! Standalone: both outcomes (ready / capacity-full) exercised directly —
//! cheap, deterministic, no cluster needed.
//!
//! Cluster: a REAL single-node Raft cluster (`bootstrap_cluster`, the same
//! harness `cluster_boot.rs` already uses — this workspace does have one,
//! contrary to a few earlier phases' notes about ANN-specific multi-shard
//! coverage, which was a narrower claim) proves the real HTTP wiring: once
//! self-elected, `/ready` returns 200. The gate's own pure decision logic
//! (`check_applied`, catching-up vs. latched-open) is already exhaustively
//! unit-tested where `ReadinessGate` is defined
//! (`cluster_server.rs`'s own `mod tests`) — not re-tested here. The
//! "no_leader" branch this phase adds is a one-line OR with that same
//! existing gate check; deliberately engineering a real "no leader yet"
//! window in a single-node cluster is inherently racy (self-election is
//! near-instantaneous) and not attempted here — reviewed by inspection
//! instead, consistent with how `cluster_server.rs`'s own `health` handler's
//! equivalent "no_leader" condition has never had a dedicated HTTP-level
//! test in this codebase either.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tower::ServiceExt;

use valori_consensus::types::ValoriNode;
use valori_node::cluster::{bootstrap_cluster, ClusterConfig};
use valori_node::cluster_server::build_cluster_router;
use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::{build_router, SharedEngine};
use valori_node::EngineFromNodeConfig;

async fn get_ready(router: &axum::Router) -> (StatusCode, Value) {
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn standalone_ready_when_under_capacity() {
    let engine = Engine::new(&NodeConfig::default());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared, None, None);

    let (status, body) = get_ready(&router).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ready"], true);
    assert!(
        body.get("reason").is_none(),
        "reason must be absent when ready: {body}"
    );
}

#[tokio::test]
async fn standalone_not_ready_at_full_capacity() {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 1; // trivially fillable
    let engine = Engine::new(&cfg);
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared.clone(), None, None);

    // Fill the one available slot directly through the engine (no HTTP
    // round trip needed — this test is about /ready, not insert).
    {
        let mut eng = shared.write().await;
        eng.insert_record_from_f32(&[1.0, 0.0, 0.0, 0.0]).unwrap();
    }

    let (status, body) = get_ready(&router).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["ready"], false);
    assert_eq!(body["reason"], "capacity_full");
}

#[tokio::test]
async fn cluster_ready_after_self_election() {
    let cfg = ClusterConfig {
        node_id: 1,
        raft_bind: "127.0.0.1:0".into(),
        members: [(
            1,
            ValoriNode {
                api_addr: String::new(),
                raft_addr: String::new(),
            },
        )]
        .into_iter()
        .collect(),
        init: true,
        raft_log_path: None,
        tls: None,
        shard_count: 1,
    };
    let handle = bootstrap_cluster(&cfg, None, None).await.unwrap();

    handle
        .raft
        .wait(Some(Duration::from_secs(10)))
        .metrics(|m| m.current_leader == Some(1), "self-elected")
        .await
        .unwrap();

    let router = build_cluster_router(&handle, None);
    let (status, body) = get_ready(&router).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ready"], true);
}
