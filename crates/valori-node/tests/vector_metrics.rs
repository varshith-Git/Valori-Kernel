// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.3/WP2.10 — vector engine operation instrumentation: real
//! recorded values, not just that the guard exists.
//!
//! Standalone only (same reasoning as every other test file in this
//! initiative that stops at the standalone path where no cluster test
//! harness exists in this workspace — see docs/OBSERVABILITY.md's
//! cardinality section for the same, previously-stated limitation). Cluster
//! coverage is the same `VectorOpGuard` pattern applied at the symmetric
//! point in `cluster_server.rs`'s handlers — verified by code inspection,
//! not by an executed cluster integration test.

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

fn tiny_cfg() -> NodeConfig {
    let mut cfg = NodeConfig::default();
    cfg.max_records = 1000;
    cfg.max_nodes = 100;
    cfg.max_edges = 100;
    cfg
}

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

fn histogram_count(text: &str, key: &str) -> f64 {
    counter_value(text, &format!("{key}_count"))
}

#[tokio::test]
async fn vector_operation_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let engine = Engine::new(&tiny_cfg());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared, None, None);

    // A fresh project has zero collections — every request below needs an
    // explicit `collection` (no implicit default).
    let (status, body) = post_json(
        &router,
        "/v1/namespaces",
        serde_json::json!({"name": "test-vectors", "dimension": 4, "metric": "squared_l2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // ── Single insert: 1 attempt, 1 inserted record ────────────────────────
    {
        let before_ops = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="insert",outcome="success"}"#,
        );
        let before_rows = counter_value(&handle.render(), "valori_vector_inserted_records_total");

        let (status, body) = post_json(
            &router,
            "/v1/records",
            serde_json::json!({"values": [1.0f32, 0.0, 0.0, 0.0], "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="insert",outcome="success"}"#
            ) - before_ops,
            1.0,
            "one successful insert must add exactly 1 to the success-outcome counter"
        );
        assert_eq!(
            counter_value(&text, "valori_vector_inserted_records_total") - before_rows,
            1.0,
            "one successful insert must add exactly 1 inserted record"
        );
    }

    // ── Idempotent replay: a second attempt with the same request_id must
    // count as another attempt, but must NOT inflate the mutation counter ──
    {
        let rid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let (status1, body1) = post_json(
            &router,
            "/v1/records",
            serde_json::json!({"values": [2.0f32, 0.0, 0.0, 0.0], "request_id": rid, "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status1, StatusCode::OK, "{body1}");

        let ops_before = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="insert",outcome="success"}"#,
        );
        let rows_before = counter_value(&handle.render(), "valori_vector_inserted_records_total");

        // Exact replay of the same token.
        let (status2, body2) = post_json(
            &router,
            "/v1/records",
            serde_json::json!({"values": [2.0f32, 0.0, 0.0, 0.0], "request_id": rid, "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status2, StatusCode::OK, "{body2}");
        assert_eq!(
            body2["deduplicated"], true,
            "replay must be recognized as a dedup hit"
        );

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="insert",outcome="success"}"#
            ) - ops_before,
            1.0,
            "a deduplicated replay is still one HTTP attempt — the attempt counter moves"
        );
        assert_eq!(
            counter_value(&text, "valori_vector_inserted_records_total") - rows_before,
            0.0,
            "a deduplicated replay must NOT add another inserted record — this is the \
             'idempotent retries do not inflate mutation counters' requirement"
        );
    }

    // ── Failed insert: validation failure must count as an error attempt,
    // and must NOT add an inserted record ──────────────────────────────────
    {
        let ops_before = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="insert",outcome="error"}"#,
        );
        let rows_before = counter_value(&handle.render(), "valori_vector_inserted_records_total");

        let (status, _body) = post_json(
            &router,
            "/v1/records",
            serde_json::json!({"values": [1.0f32, 0.0, 0.0, 0.0], "collection": "no-such-collection"}),
        )
        .await;
        assert_ne!(status, StatusCode::OK, "an unknown collection must fail");

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="insert",outcome="error"}"#
            ) - ops_before,
            1.0,
            "a failed insert must count as an error-outcome attempt"
        );
        assert_eq!(
            counter_value(&text, "valori_vector_inserted_records_total") - rows_before,
            0.0,
            "a failed insert must not increment the mutation counter"
        );
    }

    // ── Batch insert of N: 1 batch operation, N inserted records, 1
    // batch-size observation — the exact example from the brief ───────────
    {
        let n = 25;
        let batch: Vec<Vec<f32>> = (0..n).map(|i| vec![i as f32, 0.0, 0.0, 0.0]).collect();

        let ops_before = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="batch_insert",outcome="success"}"#,
        );
        let rows_before = counter_value(&handle.render(), "valori_vector_inserted_records_total");
        let batch_size_samples_before =
            histogram_count(&handle.render(), "valori_vector_batch_size");

        let (status, body) = post_json(
            &router,
            "/v1/vectors/batch-insert",
            serde_json::json!({"batch": batch, "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="batch_insert",outcome="success"}"#
            ) - ops_before,
            1.0,
            "one batch call must add exactly 1 batch operation"
        );
        assert_eq!(
            counter_value(&text, "valori_vector_inserted_records_total") - rows_before,
            n as f64,
            "a batch of {n} must add exactly {n} inserted records, not {n} operations"
        );
        assert_eq!(
            histogram_count(&text, "valori_vector_batch_size") - batch_size_samples_before,
            1.0,
            "one batch call must add exactly 1 batch-size observation"
        );
    }

    // ── Search: 1 operation, 1 result-count observation ────────────────────
    {
        let ops_before = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="search",outcome="success"}"#,
        );
        let result_samples_before =
            histogram_count(&handle.render(), "valori_vector_search_result_count");

        let (status, body) = post_json(
            &router,
            "/search",
            serde_json::json!({"query": [1.0f32, 0.0, 0.0, 0.0], "k": 5, "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="search",outcome="success"}"#
            ) - ops_before,
            1.0
        );
        assert_eq!(
            histogram_count(&text, "valori_vector_search_result_count") - result_samples_before,
            1.0,
            "one search call must add exactly 1 result-count observation"
        );
    }

    // ── Delete: 1 operation, 1 deleted record ──────────────────────────────
    {
        let ops_before = counter_value(
            &handle.render(),
            r#"valori_vector_operations_total{operation="delete",outcome="success"}"#,
        );
        let rows_before = counter_value(&handle.render(), "valori_vector_deleted_records_total");

        let (status, body) = post_json(
            &router,
            "/v1/delete",
            serde_json::json!({"id": 0, "collection": "test-vectors"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let text = handle.render();
        assert_eq!(
            counter_value(
                &text,
                r#"valori_vector_operations_total{operation="delete",outcome="success"}"#
            ) - ops_before,
            1.0
        );
        assert_eq!(
            counter_value(&text, "valori_vector_deleted_records_total") - rows_before,
            1.0,
            "one successful delete must add exactly 1 deleted record"
        );
    }
}
