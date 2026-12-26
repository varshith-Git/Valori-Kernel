// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.5/WP2.10 — index lifecycle instrumentation: real recorded
//! values, standalone router (shared handler — see index_metrics.rs's
//! module doc for the standalone/cluster distinction it documents).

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
async fn index_lifecycle_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let engine = Engine::new(&NodeConfig::default());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared, None, None);

    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        serde_json::json!({"name": "idx", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // ── Create: success ──────────────────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_index_builds_total{operation="create",outcome="success"}"#,
    );
    let (status, body) = post_json(
        &router,
        "/v1/namespaces/idx/index",
        serde_json::json!({"type": "hnsw"}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_index_builds_total{operation="create",outcome="success"}"#
        ) - before,
        1.0
    );

    // ── Create: failure (unsupported index type) ───────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_index_builds_total{operation="create",outcome="error"}"#,
    );
    let (status, _body) = post_json(
        &router,
        "/v1/namespaces/idx/index",
        serde_json::json!({"type": "not-a-real-index"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_index_builds_total{operation="create",outcome="error"}"#
        ) - before,
        1.0,
        "an unsupported index type must count as an error-outcome attempt"
    );

    // ── Drop: success (index_type: null) ────────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_index_builds_total{operation="drop",outcome="success"}"#,
    );
    let (status, body) = post_json(
        &router,
        "/v1/namespaces/idx/index",
        serde_json::json!({"type": null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_index_builds_total{operation="drop",outcome="success"}"#
        ) - before,
        1.0
    );

    // ── Create: failure (unknown collection) ────────────────────────────────
    let before = counter_value(
        &handle.render(),
        r#"valori_index_builds_total{operation="create",outcome="error"}"#,
    );
    let (status, _body) = post_json(
        &router,
        "/v1/namespaces/no-such-collection/index",
        serde_json::json!({"type": "hnsw"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        counter_value(
            &handle.render(),
            r#"valori_index_builds_total{operation="create",outcome="error"}"#
        ) - before,
        1.0
    );
}
