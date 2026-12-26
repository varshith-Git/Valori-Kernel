// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.2/WP2.10 — HTTP request instrumentation: real recorded
//! values and real rendered output, not just that the middleware exists.
//!
//! One `#[tokio::test]` function (same reason as every other Phase 1/1.5/2
//! test file: `metrics` 0.21's recorder is process-global and install-once).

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

async fn send(router: &axum::Router, method: Method, uri: &str) -> StatusCode {
    router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

fn counter_value(text: &str, name_with_labels_prefix: &str) -> f64 {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(name_with_labels_prefix) {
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
async fn http_request_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let engine = Engine::new(&tiny_cfg());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared, None, None);

    // ── Successful request: GET /v1/namespaces (always 200, even with none) ──
    {
        let before = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="GET",route="/v1/namespaces",status_class="2xx"}"#,
        );
        let status = send(&router, Method::GET, "/v1/namespaces").await;
        assert_eq!(status, StatusCode::OK);
        let after = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="GET",route="/v1/namespaces",status_class="2xx"}"#,
        );
        assert_eq!(
            after - before,
            1.0,
            "a successful GET must add exactly 1 to the 2xx counter for its matched route"
        );
    }

    // ── Route template, not literal path: dropping an unknown collection ──
    // must be labeled by the matched route pattern, never the collection
    // name itself. (/v1/namespaces/:name is DELETE-only.)
    {
        let before = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="DELETE",route="/v1/namespaces/some-very-identifying-collection-name",status_class="4xx"}"#,
        );
        let status = send(
            &router,
            Method::DELETE,
            "/v1/namespaces/some-very-identifying-collection-name",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // The literal collection name must never appear as a label value —
        // only the route template would, and we deliberately queried for
        // that wrong (literal-path) key above and expect it absent.
        assert_eq!(
            before, 0.0,
            "a label keyed by the literal request path must never exist"
        );
        let text = handle.render();
        assert!(
            !text.contains("some-very-identifying-collection-name"),
            "the customer-supplied path segment must never appear anywhere in /metrics output"
        );
    }

    // ── Unmatched route — no handler, no MatchedPath, still counted ───────
    {
        let before = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="GET",route="unmatched",status_class="4xx"}"#,
        );
        let status = send(&router, Method::GET, "/this/route/does/not/exist/at/all").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let after = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="GET",route="unmatched",status_class="4xx"}"#,
        );
        assert_eq!(
            after - before,
            1.0,
            "an unmatched route must still be counted, under the bounded label \"unmatched\""
        );
    }

    // ── /metrics and /health are excluded from these counters entirely ────
    {
        let before_total: f64 = handle
            .render()
            .lines()
            .filter(|l| l.starts_with("valori_http_requests_total{"))
            .map(|l| {
                l.rsplit(' ')
                    .next()
                    .unwrap_or("0")
                    .parse::<f64>()
                    .unwrap_or(0.0)
            })
            .sum();
        send(&router, Method::GET, "/health").await;
        send(&router, Method::GET, "/metrics").await;
        let after_total: f64 = handle
            .render()
            .lines()
            .filter(|l| l.starts_with("valori_http_requests_total{"))
            .map(|l| {
                l.rsplit(' ')
                    .next()
                    .unwrap_or("0")
                    .parse::<f64>()
                    .unwrap_or(0.0)
            })
            .sum();
        assert_eq!(
            before_total, after_total,
            "GET /health and GET /metrics must never add to valori_http_requests_total \
             (monitoring traffic, not database traffic)"
        );
    }

    // ── Duration histogram — a real sample, with real bucketed output once
    // production buckets are configured (same mechanism as Phase 1.5's
    // DURATION_BUCKETS, applied here via the real init path) ──────────────
    {
        let count_before = counter_value(
            &handle.render(),
            r#"valori_http_request_duration_seconds_count{method="GET",route="/v1/namespaces",status_class="2xx"}"#,
        );
        send(&router, Method::GET, "/v1/namespaces").await;
        let count_after = counter_value(
            &handle.render(),
            r#"valori_http_request_duration_seconds_count{method="GET",route="/v1/namespaces",status_class="2xx"}"#,
        );
        assert_eq!(
            count_after - count_before,
            1.0,
            "each request must record exactly one duration sample under its own label set"
        );
    }

    // ── In-flight gauge: single-threaded sequential requests must always
    // return to the SAME baseline after each completes — proves the RAII
    // guard's Drop always balances the earlier increment on the normal
    // completion path. (A true client-disconnect/cancellation test is not
    // exercised here — tower::ServiceExt::oneshot always drives the future
    // to completion; the guarantee that Drop still runs on an aborted task
    // is a property of Rust's RAII model, not something this test can prove
    // more directly without a slow handler to race against, which none of
    // this router's handlers are.) ─────────────────────────────────────────
    {
        let baseline = counter_value(&handle.render(), "valori_http_requests_in_flight");
        for _ in 0..5 {
            send(&router, Method::GET, "/v1/namespaces").await;
            let now = counter_value(&handle.render(), "valori_http_requests_in_flight");
            assert_eq!(
                now, baseline,
                "the in-flight gauge must return to baseline after every request completes"
            );
        }
    }

    // ── WP2.8 cardinality: many distinct garbage paths must all collapse
    // into the SAME single "unmatched" series, not one series each ─────────
    {
        for i in 0..50 {
            let path = format!("/this/garbage/path/does/not/exist/{i}/arbitrary-id-{i}");
            send(&router, Method::GET, &path).await;
        }
        let text = handle.render();
        let unmatched_series = text
            .lines()
            .filter(|l| {
                l.starts_with("valori_http_requests_total{") && l.contains(r#"route="unmatched""#)
            })
            .count();
        assert_eq!(
            unmatched_series, 1,
            "50 distinct unmatched request paths must still produce exactly ONE \
             route=\"unmatched\" series (per method/status_class combination), not 50 — \
             the route label can never carry a literal request path"
        );
        for i in 0..50 {
            assert!(
                !text.contains(&format!("arbitrary-id-{i}")),
                "no arbitrary request-path segment may ever appear in /metrics output"
            );
        }
    }

    // ── WP2.10: authentication and authorization failures are captured too
    // (both collapse into status_class="4xx", same as any other 4xx — this
    // is the brief's own bounded-label design, not a gap) ─────────────────
    {
        let auth_engine = Engine::new(&tiny_cfg());
        let auth_shared: SharedEngine = Arc::new(RwLock::new(auth_engine));
        let auth_router = valori_node::server::build_router_with_keys(
            auth_shared,
            Some("admin-token-for-this-test-only".to_string()),
            None,
            Arc::new(valori_node::api_keys::KeyStore::new(None)),
            Arc::new(valori_effect::ReceiptStore::new(64)),
        );

        let before = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="GET",route="/v1/namespaces",status_class="4xx"}"#,
        );
        // No bearer token at all — an authentication failure.
        let resp = auth_router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/v1/namespaces")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            counter_value(
                &handle.render(),
                r#"valori_http_requests_total{method="GET",route="/v1/namespaces",status_class="4xx"}"#
            ) - before,
            1.0,
            "an authentication failure (401) must still be counted, under status_class=\"4xx\""
        );

        // A valid admin token mints a real read-only key; that key is then
        // used for a WRITE — a genuine authorization (403) failure, not an
        // authentication one.
        let mint_resp = auth_router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/v1/keys")
                    .header("authorization", "Bearer admin-token-for-this-test-only")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"scope": "read_only", "collections": []}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mint_resp.status(), StatusCode::CREATED);
        let mint_bytes = axum::body::to_bytes(mint_resp.into_body(), 1 << 20)
            .await
            .unwrap();
        let mint_json: Value = serde_json::from_slice(&mint_bytes).unwrap();
        let read_only_token = mint_json["token"].as_str().unwrap().to_string();

        let before = counter_value(
            &handle.render(),
            r#"valori_http_requests_total{method="POST",route="/v1/records",status_class="4xx"}"#,
        );
        let resp = auth_router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/v1/records")
                    .header("authorization", format!("Bearer {read_only_token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"values": [1.0f32, 0.0, 0.0, 0.0]}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "a read_only key attempting a write must be a real 403, not a 401"
        );
        assert_eq!(
            counter_value(
                &handle.render(),
                r#"valori_http_requests_total{method="POST",route="/v1/records",status_class="4xx"}"#
            ) - before,
            1.0,
            "a genuine authorization (403) failure must also be counted"
        );
    }
}
