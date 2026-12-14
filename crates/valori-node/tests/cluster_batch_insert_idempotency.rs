// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP3 §3 — the cluster path's own `BatchInsertRequest` had no `request_ids`
//! field at all, so serde silently dropped it and every item in a batch was
//! written unconditionally — even on an exact retry of an earlier request.
//! Standalone's equivalent (`tests/api_batch_idempotency.rs`) already proved
//! this worked there; these are the cluster-side mirror.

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
async fn cluster_idempotent_batch_insert_returns_same_id() {
    let handle = boot().await;
    create_collection(&handle, "default").await;
    let rid = "aabbccddeeff00112233445566778899";

    let body = serde_json::json!({
        "batch": [[0.1, 0.2, 0.3, 0.4]],
        "request_ids": [rid],
        "collection": "default",
    });

    let router = build_cluster_router(&handle, None);
    let (s1, r1) = post(router, "/v1/vectors/batch_insert", body.clone()).await;
    assert_eq!(s1, StatusCode::OK, "body: {r1}");
    let id1 = r1["ids"][0].as_u64().unwrap();

    let router = build_cluster_router(&handle, None);
    let (s2, r2) = post(router, "/v1/vectors/batch_insert", body).await;
    assert_eq!(s2, StatusCode::OK, "body: {r2}");
    let id2 = r2["ids"][0].as_u64().unwrap();

    assert_eq!(
        id1, id2,
        "duplicate request_id must return the same record ID on the cluster path too"
    );
}

#[tokio::test]
async fn cluster_mixed_batch_dedup_and_new() {
    let handle = boot().await;
    create_collection(&handle, "default").await;
    let rid_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let rid_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    let router = build_cluster_router(&handle, None);
    let (s1, r1) = post(
        router,
        "/v1/vectors/batch_insert",
        serde_json::json!({
            "batch": [[0.1, 0.2, 0.3, 0.4], [0.5, 0.6, 0.7, 0.8]],
            "request_ids": [rid_a, rid_b],
            "collection": "default",
        }),
    )
    .await;
    assert_eq!(s1, StatusCode::OK, "body: {r1}");
    let first_a = r1["ids"][0].as_u64().unwrap();
    let first_b = r1["ids"][1].as_u64().unwrap();

    // Second batch: rid_a repeats (must dedup to the same id), a new item has
    // no request_id (always a fresh write), and a third brand-new rid gets a
    // fresh write too.
    let rid_c = "cccccccccccccccccccccccccccccccc"; // 32 hex chars
    let router = build_cluster_router(&handle, None);
    let (s2, r2) = post(
        router,
        "/v1/vectors/batch_insert",
        serde_json::json!({
            "batch": [[0.1, 0.2, 0.3, 0.4], [0.9, 0.9, 0.9, 0.9], [0.2, 0.2, 0.2, 0.2]],
            "request_ids": [rid_a, serde_json::Value::Null, rid_c],
            "collection": "default",
        }),
    )
    .await;
    assert_eq!(s2, StatusCode::OK, "body: {r2}");
    let second_a = r2["ids"][0].as_u64().unwrap();
    let no_rid_item = r2["ids"][1].as_u64().unwrap();
    let fresh_c = r2["ids"][2].as_u64().unwrap();

    assert_eq!(first_a, second_a, "rid_a must dedup to the same id");
    assert_ne!(
        no_rid_item, first_b,
        "a request_id-less item is always a fresh write"
    );
    assert_ne!(
        fresh_c, first_a,
        "a brand-new request_id must get its own id"
    );
    assert_ne!(
        fresh_c, first_b,
        "a brand-new request_id must get its own id"
    );
}
