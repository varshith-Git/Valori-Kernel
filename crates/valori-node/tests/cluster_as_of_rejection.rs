// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP3 §3 — "prevent silently ignored fields that affect security or
//! correctness." `as_of` / `as_of_log_index` (point-in-time search, see
//! `tests/api_as_of.rs`) is a standalone-only capability: cluster mode has
//! no equivalent event-log replay path. Before this test, cluster's
//! `SearchRequest` had no such fields at all, so serde silently dropped them
//! and the search ran against *current* state — a caller doing a historical
//! audit against a cluster node would get back the wrong answer with no
//! indication anything was skipped. Cluster now parses both fields and
//! rejects the request outright when either is present.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use std::time::Duration;
use tower::ServiceExt;

use valori_consensus::types::ValoriNode;
use valori_node::cluster::{bootstrap_cluster, ClusterConfig, ClusterHandle};
use valori_node::cluster_server::build_cluster_router;

const DIM: usize = 4;

async fn boot() -> ClusterHandle {
    let cfg = ClusterConfig {
        node_id: 1,
        raft_bind: "127.0.0.1:0".into(),
        members: [(
            1,
            ValoriNode {
                api_addr: "10.0.0.1:3000".into(),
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
    handle
}

async fn post(
    router: axum::Router,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let resp = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::json!(null)),
    )
}

async fn create_collection(handle: &ClusterHandle, name: &str) {
    let router = build_cluster_router(handle, None);
    let (sc, body) = post(
        router,
        "/v1/namespaces",
        serde_json::json!({"name": name, "dimension": DIM, "metric": "squared_l2"}),
    )
    .await;
    assert!(sc.is_success(), "create collection failed: {sc} {body}");
}

#[tokio::test]
async fn search_with_as_of_timestamp_is_rejected_not_silently_live() {
    let handle = boot().await;
    create_collection(&handle, "default").await;

    let router = build_cluster_router(&handle, None);
    let (sc, body) = post(
        router,
        "/search",
        serde_json::json!({
            "query": [0.0, 0.0, 0.0, 0.0],
            "k": 3,
            "collection": "default",
            "as_of": "2020-01-01T00:00:00Z",
        }),
    )
    .await;
    assert_eq!(sc, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("not supported in cluster mode"),
        "body: {body}"
    );
}

#[tokio::test]
async fn search_with_as_of_log_index_is_rejected_not_silently_live() {
    let handle = boot().await;
    create_collection(&handle, "default").await;

    let router = build_cluster_router(&handle, None);
    let (sc, body) = post(
        router,
        "/search",
        serde_json::json!({
            "query": [0.0, 0.0, 0.0, 0.0],
            "k": 3,
            "collection": "default",
            "as_of_log_index": 1,
        }),
    )
    .await;
    assert_eq!(sc, StatusCode::BAD_REQUEST, "body: {body}");
}

#[tokio::test]
async fn search_without_as_of_still_works() {
    let handle = boot().await;
    create_collection(&handle, "default").await;

    let router = build_cluster_router(&handle, None);
    let (sc, body) = post(
        router,
        "/search",
        serde_json::json!({
            "query": [0.0, 0.0, 0.0, 0.0],
            "k": 3,
            "collection": "default",
            "consistency": "local",
        }),
    )
    .await;
    assert!(sc.is_success(), "body: {body}");
}
