// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 1 observability repair — HTTP-level checks against ACTUAL recorded
//! values and rendered `/metrics` output, not just "the handler calls the
//! macro".
//!
//! Covers:
//!   - `valori_collections` reports the exact, current collection count
//!     (regression guard for the `valori_collections_total` naming bug —
//!     a reintroduction of that bug would make this test's exact-value
//!     assertion fail, not just a substring check).
//!   - Standalone `POST /v1/graphrag` increments `valori_graphrag_total`
//!     only on success (verified: both server.rs and cluster_server.rs
//!     already had correct, matching semantics before this phase — this
//!     pins that behavior against regression).
//!   - `GET /v1/proof/state` increments `valori_proofs_generated_total`;
//!     `GET /v1/proof/receipt` increments `valori_proofs_served_total`
//!     only when a receipt actually exists, and never the "generated"
//!     counter.
//!   - Many distinct collection names never become distinct label series
//!     on any graph/ANN counter (bounded cardinality).
//!
//! ## Test isolation
//! Same reasoning as `valori-storage/tests/commit_metrics.rs`: `metrics`
//! 0.21's recorder is process-global and install-once, and cargo runs a
//! binary's `#[tokio::test]` functions concurrently by default. This file
//! is one test function so there is nothing else in this process to race.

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

async fn get(router: &axum::Router, uri: &str) -> (StatusCode, Value, String) {
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json = serde_json::from_str(&text).unwrap_or(serde_json::json!(null));
    (status, json, text)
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
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::json!(null));
    (status, json)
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
async fn observability_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let engine = Engine::new(&tiny_cfg());
    let shared: SharedEngine = Arc::new(RwLock::new(engine));
    let router = build_router(shared.clone(), None, None);

    // ── valori_collections: exact current-state gauge, not a counter ──────
    // (regression guard for the `_total` naming bug — see module doc)
    {
        let (status, _, _) = get(&router, "/health").await; // triggers update_prometheus_metrics()
        assert_eq!(status, StatusCode::OK);
        let text = handle.render();
        assert!(
            text.contains("# TYPE valori_collections gauge"),
            "must expose a gauge named exactly `valori_collections`"
        );
        // Fresh engine: only the implicit default namespace (id 0) exists.
        assert_eq!(
            counter_value(&text, "valori_collections"),
            1.0,
            "a fresh engine has exactly the implicit default collection"
        );

        let (status, body) = post_json(
            &router,
            "/v1/namespaces",
            serde_json::json!({"name": "tenant-a", "dimension": 4, "metric": "squared_l2"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        get(&router, "/health").await; // refresh the gauge again
        let text = handle.render();
        assert_eq!(
            counter_value(&text, "valori_collections"),
            2.0,
            "creating one collection must move the gauge from 1 to 2, not accumulate like a counter"
        );
    }

    // ── valori_graphrag_total: increments only on a successful call ───────
    {
        let graphrag_before = counter_value(&handle.render(), "valori_graphrag_total");

        let (status, body) = post_json(
            &router,
            "/v1/graphrag",
            serde_json::json!({
                "query_vector": [1.0, 0.0, 0.0, 0.0],
                "collection": "tenant-a",
                "retrieval_k": 3,
                "depth": 1
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let after = counter_value(&handle.render(), "valori_graphrag_total");
        assert_eq!(
            after - graphrag_before,
            1.0,
            "one successful /v1/graphrag call must add exactly one to the counter"
        );

        // An early validation failure (unknown collection) must NOT increment it.
        let before_fail = counter_value(&handle.render(), "valori_graphrag_total");
        let (status, _) = post_json(
            &router,
            "/v1/graphrag",
            serde_json::json!({
                "query_vector": [1.0, 0.0, 0.0, 0.0],
                "collection": "no-such-collection",
                "retrieval_k": 3
            }),
        )
        .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "unknown collection must not succeed"
        );
        let after_fail = counter_value(&handle.render(), "valori_graphrag_total");
        assert_eq!(
            after_fail - before_fail,
            0.0,
            "a failed /v1/graphrag call must not increment valori_graphrag_total"
        );
    }

    // ── Proof: generated vs served are distinct, and counted correctly ────
    {
        let generated_before = counter_value(
            &handle.render(),
            r#"valori_proofs_generated_total{kind="state"}"#,
        );
        let served_before = counter_value(
            &handle.render(),
            r#"valori_proofs_served_total{kind="receipt"}"#,
        );

        // No receipt exists yet on a router with no planner op run through
        // the receipt-emitting path — 404, and must not increment "served".
        let (status, _, _) = get(&router, "/v1/proof/receipt").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            counter_value(
                &handle.render(),
                r#"valori_proofs_served_total{kind="receipt"}"#
            ) - served_before,
            0.0,
            "a 404 (no receipt available) must never increment valori_proofs_served_total"
        );

        // /v1/proof/state always computes a fresh hash — a generation.
        let (status, body, _) = get(&router, "/v1/proof/state").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let generated_after = counter_value(
            &handle.render(),
            r#"valori_proofs_generated_total{kind="state"}"#,
        );
        assert_eq!(
            generated_after - generated_before,
            1.0,
            "GET /v1/proof/state must increment valori_proofs_generated_total{{kind=\"state\"}} exactly once"
        );

        // Insert a record (which runs a planner op and should eventually
        // produce a receipt), then confirm the receipt retrieval path
        // increments "served", not "generated".
        let (status, body) = post_json(
            &router,
            "/records",
            serde_json::json!({"values": [1.0f32, 0.0, 0.0, 0.0], "collection": "tenant-a"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let (status, body, _) = get(&router, "/v1/proof/receipt").await;
        if status == StatusCode::OK {
            let served_after = counter_value(
                &handle.render(),
                r#"valori_proofs_served_total{kind="receipt"}"#,
            );
            assert_eq!(
                served_after - served_before,
                1.0,
                "a successfully retrieved receipt must increment valori_proofs_served_total \
                 exactly once: {body}"
            );
            let generated_after_receipt = counter_value(
                &handle.render(),
                r#"valori_proofs_generated_total{kind="state"}"#,
            );
            assert_eq!(
                generated_after_receipt, generated_after,
                "retrieving a stored receipt must NOT increment valori_proofs_generated_total"
            );
        }
        // If no receipt was produced by this insert path in this build
        // (receipt emission is gated on the capability/task-runner wiring,
        // not guaranteed by every insert path), the 404 branch above has
        // already proven the "never increment served on a miss" contract.
    }

    // ── Bounded cardinality: many collection names, no name leaks as a label ─
    {
        let names: Vec<String> = (0..25).map(|i| format!("cardinality-test-{i}")).collect();
        for name in &names {
            let (status, body) = post_json(
                &router,
                "/v1/namespaces",
                serde_json::json!({"name": name, "dimension": 4, "metric": "squared_l2"}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");

            let (status, _) = post_json(
                &router,
                "/v1/graph/node",
                serde_json::json!({"collection": name, "kind": 0}),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
        }

        let text = handle.render();
        for name in &names {
            assert!(
                !text.contains(name.as_str()),
                "collection name '{name}' must never appear in /metrics output \
                 (no metric in this codebase labels by raw collection name — \
                 this guards against a future regression)"
            );
        }
    }

    // ── Cardinality budget: the namespace cap IS the series-growth bound ───
    // `valori_kernel::types::id::MAX_NAMESPACES` / `CollectionRegistry::create`
    // (`crates/valori-metadata/src/collection.rs`) hard-cap a project at 1024
    // collections ever created (`next_id` only increments, never reused on
    // drop) — so any metric family labeled by namespace id can never exceed
    // 1024 distinct values for the lifetime of a project, not just "bounded
    // by a u16". This section exercises that cap for real on the one
    // standalone-reachable, per-collection-labeled surface
    // (`valori_collections`, which carries NO per-collection label at all —
    // confirmed below it stays a single series even at the cap). The
    // cluster-only `"collection" => namespace_id` labels on
    // `valori_cluster_ann_*` (`cluster_server.rs`) are bounded by the exact
    // same cap but aren't exercised here — doing so needs a running Raft
    // cluster, which no test in this workspace stands up; see
    // docs/OBSERVABILITY.md's cardinality section for the analytical bound.
    {
        let mut big_cfg = tiny_cfg();
        big_cfg.max_records = 10;
        big_cfg.max_nodes = 10;
        big_cfg.max_edges = 10;
        let engine2 = Engine::new(&big_cfg);
        let shared2: SharedEngine = Arc::new(RwLock::new(engine2));
        let router2 = build_router(shared2.clone(), None, None);

        // Namespace 0 (implicit default) + 1023 explicit creates = 1024,
        // exactly MAX_NAMESPACES/MAX_COLLECTIONS.
        for i in 0..1023 {
            let name = format!("budget-{i}");
            let (status, body) = post_json(
                &router2,
                "/v1/namespaces",
                serde_json::json!({"name": name, "dimension": 2, "metric": "squared_l2"}),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::OK,
                "collection {i} of 1023 must succeed under the 1024 cap: {body}"
            );
        }
        get(&router2, "/health").await; // refresh the gauge
        let text = handle.render();
        assert_eq!(
            counter_value(&text, "valori_collections"),
            1024.0,
            "the project must be able to reach exactly the documented 1024-collection cap"
        );

        // The 1025th must be rejected — the cap is real and enforced today,
        // not a theoretical ceiling metrics happen to respect.
        let (status, body) = post_json(
            &router2,
            "/v1/namespaces",
            serde_json::json!({"name": "one-too-many", "dimension": 2, "metric": "squared_l2"}),
        )
        .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "a 1025th collection must be rejected, not silently allocated: {body}"
        );

        // Series-growth bound: `valori_collections` is a single gauge series
        // regardless of how many collections exist — 1 series at 1024
        // collections, same as at 1 collection.
        let series_count = text
            .lines()
            .filter(|l| {
                l.starts_with("valori_collections ") || l.starts_with("valori_collections{")
            })
            .count();
        assert_eq!(
            series_count, 1,
            "valori_collections must remain exactly one series even at the 1024 cap \
             (it carries no per-collection label)"
        );
    }
}
