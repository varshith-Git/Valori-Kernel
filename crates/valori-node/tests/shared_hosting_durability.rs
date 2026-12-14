// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP1 closeout A1: the "cloud durability requirement" regression guard.
//!
//! Valori Cloud's shared-worker ("free tier") hosting must never be
//! weakened by an operator-level `VALORI_WAL_FLUSH_EVERY` opt-in — every
//! shared-worker project forces synchronous (every-commit) fsync
//! unconditionally, regardless of what that env var says, because
//! `shared.rs::open_project` builds each project's `EngineConfig` directly
//! from the project manifest (never from `NodeConfig`/the process
//! environment) and then explicitly calls `.with_flush_every(1)` on the
//! resulting `EventCommitter`. This test proves that end-to-end through the
//! real HTTP surface: even with `VALORI_WAL_FLUSH_EVERY` set to a large
//! batching value in the process environment, a handful of single-event
//! writes (well under any batch threshold) are durable on disk with no
//! explicit flush.

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use valori_node::events::event_replay::recover_from_event_log;
use valori_node::shared::SharedHost;

const ADMIN: &str = "operator-token-00000000000000000000000";
const TOKEN: &str = "project-token-0000000000000000000000000";
const ID: &str = "00000000-0000-0000-0000-00000000000a";

async fn call(app: &Router, method: &str, path: &str, token: &str, body: Value) -> StatusCode {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let _ = to_bytes(response.into_body(), 8 << 20).await.unwrap();
    status
}

#[tokio::test]
async fn shared_worker_projects_ignore_wal_flush_every_and_stay_synchronous() {
    // SAFETY: single-threaded w.r.t. this env var — no other test in this
    // binary reads/writes VALORI_WAL_FLUSH_EVERY.
    unsafe {
        std::env::set_var("VALORI_WAL_FLUSH_EVERY", "1000");
    }

    let dir = tempfile::tempdir().unwrap();
    let host = SharedHost::open(dir.path(), ADMIN, 10).unwrap();
    let app = host.router();

    let create = call(
        &app,
        "PUT",
        &format!("/shared/projects/{ID}"),
        ADMIN,
        json!({"worker_auth_token": TOKEN, "max_records": 100}),
    )
    .await;
    assert!(create.is_success(), "{create:?}");

    let collection = call(
        &app,
        "POST",
        &format!("/shared/projects/{ID}/node/v1/namespaces"),
        TOKEN,
        json!({"name": "documents", "dimension": 2, "metric": "squared_l2"}),
    )
    .await;
    assert!(collection.is_success(), "{collection:?}");

    // Well under any historical batch threshold, and nowhere near the
    // VALORI_WAL_FLUSH_EVERY=1000 value set above.
    const N_RECORDS: usize = 5;
    for i in 0..N_RECORDS {
        let insert = call(
            &app,
            "POST",
            &format!("/shared/projects/{ID}/node/v1/records"),
            TOKEN,
            json!({"collection": "documents", "values": [i as f64, 0.0]}),
        )
        .await;
        assert!(insert.is_success(), "{insert:?}");
    }

    // No explicit flush call anywhere above — read the project's event log
    // directly off disk exactly as a fresh process restart would. Replay
    // the decoded state's record count rather than a raw log-entry count,
    // since namespace creation emits implementation-detail bookkeeping
    // events (e.g. an auto-create alongside the explicit configure) not
    // worth pinning exactly here.
    let log_path = dir.path().join(ID).join("events.log");
    let (state, _journal, count) = recover_from_event_log(&log_path).unwrap();
    assert!(count >= N_RECORDS as u64, "sanity: {count} events on disk");
    assert_eq!(
        state.record_count(),
        N_RECORDS,
        "every shared-worker write must already be on disk with no explicit flush, \
         regardless of VALORI_WAL_FLUSH_EVERY — shared-worker hosting must never inherit \
         batched/weaker durability from this env var"
    );

    // SAFETY: cleanup, same single-test ownership of this env var as above.
    unsafe {
        std::env::remove_var("VALORI_WAL_FLUSH_EVERY");
    }
}
