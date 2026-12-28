// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.2 — shared HTTP request instrumentation, one implementation
//! used by both `server.rs` (standalone) and `cluster_server.rs` (cluster).
//!
//! Metrics:
//!   - `valori_http_requests_total` (counter) — one per request that reaches
//!     this middleware, labeled `method`/`route`/`status_class`.
//!   - `valori_http_request_duration_seconds` (histogram) — same labels.
//!   - `valori_http_requests_in_flight` (gauge, unlabeled) — incremented on
//!     entry, decremented via `Drop`, so a cancelled request (the client
//!     disconnects while `next.run(req).await` is still pending — axum drops
//!     the handler future) or an early `return`/`?` anywhere inside the
//!     handler stack still decrements it. There is no code path through this
//!     middleware that increments without a matching, guaranteed decrement.
//!
//! Labels are deliberately bounded: `method` is the HTTP method (GET/POST/
//! ...), `route` is the axum-matched route **template** (e.g.
//! `/v1/collections/:name`, never the literal request path — see
//! `MatchedPath` below), and `status_class` is `2xx`/`3xx`/`4xx`/`5xx`. None
//! of these can ever carry a collection name, record id, project id, API
//! key, query string, or any other customer-controlled value.
//!
//! **Latency semantics**: the duration measures from middleware entry to
//! `next.run(req).await` returning a `Response` — i.e. when the handler
//! (and every inner layer) has finished producing the response object, NOT
//! when the response body has finished streaming to the client. For the
//! overwhelming majority of handlers in this codebase (JSON bodies built
//! and returned in full) these are the same instant; for a handler that
//! streams a body lazily, this measures response *creation*, not complete
//! delivery. Axum's own middleware model does not give a hook that fires
//! after the body has been fully written to the socket without wrapping the
//! `Body` type itself, which this phase does not do (out of proportion to
//! what's needed here).
//!
//! **Excluded from these metrics**: `/metrics` and `/health` — the two
//! endpoints that exist specifically to be scraped/probed by monitoring
//! infrastructure, not by database clients. Counting scrape traffic as
//! "database request statistics" would make those two counters measure the
//! monitoring system's own polling interval rather than real traffic.
//!
//! **Never recorded**: request/response bodies, query strings, headers, or
//! credentials — none of those are ever read by this middleware at all.

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use std::time::Instant;

const EXCLUDED_ROUTES: &[&str] = &["/metrics", "/health"];

/// Decrements `valori_http_requests_in_flight` on drop — guaranteed to run
/// whether the middleware returns normally, the handler panics-unwinds, or
/// the request future is dropped by axum because the client disconnected
/// mid-request (cancellation). This is what makes the gauge leak-proof: there
/// is exactly one place that increments (`InFlightGuard::new`) and the
/// compiler guarantees the matching decrement runs.
struct InFlightGuard;

impl InFlightGuard {
    fn new() -> Self {
        metrics::increment_gauge!("valori_http_requests_in_flight", 1.0);
        Self
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        metrics::decrement_gauge!("valori_http_requests_in_flight", 1.0);
    }
}

pub async fn http_metrics_middleware(req: Request, next: Next) -> Response {
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_string());

    // `/metrics`/`/health` are monitoring traffic, not database traffic —
    // excluded entirely, not even counted as "unmatched".
    if let Some(p) = &path {
        if EXCLUDED_ROUTES.contains(&p.as_str()) {
            return next.run(req).await;
        }
    }

    // `Method::as_str()` returns `&'static str` for every standard HTTP
    // method (no allocation); non-standard methods are rare enough on this
    // router that falling back to "other" (also `&'static str`) costs
    // nothing in the common case and avoids ever allocating here.
    let method: &'static str = match req.method().as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => "other",
    };
    // No MatchedPath extension means no route matched at all (a genuine
    // 404) — "unmatched" is itself a bounded, fixed label value, never the
    // literal unmatched path. This is the one label that genuinely needs an
    // owned String: the real route template only exists as a `&str` borrowed
    // from `req`'s extensions, which `next.run(req)` below consumes.
    let route = path.unwrap_or_else(|| "unmatched".to_string());

    let _in_flight = InFlightGuard::new();
    let start = Instant::now();

    let response = next.run(req).await;

    // `&'static str`, not `format!` — status classes are a fixed 5-value set.
    let status_class: &'static str = match response.status().as_u16() / 100 {
        1 => "1xx",
        2 => "2xx",
        3 => "3xx",
        4 => "4xx",
        5 => "5xx",
        _ => "other",
    };
    let elapsed = start.elapsed().as_secs_f64();

    metrics::counter!(
        "valori_http_requests_total",
        1u64,
        "method" => method,
        "route" => route.clone(),
        "status_class" => status_class
    );
    metrics::histogram!(
        "valori_http_request_duration_seconds",
        elapsed,
        "method" => method,
        "route" => route,
        "status_class" => status_class
    );

    response
}
