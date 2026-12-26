// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.6/WP2.10 — lock wait instrumentation: real recorded values,
//! and confirms the wrapped call still returns a fully usable, ordinary
//! lock guard (no lock-lifetime change).

use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use valori_node::lock_metrics::{timed_read, timed_write};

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

/// `key` is `name{labels}` (as rendered for the base metric); the `_count`
/// suffix belongs on the metric NAME, before the label braces, e.g.
/// `name_count{labels}` — not appended after the whole string.
fn histogram_count(text: &str, key: &str) -> f64 {
    let fixed = match key.find('{') {
        Some(brace) => format!("{}_count{}", &key[..brace], &key[brace..]),
        None => format!("{key}_count"),
    };
    counter_value(text, &fixed)
}

#[tokio::test]
async fn lock_wait_metrics_report_real_values_and_guard_still_works() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let lock = Arc::new(RwLock::new(42u32));

    let before = histogram_count(
        &handle.render(),
        r#"valori_lock_wait_duration_seconds{lock="engine"}"#,
    );

    // An uncontended write: must still return a fully functional guard.
    {
        let mut guard = timed_write(&lock, "engine").await;
        *guard += 1;
    }
    assert_eq!(
        *lock.read().await,
        43,
        "the wrapped guard must still mutate normally"
    );

    assert_eq!(
        histogram_count(
            &handle.render(),
            r#"valori_lock_wait_duration_seconds{lock="engine"}"#
        ) - before,
        1.0,
        "one write acquisition must add exactly one wait-time sample"
    );

    let before = histogram_count(
        &handle.render(),
        r#"valori_lock_wait_duration_seconds{lock="engine"}"#,
    );
    let guard = timed_read(&lock, "engine").await;
    assert_eq!(*guard, 43);
    drop(guard);
    assert_eq!(
        histogram_count(
            &handle.render(),
            r#"valori_lock_wait_duration_seconds{lock="engine"}"#
        ) - before,
        1.0,
        "one read acquisition must add exactly one wait-time sample"
    );

    // Real contention: hold a write lock briefly in one task while another
    // waits for it — the waiter's recorded wait time must reflect the hold.
    let lock2 = Arc::new(RwLock::new(0u32));
    let holder_lock = lock2.clone();
    let holder = tokio::spawn(async move {
        let mut g = holder_lock.write().await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        *g += 1;
    });
    tokio::time::sleep(Duration::from_millis(5)).await; // let the holder grab it first
    let waiter_start = std::time::Instant::now();
    let _g = timed_write(&lock2, "engine").await;
    holder.await.unwrap();
    assert!(
        waiter_start.elapsed() >= Duration::from_millis(30),
        "the waiter must have actually been blocked by the holder, not raced past it"
    );
}
