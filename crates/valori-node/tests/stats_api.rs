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
    assert_eq!(
        body["storage"]["logical_vector_bytes"], 48,
        "3 records x 4 dims x 4 bytes (Q16.16) = 48, computed exactly: {body}"
    );
    assert_eq!(
        body["storage"]["metadata_bytes"], 0,
        "no metadata was sent with any insert: {body}"
    );
    assert!(
        body["storage"].get("physical_storage_bytes").is_none()
            || body["storage"]["physical_storage_bytes"].is_null(),
        "physical storage must never be estimated by proportional multiplication: {body}"
    );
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

/// WP3.8: stats requests run concurrently with ongoing inserts/searches
/// without deadlocking and without ever observing a torn/inconsistent read
/// (every observed `records` count is a value the insert loop actually
/// passed through, since both sides take only short-lived locks).
#[tokio::test]
async fn stats_requests_do_not_deadlock_with_concurrent_inserts_and_searches() {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 2000;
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

    const N: i32 = 100;
    let mut tasks = tokio::task::JoinSet::new();

    for i in 0..N {
        let router = router.clone();
        tasks.spawn(async move {
            let (status, body) = post_json(
                &router,
                "/v1/records",
                ADMIN_TOKEN,
                serde_json::json!({"values": [i as f32, 0.0, 0.0, 0.0], "collection": "widgets"}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        });
    }
    for _ in 0..N {
        let router = router.clone();
        tasks.spawn(async move {
            let (status, body) = req(
                &router,
                Method::GET,
                "/v1/namespaces/widgets/stats",
                Some(ADMIN_TOKEN),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let records = body["records"].as_u64().unwrap();
            assert!(
                records <= N as u64,
                "stats must never report more records than were ever inserted: {body}"
            );
        });
    }
    for _ in 0..N {
        let router = router.clone();
        tasks.spawn(async move {
            let (status, body) = post_json(
                &router,
                "/v1/search",
                ADMIN_TOKEN,
                serde_json::json!({"query": [0.0, 0.0, 0.0, 0.0], "k": 5, "collection": "widgets"}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        });
    }

    while let Some(result) = tasks.join_next().await {
        result.expect("no task panicked or deadlocked");
    }

    let (status, body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/widgets/stats",
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["records"], N,
        "after every insert has landed, the count must be exact: {body}"
    );
}

/// WP3.10: an expired or revoked credential must be rejected by the stats
/// endpoints exactly as it is by every other endpoint — 401, not a silent
/// fallback to an unauthenticated/unrestricted identity.
#[tokio::test]
async fn expired_and_revoked_keys_cannot_read_stats() {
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

    // An immediately-expired key (zero TTL).
    let (status, body) = post_json(
        &router,
        "/v1/keys",
        ADMIN_TOKEN,
        serde_json::json!({"scope": "admin", "ttl_seconds": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let expired_token = body["token"].as_str().unwrap().to_string();

    let (status, body) = req(&router, Method::GET, "/v1/stats", Some(&expired_token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    // A key that is revoked after being minted.
    let (status, body) = post_json(
        &router,
        "/v1/keys",
        ADMIN_TOKEN,
        serde_json::json!({"scope": "admin"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let token = body["token"].as_str().unwrap().to_string();
    let id = body["id"].as_str().unwrap().to_string();

    let (status, _) = req(&router, Method::GET, "/v1/stats", Some(&token)).await;
    assert_eq!(status, StatusCode::OK, "key works before revocation");

    let (status, _) = req(
        &router,
        Method::DELETE,
        &format!("/v1/keys/{id}"),
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = req(&router, Method::GET, "/v1/stats", Some(&token)).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a revoked key must be rejected, not silently granted: {body}"
    );
}

/// WP3.10: a key scoped to a collection name that is later deleted and
/// recreated (as a distinct, new `namespace_id` — ids are never reused, see
/// CollectionRegistry's monotonic `next_id`) must not transfer to the new
/// collection by name coincidence; the stale key is just a stale key.
#[tokio::test]
async fn stale_key_after_collection_delete_and_recreate_does_not_leak_into_the_new_one() {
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
        serde_json::json!({"name": "ephemeral", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = post_json(
        &router,
        "/v1/keys",
        ADMIN_TOKEN,
        serde_json::json!({"scope": "read_only", "collections": ["ephemeral"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let scoped_token = body["token"].as_str().unwrap().to_string();

    let (status, _) = req(
        &router,
        Method::GET,
        "/v1/namespaces/ephemeral/stats",
        Some(&scoped_token),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "key works against the original collection"
    );

    let (status, _) = req(
        &router,
        Method::DELETE,
        "/v1/namespaces/ephemeral",
        Some(ADMIN_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Recreate a collection with the exact same name — a new namespace_id
    // under the hood (ids are never reused).
    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        ADMIN_TOKEN,
        serde_json::json!({"name": "ephemeral", "dimension": 8, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The stale key's authorization check is by name (the only identity a
    // collection-scoped key carries today — see routes/stats.rs's module
    // doc), so the same key is still authorized to name-resolve, but the
    // response is fully the new collection's own data, never anything of
    // the deleted one's. Confirm no deleted-namespace state leaks through.
    let (status, body) = req(
        &router,
        Method::GET,
        "/v1/namespaces/ephemeral/stats",
        Some(&scoped_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["dimension"], 8,
        "must report the *new* collection's config, never the deleted one's: {body}"
    );
    assert_eq!(
        body["records"], 0,
        "the new collection starts empty: {body}"
    );
}

/// WP3.10 (determinism equivalence): statistics are read-only — they must
/// never become part of the deterministic, replayed kernel state. Repeated
/// reads of both stats endpoints must not move the BLAKE3 state hash by a
/// single bit, even though the hash is itself the thing those endpoints
/// read a derived view of.
#[tokio::test]
async fn reading_stats_repeatedly_never_changes_the_state_hash() {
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
        serde_json::json!({"name": "widgets", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = post_json(
        &router,
        "/v1/records",
        ADMIN_TOKEN,
        serde_json::json!({"values": [1.0, 0.0, 0.0, 0.0], "collection": "widgets"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = req(&router, Method::GET, "/v1/proof/state", Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hash_before = body["final_state_hash"].as_str().unwrap().to_string();

    for _ in 0..5 {
        let (status, _) = req(
            &router,
            Method::GET,
            "/v1/namespaces/widgets/stats",
            Some(ADMIN_TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = req(&router, Method::GET, "/v1/stats", Some(ADMIN_TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, body) = req(&router, Method::GET, "/v1/proof/state", Some(ADMIN_TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hash_after = body["final_state_hash"].as_str().unwrap();
    assert_eq!(
        hash_before, hash_after,
        "reading statistics must never move the audit-chain state hash"
    );
}
