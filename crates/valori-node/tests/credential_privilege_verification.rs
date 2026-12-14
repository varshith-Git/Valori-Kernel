// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Verification suite for a specific, named list of privilege boundaries:
//!
//! * Read-only credentials cannot insert/update/delete records.
//! * Read-only credentials cannot mutate graph state.
//! * Read-write credentials cannot perform unauthorized administrative
//!   operations.
//! * Collection-scoped credentials cannot export unrestricted project data.
//! * Ordinary credentials cannot create more-privileged credentials.
//! * Customer credentials cannot access internal worker endpoints.
//!
//! "Read-only cannot insert" and "customer credentials cannot access
//! internal worker endpoints" already had dedicated coverage
//! (`api_keys.rs::read_only_key_cannot_write`,
//! `shared_hosting.rs::shared_data_credentials_cannot_access_worker_administration`)
//! — not duplicated here, but both are re-confirmed as part of the same
//! `cargo test` run this file's own tests are verified under. Everything
//! else in the list did not have a dedicated test before this file.
//!
//! Two real gaps were found and fixed while writing this suite (not
//! pre-existing, hidden bugs — introduced and caught within the same work):
//! 1. `snapshot`/`restore` (the legacy `/v1/snapshot` download/upload path)
//!    and every `/v1/storage/*` object-store endpoint had no collection-
//!    authorization gate at all — a collection-scoped Admin key could read
//!    or overwrite the WHOLE project's data through them. Now gated behind
//!    `authorize_project_wide()`, standalone and cluster.
//! 2. `create_key_handler`/`cluster_create_key` never checked the CALLER's
//!    own `AuthContext` before minting a new key — a collection-scoped
//!    Admin key could create a brand-new UNRESTRICTED key, escalating
//!    beyond its own boundary. Now blocked by
//!    `AuthContext::authorize_delegation`.

use std::sync::Arc;
use tokio::sync::RwLock;
use valori_node::api_keys::KeyStore;
use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::build_router_with_keys;
use valori_node::EngineFromNodeConfig;

const ADMIN_TOKEN: &str = "legacy-admin-token-for-tests-only-111111";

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

async fn create_key_full(
    client: &reqwest::Client,
    base: &str,
    bearer: &str,
    scope: &str,
    collections: &[&str],
) -> reqwest::Response {
    client
        .post(format!("{base}/v1/keys"))
        .bearer_auth(bearer)
        .json(&serde_json::json!({ "scope": scope, "collections": collections }))
        .send()
        .await
        .unwrap()
}

async fn create_key(
    client: &reqwest::Client,
    base: &str,
    scope: &str,
    collections: &[&str],
) -> String {
    let resp: serde_json::Value = create_key_full(client, base, ADMIN_TOKEN, scope, collections)
        .await
        .json()
        .await
        .unwrap();
    resp["token"].as_str().unwrap().to_string()
}

async fn insert_record(client: &reqwest::Client, base: &str, token: &str) -> u32 {
    let resp: serde_json::Value = client
        .post(format!("{base}/v1/records"))
        .bearer_auth(token)
        .json(&serde_json::json!({"values": [1.0, 0.0, 0.0, 0.0], "collection": "products"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    resp["id"].as_u64().unwrap() as u32
}

/// Read-only credentials cannot update records.
#[tokio::test]
async fn read_only_credentials_cannot_update_records() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;
    let record_id = insert_record(&client, &base, ADMIN_TOKEN).await;

    let ro_key = create_key(&client, &base, "read_only", &[]).await;
    let resp = client
        .patch(format!(
            "{base}/v1/records/{record_id}/metadata?collection=products"
        ))
        .bearer_auth(&ro_key)
        .json(&serde_json::json!({"tag": "attempted-update"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::FORBIDDEN);
}

/// Read-only credentials cannot delete records (hard or soft).
#[tokio::test]
async fn read_only_credentials_cannot_delete_records() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;
    let record_id = insert_record(&client, &base, ADMIN_TOKEN).await;

    let ro_key = create_key(&client, &base, "read_only", &[]).await;

    let hard = client
        .post(format!("{base}/v1/delete"))
        .bearer_auth(&ro_key)
        .json(&serde_json::json!({"id": record_id, "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert_eq!(hard.status(), reqwest::StatusCode::FORBIDDEN);

    let soft = client
        .post(format!("{base}/v1/soft-delete"))
        .bearer_auth(&ro_key)
        .json(&serde_json::json!({"id": record_id, "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert_eq!(soft.status(), reqwest::StatusCode::FORBIDDEN);
}

/// Read-only credentials cannot mutate graph state (create node, create
/// edge, or delete a node).
#[tokio::test]
async fn read_only_credentials_cannot_mutate_graph_state() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;

    // Seed two nodes with the admin token so there's something to delete /
    // link, then verify the read-only key can't create, link, or delete.
    let node_a: serde_json::Value = client
        .post(format!("{base}/v1/graph/node"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&serde_json::json!({"kind": 0, "collection": "products"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let node_a_id = node_a["node_id"].as_u64().unwrap();
    let node_b: serde_json::Value = client
        .post(format!("{base}/v1/graph/node"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&serde_json::json!({"kind": 0, "collection": "products"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let node_b_id = node_b["node_id"].as_u64().unwrap();

    let ro_key = create_key(&client, &base, "read_only", &[]).await;

    let create_node = client
        .post(format!("{base}/v1/graph/node"))
        .bearer_auth(&ro_key)
        .json(&serde_json::json!({"kind": 0, "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert_eq!(create_node.status(), reqwest::StatusCode::FORBIDDEN);

    let create_edge = client
        .post(format!("{base}/v1/graph/edge"))
        .bearer_auth(&ro_key)
        .json(&serde_json::json!({"from": node_a_id, "to": node_b_id, "kind": 0, "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert_eq!(create_edge.status(), reqwest::StatusCode::FORBIDDEN);

    let delete_node = client
        .delete(format!(
            "{base}/v1/graph/node/{node_a_id}?collection=products"
        ))
        .bearer_auth(&ro_key)
        .send()
        .await
        .unwrap();
    assert_eq!(delete_node.status(), reqwest::StatusCode::FORBIDDEN);

    // Sanity: read-only CAN still read the graph it just failed to mutate.
    let read_ok = client
        .get(format!(
            "{base}/v1/graph/node/{node_a_id}?collection=products"
        ))
        .bearer_auth(&ro_key)
        .send()
        .await
        .unwrap();
    assert!(read_ok.status().is_success());
}

/// Read-write credentials cannot perform unauthorized administrative
/// operations — `/v1/keys`, `/v1/snapshot/*`, and `/v1/storage/*` all
/// require Admin scope; a ReadWrite key (not Admin, and regardless of
/// collection scope) must be rejected from every one of them.
#[tokio::test]
async fn read_write_credentials_cannot_perform_administrative_operations() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;

    let rw_key = create_key(&client, &base, "read_write", &[]).await;
    // Confirm it really can write, to rule out "it's broken" as the reason
    // the admin checks below pass.
    let can_write = client
        .post(format!("{base}/v1/records"))
        .bearer_auth(&rw_key)
        .json(&serde_json::json!({"values": [1.0, 0.0, 0.0, 0.0], "collection": "products"}))
        .send()
        .await
        .unwrap();
    assert!(can_write.status().is_success());

    for (method, path) in [
        ("POST", "/v1/keys"),
        ("GET", "/v1/keys"),
        ("POST", "/v1/snapshot/save"),
        ("GET", "/v1/storage/snapshots"),
        ("GET", "/v1/storage/manifest"),
    ] {
        let resp = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .bearer_auth(&rw_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::FORBIDDEN,
            "{method} {path} must reject a read_write (non-Admin) key"
        );
    }
}

/// Collection-scoped credentials cannot export unrestricted project data —
/// covers the legacy `/v1/snapshot` download/upload path and every
/// `/v1/storage/*` object-store endpoint, none of which had a collection-
/// authorization gate before this verification pass (see module doc
/// comment, gap #1).
#[tokio::test]
async fn collection_scoped_credentials_cannot_export_unrestricted_project_data() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;
    insert_record(&client, &base, ADMIN_TOKEN).await;

    // Deliberately Admin scope — proves the collection restriction, not the
    // scope tier, is what blocks project-wide export.
    let key = create_key(&client, &base, "admin", &["products"]).await;

    for (method, path) in [
        ("GET", "/v1/snapshot/download"),
        ("GET", "/v1/storage/snapshots"),
        ("POST", "/v1/storage/snapshots/upload"),
        ("GET", "/v1/storage/manifest"),
        ("GET", "/v1/storage/wal"),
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
            "{method} {path} must reject a collection-scoped key even with Admin scope"
        );
    }

    // The unrestricted admin token must still be able to export — proves
    // the block above is about collection scope, not a broken route.
    let unrestricted_export = client
        .get(format!("{base}/v1/snapshot/download"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert!(unrestricted_export.status().is_success());
}

/// Ordinary (collection-scoped) credentials cannot create more-privileged
/// credentials — see module doc comment, gap #2. `/v1/keys` already
/// requires Admin scope at the route level, so this specifically tests a
/// collection-scoped ADMIN key: reaching the handler is not in question,
/// only whether it can mint a key with broader reach than its own.
#[tokio::test]
async fn ordinary_credentials_cannot_create_more_privileged_credentials() {
    let (client, base) = spawn_node(Arc::new(KeyStore::new(None))).await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;

    let scoped_admin_key = create_key(&client, &base, "admin", &["products"]).await;

    // Cannot mint a fully unrestricted key.
    let unrestricted_attempt =
        create_key_full(&client, &base, &scoped_admin_key, "admin", &[]).await;
    assert_eq!(
        unrestricted_attempt.status(),
        reqwest::StatusCode::FORBIDDEN
    );

    // Cannot mint a key scoped to a collection it doesn't itself hold.
    let escalation_attempt = create_key_full(
        &client,
        &base,
        &scoped_admin_key,
        "read_only",
        &["financial_records"],
    )
    .await;
    assert_eq!(escalation_attempt.status(), reqwest::StatusCode::FORBIDDEN);

    // CAN mint a key scoped to exactly its own collection (a true subset of
    // its own reach) — proves this is a delegation boundary, not a
    // blanket "collection-scoped keys can never create keys" rule.
    let valid_delegation = create_key_full(
        &client,
        &base,
        &scoped_admin_key,
        "read_only",
        &["products"],
    )
    .await;
    assert!(
        valid_delegation.status().is_success(),
        "{:?}",
        valid_delegation.text().await
    );

    // An unrestricted admin key is unaffected: it can still mint an
    // unrestricted key (backward compatibility).
    let unrestricted_ok = create_key_full(&client, &base, ADMIN_TOKEN, "admin", &[]).await;
    assert!(unrestricted_ok.status().is_success());
}
