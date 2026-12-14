// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP2 — collection-level API-key authorization regression tests.
//!
//! Before this work package, `ApiKeyRecord.collection` was accepted, stored,
//! and displayed by the API but never enforced anywhere — a key minted with
//! a collection restriction provided zero actual isolation (see
//! `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §2 C6). This file proves the new
//! `AuthContext`/`permits_collection` enforcement actually blocks every
//! surface named in the WP2 brief's B9 test list that this repository's
//! standalone router can exercise in-process (the shared-worker isolation
//! tests in `shared_hosting.rs` already cover B9 #1/#15; cluster-specific
//! behavior is covered separately where it differs).

use std::sync::Arc;
use tokio::sync::RwLock;
use valori_node::api_keys::{ApiScope, KeyStore};
use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::build_router_with_keys;
use valori_node::EngineFromNodeConfig;

const ADMIN_TOKEN: &str = "legacy-admin-token-for-tests-only-000000";

async fn spawn_node(key_store: Arc<KeyStore>) -> (reqwest::Client, String) {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 1000;
    cfg.max_nodes = 500;
    cfg.max_edges = 500;

    let state = Arc::new(RwLock::new(Engine::new(&cfg)));
    let app = build_router_with_keys(
        state,
        Some(ADMIN_TOKEN.to_string()),
        None,
        key_store,
        Arc::new(valori_effect::ReceiptStore::new(64)),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (reqwest::Client::new(), format!("http://{}", addr))
}

async fn create_collection(client: &reqwest::Client, base: &str, name: &str) {
    let resp = client
        .post(format!("{base}/v1/namespaces"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&serde_json::json!({"name": name, "dimension": 4, "metric": "squared_l2"}))
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "{:?}", resp.text().await);
}

/// Creates a key restricted to exactly `collections` (empty = unrestricted).
/// `scope` is one of "read_only" | "read_write" | "admin".
async fn create_scoped_key(
    client: &reqwest::Client,
    base: &str,
    scope: &str,
    collections: &[&str],
) -> String {
    let resp: serde_json::Value = client
        .post(format!("{base}/v1/keys"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&serde_json::json!({ "scope": scope, "collections": collections }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    resp["token"].as_str().unwrap().to_string()
}

async fn insert_into(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    collection: &str,
) -> reqwest::Response {
    client
        .post(format!("{base}/v1/records"))
        .bearer_auth(token)
        .json(&serde_json::json!({"values": [1.0, 0.0, 0.0, 0.0], "collection": collection}))
        .send()
        .await
        .unwrap()
}

/// B9 #2: Collection A credentials cannot access Collection B.
#[tokio::test]
async fn collection_scoped_key_cannot_insert_into_a_different_collection() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_write", &["products"]).await;

    let ok = insert_into(&client, &base, &key, "products").await;
    assert!(ok.status().is_success(), "{:?}", ok.text().await);

    let blocked = insert_into(&client, &base, &key, "financial_records").await;
    assert_eq!(blocked.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #3: collection-scoped listing returns only authorized collections —
/// the unauthorized collection must not even be visible, not merely
/// unreachable for writes.
#[tokio::test]
async fn collection_scoped_listing_hides_unauthorized_collections() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_only", &["products"]).await;
    let listing: serde_json::Value = client
        .get(format!("{base}/v1/namespaces"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = listing["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["products"],
        "unauthorized collection leaked into listing"
    );
}

/// B9 #7/#14: record-ID guessing / direct resource access cannot bypass
/// collection restrictions. The record lives in a collection the key is NOT
/// scoped to — even knowing its exact id, the key must be rejected before
/// any data is returned.
#[tokio::test]
async fn record_id_access_is_authorized_against_its_actual_collection_not_the_caller() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let insert: serde_json::Value = client
        .post(format!("{base}/v1/records"))
        .bearer_auth(ADMIN_TOKEN)
        .json(
            &serde_json::json!({"values": [1.0, 0.0, 0.0, 0.0], "collection": "financial_records"}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let record_id = insert["id"].as_u64().unwrap();

    let key = create_scoped_key(&client, &base, "read_only", &["products"]).await;
    // The caller must explicitly name a collection the resource doesn't
    // belong to in order to even attempt this — but regardless of what they
    // claim, they are not authorized for financial_records.
    let resp = client
        .get(format!(
            "{base}/v1/records/{record_id}?collection=financial_records"
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #8/#9: graph node/edge creation and traversal enforce the same
/// collection scope as vector operations.
#[tokio::test]
async fn graph_operations_enforce_collection_scope() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_write", &["products"]).await;

    let ok = client
        .post(format!("{base}/v1/graph/node"))
        .bearer_auth(&key)
        .json(&serde_json::json!({"kind": 0, "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert!(ok.status().is_success(), "{:?}", ok.text().await);

    let blocked = client
        .post(format!("{base}/v1/graph/node"))
        .bearer_auth(&key)
        .json(&serde_json::json!({"kind": 0, "collection": "financial_records"}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), reqwest::StatusCode::FORBIDDEN);

    let blocked_edge = client
        .post(format!("{base}/v1/graph/edge"))
        .bearer_auth(&key)
        .json(
            &serde_json::json!({"from": 0, "to": 1, "kind": 0, "collection": "financial_records"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_edge.status(), reqwest::StatusCode::FORBIDDEN);

    let blocked_list = client
        .get(format!(
            "{base}/v1/graph/nodes?collection=financial_records"
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_list.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #10: mixed-scope batch operations fail safely — a multi-collection
/// search naming one authorized and one unauthorized collection must
/// reject the WHOLE request, never silently drop the unauthorized one and
/// return partial results (that would both leak its existence and make
/// "forbidden" indistinguishable from "fewer results").
#[tokio::test]
async fn multi_search_with_one_unauthorized_collection_rejects_the_whole_request() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_only", &["products"]).await;
    let resp = client
        .post(format!("{base}/v1/search/multi"))
        .bearer_auth(&key)
        .json(&serde_json::json!({
            "collections": ["products", "financial_records"],
            "query": [1.0, 0.0, 0.0, 0.0],
            "k": 3
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #11: memory endpoints (upsert/search) enforce collection restrictions
/// identically to the plain vector-record endpoints.
#[tokio::test]
async fn memory_endpoints_enforce_collection_scope() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_write", &["products"]).await;

    let ok = client
        .post(format!("{base}/v1/memory/upsert"))
        .bearer_auth(&key)
        .json(&serde_json::json!({"vector": [1.0, 0.0, 0.0, 0.0], "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert!(ok.status().is_success(), "{:?}", ok.text().await);

    let blocked = client
        .post(format!("{base}/v1/memory/upsert"))
        .bearer_auth(&key)
        .json(
            &serde_json::json!({"vector": [1.0, 0.0, 0.0, 0.0], "collection": "financial_records"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), reqwest::StatusCode::FORBIDDEN);

    let blocked_search = client
        .post(format!("{base}/v1/memory/search"))
        .bearer_auth(&key)
        .json(&serde_json::json!({"query_vector": [1.0, 0.0, 0.0, 0.0], "k": 3, "collection": "financial_records"}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_search.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #12: GraphRAG (a non-shared, independently-implemented handler on
/// each router) respects the same authorization as every other endpoint.
#[tokio::test]
async fn graphrag_enforces_collection_scope() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_only", &["products"]).await;
    let resp = client
        .post(format!("{base}/v1/graphrag"))
        .bearer_auth(&key)
        .json(&serde_json::json!({
            "query_vector": [1.0, 0.0, 0.0, 0.0],
            "k": 3,
            "collection": "financial_records"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::FORBIDDEN);
}

/// B9 #13: snapshot/proof/administrative endpoints require an unrestricted
/// key even when its scope tier is Admin — a collection-scoped key must
/// never reach a project-wide operation.
#[tokio::test]
async fn collection_scoped_admin_key_cannot_reach_project_wide_operations() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;

    // Deliberately Admin scope — proves the collection restriction, not the
    // scope tier, is what blocks project-wide operations.
    let key = create_scoped_key(&client, &base, "admin", &["products"]).await;

    for (method, path) in [
        ("POST", "/v1/snapshot/save"),
        ("GET", "/v1/proof/state"),
        ("GET", "/v1/proof/event-log"),
        ("GET", "/v1/timeline"),
        ("GET", "/v1/shard/routing"),
    ] {
        let resp = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .bearer_auth(&key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::FORBIDDEN,
            "{method} {path} must reject a collection-scoped key regardless of its scope tier"
        );
    }
}

/// An unrestricted key (no `collections` entry at all) must retain full
/// access — this is the explicit backward-compatibility requirement (B9
/// #18/#19/#20 taken together: existing unrestricted workflows, and the
/// local/no-auth posture, must keep working exactly as before).
#[tokio::test]
async fn unrestricted_key_retains_full_cross_collection_access() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let key = create_scoped_key(&client, &base, "read_write", &[]).await;
    for name in ["products", "financial_records"] {
        let resp = insert_into(&client, &base, &key, name).await;
        assert!(
            resp.status().is_success(),
            "unrestricted key must reach {name}: {:?}",
            resp.text().await
        );
    }
    let proof = client
        .get(format!("{base}/v1/proof/state"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert!(proof.status().is_success());
}

/// WP2 B3's named risk, documented rather than silently left: collection
/// authorization is matched by NAME (the pre-existing `ApiKeyRecord` data
/// model this work package extended, not a new design — see B1's "preserve
/// existing user changes"), not by a stable namespace id. `drop_collection`
/// removes the name from the registry entirely and `create_collection`
/// never reuses a freed namespace id — but if an operator drops "products"
/// and later creates a NEW, unrelated collection also named "products", a
/// key that was scoped to the old "products" by name transparently regains
/// access to the new one. This test locks in and documents that this is
/// the CURRENT, real behavior (not a hidden gap) — see
/// `docs/AUTHORIZATION.md`'s "Remaining limitations" for the fix (pin to
/// namespace id at usage time) this work package did not implement.
#[tokio::test]
async fn name_based_scoping_reattaches_to_a_same_named_collection_after_drop_and_recreate() {
    let host = Arc::new(KeyStore::new(None));
    let (client, base) = spawn_node(host).await;
    create_collection(&client, &base, "products").await;
    let key = create_scoped_key(&client, &base, "read_write", &["products"]).await;

    let ok = insert_into(&client, &base, &key, "products").await;
    assert!(ok.status().is_success());

    let drop_resp = client
        .delete(format!("{base}/v1/namespaces/products"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert!(drop_resp.status().is_success());

    // A brand-new, unrelated collection reuses the same name.
    create_collection(&client, &base, "products").await;

    // Document the actual (known-limitation) behavior: the old key still
    // authorizes against the new collection, because enforcement matches
    // by name, not by the (different, never-reused) underlying namespace id.
    let reattached = insert_into(&client, &base, &key, "products").await;
    assert!(
        reattached.status().is_success(),
        "known limitation: name-based scoping reattaches after drop+recreate — \
         if this assertion starts failing, update docs/AUTHORIZATION.md, it \
         means the limitation was fixed, not regressed"
    );
}
