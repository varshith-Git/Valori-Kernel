// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.4/WP2.10 — graph engine operation instrumentation: real
//! recorded values. One instrumentation point in routes/graph.rs covers
//! both routers (already a shared handler) — tested here via the
//! standalone router only, same reasoning as vector_metrics.rs.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use metrics_exporter_prometheus::PrometheusBuilder;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;

use valori_node::config::NodeConfig;
use valori_node::engine::Engine;
use valori_node::server::{build_router, SharedEngine};
use valori_node::EngineFromNodeConfig;

async fn post_json(router: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let resp = router
        .clone()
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
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

fn counter_value(text: &str, key: &str) -> f64 {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(key) {
            if rest.starts_with(' ') || rest.starts_with('{') {
                if let Ok(v) = line.rsplit(' ').next().unwrap_or("").parse::<f64>() {
                    return v;
                }
            }
        }
    }
    0.0
}

#[tokio::test]
async fn graph_operation_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let mut cfg = NodeConfig::default();
    cfg.max_nodes = 100;
    cfg.max_edges = 100;
    let engine = Engine::new(&cfg);
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared, None, None);

    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        serde_json::json!({"name": "g", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // ── Node create: success ───────────────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="node_create",outcome="success"}"#,
    );
    let (status, body) = post_json(
        &router,
        "/v1/graph/node",
        serde_json::json!({"kind": 0, "collection": "g"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="node_create",outcome="success"}"#
        ) - before,
        1.0
    );
    let node_a = body["node_id"].as_u64().unwrap();

    let (status, body) = post_json(
        &router,
        "/v1/graph/node",
        serde_json::json!({"kind": 0, "collection": "g"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let node_b = body["node_id"].as_u64().unwrap();

    // ── Node create: failure (invalid kind) ─────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="node_create",outcome="error"}"#,
    );
    let (status, _body) = post_json(
        &router,
        "/v1/graph/node",
        serde_json::json!({"kind": 255, "collection": "g"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="node_create",outcome="error"}"#
        ) - before,
        1.0,
        "an invalid node kind must count as an error-outcome attempt"
    );

    // ── Edge create: success ────────────────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="edge_create",outcome="success"}"#,
    );
    let (status, body) = post_json(
        &router,
        "/v1/graph/edge",
        serde_json::json!({"from": node_a, "to": node_b, "kind": 0, "collection": "g"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="edge_create",outcome="success"}"#
        ) - before,
        1.0
    );

    // ── Node delete: success ────────────────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="node_delete",outcome="success"}"#,
    );
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/v1/graph/node/{node_b}?collection=g"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="node_delete",outcome="success"}"#
        ) - before,
        1.0
    );

    // ── Node delete: failure (already deleted / unknown id) ─────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="node_delete",outcome="error"}"#,
    );
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/v1/graph/node/{node_b}?collection=g"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="node_delete",outcome="error"}"#
        ) - before,
        1.0
    );

    // ── Traversal: success ───────────────────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_graph_operations_total{operation="traversal",outcome="success"}"#,
    );
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/v1/graph/subgraph?root={node_a}&depth=1&collection=g"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_graph_operations_total{operation="traversal",outcome="success"}"#
        ) - before,
        1.0
    );
}
