// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 3 WP3.2/WP3.10 — `GET /v1/stats` on a REAL single-node cluster
//! (same `bootstrap_cluster` harness `cluster_boot.rs`/`readiness.rs`
//! already use). The shared handler logic (`routes/stats.rs`) is already
//! exhaustively tested on the standalone router in `stats_api.rs`; this
//! file covers only what's cluster-specific: `StatsOps for DataPlaneState`'s
//! cross-shard summation and the `mode`/`replication` fields.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use std::time::Duration;
use tower::ServiceExt;

use valori_consensus::types::ValoriNode;
use valori_node::cluster::{bootstrap_cluster, ClusterConfig};
use valori_node::cluster_server::build_cluster_router;

#[tokio::test]
async fn cluster_node_stats_reports_mode_and_replication() {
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

    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/stats")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["scope"], "node");
    assert_eq!(body["mode"], "cluster");
    assert!(body["ready"]["ready"].as_bool().unwrap());
    assert_eq!(
        body["replication"]["leader"], 1,
        "the self-elected leader must be reported: {body}"
    );
    assert!(
        body["storage"]["snapshot_bytes"].as_u64() == Some(0),
        "cluster-mode snapshot_bytes is a documented 0, not fabricated: {body}"
    );
}
