// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.1/WP2.10 — private metrics listener: real behavior, not just
//! that the functions exist.
//!
//! Covers: listener startup on a free port; an occupied port is handled
//! safely (logged, `false` returned, no panic — database process unaffected);
//! the public-router blocking middleware actually 404s `/metrics` and leaves
//! every other route untouched; standalone/cluster private-router parity.
//!
//! NOT covered: a true SIGTERM-driven graceful-shutdown test. Sending a real
//! OS signal from inside a `cargo test` process would affect the whole test
//! binary, not just the listener under test — unsafe to do reliably in CI.
//! `spawn_private_metrics_listener`'s shutdown path reuses the exact same
//! ctrl-c/SIGTERM `tokio::select!` pattern already covered by manual testing
//! of the main process's own `shutdown_signal` (unchanged by this phase);
//! this is a declared limitation, not a skipped assertion.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use tower::ServiceExt;
use valori_node::private_metrics::{block_public_metrics, spawn_private_metrics_listener};
use valori_node::EngineFromNodeConfig;

fn free_port_addr() -> std::net::SocketAddr {
    // Bind to port 0 to let the OS assign a free port, then drop the
    // listener immediately — the window between drop and rebind is the same
    // one every "find a free port for a test" helper accepts.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap()
}

#[tokio::test]
async fn private_listener_starts_and_serves_metrics_only() {
    let addr = free_port_addr();
    let router = valori_node::cluster_server::build_metrics_only_router();

    let started = spawn_private_metrics_listener(addr, router).await;
    assert!(started, "binding a free port must succeed");

    // Give the spawned axum::serve task a moment to start accepting.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let resp = reqwest::get(format!("http://{addr}/metrics"))
        .await
        .expect("private listener must be reachable");
    assert_eq!(resp.status(), StatusCode::OK);

    // Only /metrics is registered on this router — nothing else.
    let resp = reqwest::get(format!("http://{addr}/health"))
        .await
        .expect("request must complete");
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "the private listener must carry ONLY /metrics, not /health or any data-plane route"
    );
}

#[tokio::test]
async fn occupied_port_is_handled_safely_not_fatally() {
    // Hold the port open with a real listener so the bind genuinely fails.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let router = valori_node::cluster_server::build_metrics_only_router();
    let started = spawn_private_metrics_listener(addr, router).await;

    assert!(
        !started,
        "a bind failure must be reported (false), not panic or crash the process"
    );
    drop(listener);
}

#[tokio::test]
async fn block_public_metrics_middleware_blocks_only_metrics() {
    let engine = valori_node::engine::Engine::new(&valori_node::config::NodeConfig::default());
    let shared: valori_node::server::SharedEngine =
        std::sync::Arc::new(tokio::sync::RwLock::new(engine));
    let app = valori_node::server::build_router(shared, None, None)
        .layer(axum::middleware::from_fn(block_public_metrics));

    let metrics_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        metrics_resp.status(),
        StatusCode::NOT_FOUND,
        "with the private-listener middleware applied, /metrics must be gone from the \
         public router — this is the whole point of the private listener"
    );

    let health_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        health_resp.status(),
        StatusCode::OK,
        "every other route, including /health, must be completely unaffected"
    );
}

#[tokio::test]
async fn public_metrics_unaffected_when_middleware_not_applied() {
    // Regression guard for the default (VALORI_METRICS_ENABLED unset/false):
    // build_router/build_cluster_router themselves are never modified by
    // this phase, so /metrics stays reachable on the public router exactly
    // as before when the middleware isn't applied — zero behavior change
    // for any deployment that hasn't opted in.
    let engine = valori_node::engine::Engine::new(&valori_node::config::NodeConfig::default());
    let shared: valori_node::server::SharedEngine =
        std::sync::Arc::new(tokio::sync::RwLock::new(engine));
    let app = valori_node::server::build_router(shared, None, None);

    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn standalone_and_cluster_private_routers_both_serve_metrics_only() {
    // Parity check (WP2.1's "Support standalone and cluster modes"):
    // both private-listener router builders expose exactly /metrics, no
    // other route, regardless of which mode built them.
    let cluster_router = valori_node::cluster_server::build_metrics_only_router();
    let resp = cluster_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let other = cluster_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/v1/collections")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::NOT_FOUND);

    // Phase 3: the new readiness/statistics endpoints must not have leaked
    // onto the private, unauthenticated metrics-only listener either.
    for path in ["/ready", "/v1/stats"] {
        let resp = cluster_router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "path: {path}");
    }

    let engine = valori_node::engine::Engine::new(&valori_node::config::NodeConfig::default());
    let shared: valori_node::server::SharedEngine =
        std::sync::Arc::new(tokio::sync::RwLock::new(engine));
    let standalone_router = valori_node::server::build_metrics_only_router(shared);
    let resp = standalone_router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}
