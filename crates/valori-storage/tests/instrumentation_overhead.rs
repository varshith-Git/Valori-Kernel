// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 1.5 verification: measures, rather than assumes, the cost of the
//! `metrics::` calls Phase 1/1.5 added.
//!
//! `#[ignore]`d by default (consistent with `.claude/rules/testing.md`'s
//! "Benchmarks ... not a substitute for correctness tests" — this is timing,
//! not a pass/fail correctness check, and timing numbers from a shared dev
//! machine are single-run and environment-dependent, per
//! `.claude/skills/benchmark/SKILL.md`'s "never claim an improvement from
//! one noisy run"). Run explicitly with:
//!   cargo test -p valori-storage --test instrumentation_overhead -- \
//!     --ignored --nocapture
//!
//! Two measurements inside ONE test function (same reason every other test
//! file in this phase is single-function: `metrics` 0.21 allows exactly one
//! recorder install per process, so a second `#[test]` here would race this
//! one for that install under cargo's default concurrent-within-a-binary
//! test execution — even under `--ignored`). Both reuse the same
//! single-process before/after-recorder-install trick as
//! `determinism_vs_instrumentation.rs`: "no recorder" then "install" then
//! "real recorder" is a true, reliable on/off split.
//!
//! 1. **Pure macro-dispatch cost** — a tight loop of ONLY
//!    `metrics::counter!`/`histogram!` calls, no I/O at all. Isolates the
//!    cost of the `metrics` facade + `metrics-exporter-prometheus`'s sharded
//!    atomic storage from everything else.
//! 2. **Real commit-path cost** — the actual `EventCommitter::commit_event`
//!    path (kernel apply + WAL append + fsync) this phase instrumented,
//!    which is expected to show the macro cost as noise under the dominant
//!    fsync cost, not as a measurable regression.
//!
//! What this does NOT cover, and why (explicitly a declared limitation —
//! `docs/OBSERVABILITY.md` repeats this): concurrent HTTP requests,
//! concurrent `/metrics` scrapes, and P50/P95/P99 under load all need a
//! live `valori-node` process under real concurrency. A one-off run of
//! those on a shared, noisy dev machine would be exactly the kind of
//! unreliable single-run number the benchmark skill warns against, and nothing
//! in this workspace already isolates HTTP/serialization overhead from
//! metrics-call overhead at that level. The reproducible command for a
//! reader with a quiet, dedicated machine: build and run `valori-node` from
//! `main` and from this branch each on `:3000`, then
//! `python3 benchmarks/run_benchmark.py` (or `local_perf.py --million`
//! after `pip install -e python/`) against each, and diff the reported
//! throughput/latency.

use metrics_exporter_prometheus::PrometheusBuilder;
use std::time::Instant;
use tempfile::tempdir;
use valori_kernel::event::KernelEvent;
use valori_kernel::state::kernel::KernelState;
use valori_kernel::types::id::RecordId;
use valori_kernel::types::vector::FxpVector;
use valori_storage::events::event_commit::EventCommitter;
use valori_storage::events::event_journal::EventJournal;
use valori_storage::events::event_log::EventLogWriter;

fn insert_event(id: u32) -> KernelEvent {
    KernelEvent::InsertRecord {
        id: RecordId(id),
        vector: FxpVector::new_zeros(16),
        metadata: None,
        tag: 0,
    }
}

fn run_commits(dir: &std::path::Path, tag: &str, n: u32) -> std::time::Duration {
    let log_path = dir.join(format!("{tag}.log"));
    let event_log = EventLogWriter::open(&log_path, Some(16)).unwrap();
    let journal = EventJournal::new();
    let mut committer = EventCommitter::new(event_log, journal, KernelState::new());
    let start = Instant::now();
    for i in 0..n {
        committer.commit_event(insert_event(i)).unwrap();
    }
    start.elapsed()
}

#[test]
#[ignore]
fn instrumentation_overhead_disabled_vs_enabled() {
    const MACRO_N: u32 = 1_000_000;
    const COMMIT_N: u32 = 20_000;

    // ── Phase A: DISABLED — no recorder installed yet (global no-op) ──────
    let macro_disabled = {
        let start = Instant::now();
        for i in 0..MACRO_N {
            metrics::counter!("bench_counter_phase", 1u64);
            metrics::histogram!("bench_histogram_phase_duration_seconds", i as f64);
        }
        start.elapsed()
    };
    let dir = tempdir().unwrap();
    let commit_disabled = run_commits(dir.path(), "disabled", COMMIT_N);

    // ── Install a real recorder — the only on/off transition point ────────
    let recorder = PrometheusBuilder::new().build_recorder();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    // ── Phase B: ENABLED — identical workloads, real recorder active ──────
    let macro_enabled = {
        let start = Instant::now();
        for i in 0..MACRO_N {
            metrics::counter!("bench_counter_phase", 1u64);
            metrics::histogram!("bench_histogram_phase_duration_seconds", i as f64);
        }
        start.elapsed()
    };
    let commit_enabled = run_commits(dir.path(), "enabled", COMMIT_N);

    println!(
        "\n[instrumentation_overhead] single run, environment-dependent — see this file's \
         module doc for what this does and does not cover.\n\
         \n\
         Pure macro dispatch, {MACRO_N} iterations of (counter!+histogram!):\n\
         \u{20} no recorder installed:   {macro_disabled:?}  ({:.1} ns/iter)\n\
         \u{20} real recorder installed: {macro_enabled:?}  ({:.1} ns/iter)\n\
         \n\
         Real commit path (kernel apply + WAL append + fsync), {COMMIT_N} single-event commits:\n\
         \u{20} no recorder installed:   {commit_disabled:?}  ({:.1} \u{3bc}s/commit, {:.0} commits/sec)\n\
         \u{20} real recorder installed: {commit_enabled:?}  ({:.1} \u{3bc}s/commit, {:.0} commits/sec)\n\
         \u{20} This path is fsync-dominated: expect the macro-call cost above to be noise \
         relative to the ~1 fsync/commit cost, not a measurable regression.",
        macro_disabled.as_nanos() as f64 / MACRO_N as f64,
        macro_enabled.as_nanos() as f64 / MACRO_N as f64,
        commit_disabled.as_micros() as f64 / COMMIT_N as f64,
        COMMIT_N as f64 / commit_disabled.as_secs_f64(),
        commit_enabled.as_micros() as f64 / COMMIT_N as f64,
        COMMIT_N as f64 / commit_enabled.as_secs_f64(),
    );
}
