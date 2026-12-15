// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP7 §6 — cluster-side authorization parity for three endpoints
//! `credential_privilege_verification.rs` already covers on the standalone
//! router: `GET /v1/crypto/status/:key_id`, `POST /v1/index/rebuild`, and
//! `GET /v1/shard/routing`.
//!
//! Before this work package, the cluster twins of these three handlers had
//! no authorization check at all (`cluster_crypto_status`,
//! `cluster_index_rebuild`, `cluster_shard_routing` in `cluster_server.rs`)
//! — a named, documented asymmetry from WP2's own completion notes
//! ("a collection-scoped Admin key is not yet blocked from them on the
//! cluster path the way it is on standalone"). `required_scope()` only
//! gates these by HTTP method (GET -> ReadOnly, POST -> ReadWrite), not by
//! collection restriction, so in practice any valid key — not only an Admin
//! one — could reach `crypto/status` and `shard/routing` on a cluster
//! deployment regardless of which collection(s) it was scoped to, most
//! notably letting a single-collection key enumerate every other
//! collection's name via `shard/routing`. Fixed by adding the same
//! `authorize_project_wide()` guard the standalone handlers already use.
//! `cluster_index_config` (GET) was deliberately left unchanged: its
//! standalone twin has no check either and returns a hardcoded,
//! non-project-specific string, so there is nothing to leak on either path.

use std::time::Duration;

use valori_consensus::types::ValoriNode;
use valori_node::api_keys::KeyStore;
use valori_node::cluster::{bootstrap_cluster, ClusterConfig, ClusterHandle};
use valori_node::cluster_server::build_cluster_router_with_keys;

const ADMIN_TOKEN: &str = "cluster-admin-token-for-tests-only-000000";

async fn boot_leader() -> ClusterHandle {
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

async fn spawn_node() -> (reqwest::Client, String) {
    let handle = boot_leader().await;
    let node_cfg = valori_node::config::NodeConfig::default();
    let router = build_cluster_router_with_keys(
        &handle,
        None,
        Some(ADMIN_TOKEN.to_string()),
        std::sync::Arc::new(KeyStore::new(None)),
        &node_cfg,
        std::sync::Arc::new(valori_effect::ReceiptStore::new(64)),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.ok() });
    (reqwest::Client::new(), format!("http://{addr}"))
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

/// A key scoped to `products` only — admin tier, but collection-restricted,
/// exactly the case WP2's own notes named as not yet blocked on cluster.
async fn create_scoped_admin_key(client: &reqwest::Client, base: &str) -> String {
    let resp: serde_json::Value = client
        .post(format!("{base}/v1/keys"))
        .bearer_auth(ADMIN_TOKEN)
        .json(&serde_json::json!({ "scope": "admin", "collections": ["products"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    resp["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn cluster_crypto_status_rejects_a_collection_scoped_key() {
    let (client, base) = spawn_node().await;
    create_collection(&client, &base, "products").await;
    let scoped = create_scoped_admin_key(&client, &base).await;

    let blocked = client
        .get(format!(
            "{base}/v1/crypto/status/0000000000000000000000000000000000000000000000000000000000000000"
        ))
        .bearer_auth(&scoped)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), reqwest::StatusCode::FORBIDDEN);

    let allowed = client
        .get(format!(
            "{base}/v1/crypto/status/0000000000000000000000000000000000000000000000000000000000000000"
        ))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert!(
        allowed.status().is_success() || allowed.status() == reqwest::StatusCode::BAD_REQUEST,
        "unrestricted admin must at least pass authorization: {:?}",
        allowed.status()
    );
}

#[tokio::test]
async fn cluster_index_rebuild_rejects_a_collection_scoped_key() {
    let (client, base) = spawn_node().await;
    create_collection(&client, &base, "products").await;
    let scoped = create_scoped_admin_key(&client, &base).await;

    let blocked = client
        .post(format!("{base}/v1/index/rebuild"))
        .bearer_auth(&scoped)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), reqwest::StatusCode::FORBIDDEN);

    let allowed = client
        .post(format!("{base}/v1/index/rebuild"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert!(allowed.status().is_success(), "{:?}", allowed.text().await);
}

#[tokio::test]
async fn cluster_shard_routing_rejects_a_collection_scoped_key_and_stops_collection_enumeration() {
    let (client, base) = spawn_node().await;
    create_collection(&client, &base, "products").await;
    create_collection(&client, &base, "financial_records").await;
    let scoped = create_scoped_admin_key(&client, &base).await;

    let blocked = client
        .get(format!("{base}/v1/shard/routing"))
        .bearer_auth(&scoped)
        .send()
        .await
        .unwrap();
    assert_eq!(
        blocked.status(),
        reqwest::StatusCode::FORBIDDEN,
        "a key scoped to 'products' must not be able to enumerate every collection's name, \
         including 'financial_records', via shard routing"
    );

    let allowed = client
        .get(format!("{base}/v1/shard/routing"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert!(allowed.status().is_success(), "{:?}", allowed.text().await);
}
