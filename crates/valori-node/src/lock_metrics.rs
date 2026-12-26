// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.6 — lock contention monitoring, scoped deliberately small.
//!
//! `valori_lock_wait_duration_seconds{lock}` — time spent BLOCKED waiting to
//! acquire a lock, for a small, static allowlist of lock categories (just
//! `"engine"` today — the standalone `SharedEngine` (`Arc<RwLock<Engine>>`),
//! the one lock essentially every standalone request already passes through,
//! making it the obvious, highest-value first instrumentation point — "do
//! not instrument every lock unnecessarily").
//!
//! Implementation: time BEFORE calling `.write()`/`.read()` and record
//! immediately after it resolves, then return the guard completely
//! unmodified. This adds zero lock-lifetime change (the guard's own Drop
//! timing is untouched), zero new synchronization (no additional lock, no
//! channel, just an `Instant::now()` and a `metrics::histogram!` call on
//! either side of the existing `.write()/.read()` call this phase does not
//! otherwise change), and metric registration happens outside any critical
//! section (the macro call for a pre-registered metric is a lock-free atomic
//! operation, not new registration — see `.claude/rules/determinism.md`'s
//! "no heap allocation inside hot paths" spirit, respected here by never
//! allocating or registering anything new while a lock is held).
//!
//! **Deliberately NOT implemented**: `valori_lock_hold_duration_seconds`
//! (time the lock is actually HELD, not just waited for). Measuring hold
//! time correctly needs to know when the guard is dropped, which means
//! either wrapping the guard in a newtype with its own `Drop` (non-trivial
//! `Deref`/`DerefMut` boilerplate across every one of the engine's existing
//! `.read()`/`.write()` call sites, a real risk of introducing a lifetime or
//! aliasing bug in code this phase is told not to destabilize) or manually
//! bracketing every critical section with a second timestamp (easy to apply
//! inconsistently, and genuinely changes nothing about correctness but adds
//! a lot of surface for very little signal beyond what the handler-level
//! `valori_vector_operation_duration_seconds`/`valori_graph_operation_duration_seconds`
//! already report for the common case where the lock is held for
//! essentially the whole handler body). This phase's own brief explicitly
//! allows this: "If instrumentation materially changes execution behavior,
//! document the limitation and defer that measurement" — deferred to a
//! dedicated design pass (Phase 3 prerequisite), not silently implemented
//! partially.
//!
//! **Cluster mode is out of scope here, not silently skipped**: a cluster
//! write does not take a simple in-process `RwLock` the HTTP handler itself
//! waits on — it goes through Raft consensus (`raft.client_write`), a
//! fundamentally different latency source (network round-trips to a quorum,
//! not a mutex) that this wait/hold model doesn't fit. Cluster-side
//! consensus latency already has its own, more appropriate instrumentation
//! surface (`valori_raft_*` gauges) — adding a same-shaped "lock" metric for
//! a non-lock bottleneck would mislabel what's actually being measured.

use std::time::Instant;

/// Acquire a write lock, recording how long this call was blocked waiting
/// for it under the given (small, static) `lock` category label.
pub async fn timed_write<'a, T>(
    lock: &'a tokio::sync::RwLock<T>,
    category: &'static str,
) -> tokio::sync::RwLockWriteGuard<'a, T> {
    let start = Instant::now();
    let guard = lock.write().await;
    metrics::histogram!(
        "valori_lock_wait_duration_seconds",
        start.elapsed().as_secs_f64(),
        "lock" => category
    );
    guard
}

/// Same as [`timed_write`], for a read lock.
pub async fn timed_read<'a, T>(
    lock: &'a tokio::sync::RwLock<T>,
    category: &'static str,
) -> tokio::sync::RwLockReadGuard<'a, T> {
    let start = Instant::now();
    let guard = lock.read().await;
    metrics::histogram!(
        "valori_lock_wait_duration_seconds",
        start.elapsed().as_secs_f64(),
        "lock" => category
    );
    guard
}
