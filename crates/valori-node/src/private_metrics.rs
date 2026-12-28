// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.1 — private metrics listener.
//!
//! Lives in the library (not `main.rs`) specifically so it is reachable from
//! `tests/*.rs`: `main.rs` is the binary entrypoint and its own items are not
//! part of the `valori_node` library, so integration tests cannot exercise
//! anything defined only there. See docs/OBSERVABILITY.md's "Private metrics
//! listener" section for the design this implements.

use axum::response::IntoResponse;

/// Blocks `/metrics` on the PUBLIC router once the private metrics listener
/// is enabled — the point of the private listener is that `/metrics` is no
/// longer reachable on the database API port at all, not duplicated.
/// Applied only by the production entrypoint (`main.rs`) via
/// `.layer(axum::middleware::from_fn(block_public_metrics))`, never inside
/// `build_router`/`build_cluster_router` themselves, so every existing test
/// that calls those directly keeps full, unconditional access to `/metrics`
/// regardless of this env-gated production behavior.
pub async fn block_public_metrics(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if req.uri().path() == "/metrics" {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    next.run(req).await
}

/// A plain ctrl-c/SIGTERM wait, no flush/snapshot logic — the private
/// listener holds no state of its own to flush on shutdown.
async fn metrics_listener_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

/// Attempts to bind `bind` and, on success, spawns `router` on it as an
/// independent background task; returns whether the bind succeeded so a
/// caller (or a test) can observe the outcome without racing the spawned
/// task. A bind failure is logged and does NOT propagate as an error or
/// panic — it must not crash the main database process (WP2.1: "monitoring
/// failures must remain isolated from database operations"). The public
/// router already had `/metrics` blocked by `block_public_metrics` at the
/// point this is called in `main.rs`, so a failed bind here means metrics
/// are unreachable on EITHER surface until fixed — never a silent fallback
/// to public exposure.
pub async fn spawn_private_metrics_listener(
    bind: std::net::SocketAddr,
    router: axum::Router,
) -> bool {
    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(
                "Private metrics listener failed to bind {bind}: {e} — /metrics is NOT \
                 reachable on the public router (VALORI_METRICS_ENABLED=1) and the private \
                 listener did not start. Database operations are unaffected."
            );
            return false;
        }
    };
    tracing::info!("Private metrics listener on {bind} (/metrics only)");
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router)
            .with_graceful_shutdown(metrics_listener_shutdown_signal())
            .await
        {
            tracing::error!("Private metrics listener exited with an error: {e}");
        }
    });
    true
}
