// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 3 WP3.2-3.4/WP3.10 — statistics API: real recorded values and real
//! tenant-isolation enforcement, standalone router (shared handler — see
//! routes/stats.rs's module doc for the cluster side, which reuses the
//! identical shared functions).

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;

use valori_node::api_keys::KeyStore;
use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::{build_router_with_keys, SharedEngine};
use valori_node::EngineFromNodeConfig;

const ADMIN_TOKEN: &str = "admin-token-for-stats-tests-only-00000";

async fn req(
    router: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let resp = router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn post_json(
    router: &axum::Router,
    uri: &str,
    token: &str,
    body: Value,
) -> (StatusCode, Value) {
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header("authorization", format!("Bearer {token}"))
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
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn collection_stats_report_accurate_counts() {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 1000;
    cfg.max_nodes = 100;
    cfg.max_edges = 100;
    let engine = Engine::new(&cfg);
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router_with_keys(
        shared,
        Some(ADMIN_TOKEN.to_string()),
        None,
        Arc::new(KeyStore::new(None)),
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );

    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        ADMIN_TOKEN,
        serde_json::json!({"name": "widgets", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    for i in 0..3 {
        let (status, body) = post_json(
            &router,
            "/v1/records",
            ADMIN_TOKEN,
            serde_json::json!({"values": [i as f32, 0.0, 0.0, 0.0], "collection": "widgets"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = post_json(
        &router,
        "/v1/graph/node",
        ADMIN_TOKEN,
        serde_json::json!({"kind": 0, "collection": "widgets"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/widgets/stats",
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["scope"], "collection");
    assert_eq!(body["name"], "widgets");
    assert_eq!(body["records"], 3, "{body}");
    assert_eq!(body["graph"]["nodes"], 1, "{body}");
    assert!(
        body["graph"].get("edges").is_none() || body["graph"]["edges"].is_null(),
        "collection-scoped edge count must be absent/null, not fabricated: {body}"
    );
    assert_eq!(body["dimension"], 4);
    assert_eq!(body["metric"], "squared_l2");
    assert!(
        body.get("created_at").is_none(),
        "created_at must be absent, not a fabricated zero: {body}"
    );
}

#[tokio::test]
async fn collection_stats_404_for_unknown_collection() {
    let engine = Engine::new(&NodeConfig::default());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router_with_keys(
        shared,
        Some(ADMIN_TOKEN.to_string()),
        None,
        Arc::new(KeyStore::new(None)),
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );
    let (status, _body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/no-such-collection/stats",
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn collection_scoped_key_cannot_read_a_different_collections_stats() {
    let engine = Engine::new(&NodeConfig::default());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let key_store = Arc::new(KeyStore::new(None));
    let router = build_router_with_keys(
        shared,
        Some(ADMIN_TOKEN.to_string()),
        None,
        key_store,
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );

    for name in ["alpha", "beta"] {
        let (status, body) = post_json(
            &router,
            "/v1/namespaces",
            ADMIN_TOKEN,
            serde_json::json!({"name": name, "dimension": 4, "metric": "squared_l2"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let (status, body) = post_json(
        &router,
        "/v1/keys",
        ADMIN_TOKEN,
        serde_json::json!({"scope": "read_only", "collections": ["alpha"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let scoped_token = body["token"].as_str().unwrap();

    // Allowed: its own collection.
    let (status, body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/alpha/stats",
        Some(scoped_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Denied: a collection outside its scope — must be 403, and the 404 path
    // (collection genuinely doesn't exist) must not be reachable as a way to
    // distinguish "doesn't exist" from "exists but you can't see it" for an
    // UNAUTHORIZED collection name the key never held.
    let (status, body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/beta/stats",
        Some(scoped_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn node_stats_available_to_unrestricted_identity() {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 100;
    let engine = Engine::new(&cfg);
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router_with_keys(
        shared,
        Some(ADMIN_TOKEN.to_string()),
        None,
        Arc::new(KeyStore::new(None)),
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );

    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        ADMIN_TOKEN,
        serde_json::json!({"name": "a", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = req(&router, Method::GET, "/v1/stats", Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["scope"], "node");
    assert_eq!(body["mode"], "standalone");
    assert_eq!(body["collections"], 1, "exactly the one explicitly-created collection, matching /v1/usage's existing namespaces.len() convention (no implicit +1)");
    assert!(body["ready"]["ready"].as_bool().unwrap());
    assert!(
        body.get("replication").is_none(),
        "standalone must never report a replication block: {body}"
    );
}

#[tokio::test]
async fn node_stats_rejects_a_collection_scoped_key_regardless_of_tier() {
    let engine = Engine::new(&NodeConfig::default());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router_with_keys(
        shared,
        Some(ADMIN_TOKEN.to_string()),
        None,
        Arc::new(KeyStore::new(None)),
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );

    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        ADMIN_TOKEN,
        serde_json::json!({"name": "tenant-a", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Even an ADMIN-tier key is denied if it's collection-scoped — scope
    // tier and project-wide-ness are orthogonal (WP3.3's own requirement).
    let (status, body) = post_json(
        &router,
        "/v1/keys",
        ADMIN_TOKEN,
        serde_json::json!({"scope": "admin", "collections": ["tenant-a"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let scoped_admin_token = body["token"].as_str().unwrap();

    let (status, body) = req(&router, Method::GET, "/v1/stats", Some(scoped_admin_token)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a collection-scoped key, even admin-tier, must never see node-wide totals: {body}"
    );
    assert!(
        body.get("collections").is_none() && body.get("records").is_none(),
        "a forbidden response must not leak any node-wide totals in its body: {body}"
    );
}
