// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 1 observability repair: verifies the actual RECORDED values and
//! RENDERED Prometheus output of the WAL commit/fsync/replay metrics —
//! not just that a metric name appears somewhere in source.
//!
//! Covers:
//!   1. A single default-cadence commit is exactly one logical event
//!      committed AND exactly one physical fsync (no batching opted in).
//!   2. An operator's explicit `with_flush_every(N)` batches N logical
//!      events behind a single physical fsync — "N committed events must
//!      not incorrectly report N physical fsyncs".
//!   3. `commit_batch_ns` is one physical fsync regardless of batch size.
//!   4. The commit-duration histogram records one sample per single-event
//!      commit (not per batch — see the doc comment on
//!      `valori_event_commit_duration_seconds` in telemetry.rs).
//!   5. Event-log replay records a duration sample on success and a
//!      failure count on a malformed log, without disturbing the returned
//!      `Result` value itself.
//!
//! ## Test isolation
//!
//! `metrics` 0.21 has only a single, process-global, install-once
//! recorder (no thread-local override API in this version). This file is
//! deliberately ONE `#[test]` function: cargo gives every `tests/*.rs`
//! file its own process, and cargo runs the `#[test]` functions *within*
//! one process concurrently by default — so a second function in this
//! file asserting the same global counters would race this one. Putting
//! every scenario inside one function, asserting *deltas* across
//! sequential steps, gets real isolation without a new recorder-scoping
//! dependency or `--test-threads=1`.

use metrics_exporter_prometheus::PrometheusBuilder;
use tempfile::tempdir;
use valori_kernel::event::KernelEvent;
use valori_kernel::state::kernel::KernelState;
use valori_kernel::types::id::RecordId;
use valori_kernel::types::vector::FxpVector;
use valori_storage::events::event_commit::EventCommitter;
use valori_storage::events::event_journal::EventJournal;
use valori_storage::events::event_log::EventLogWriter;
use valori_storage::events::event_replay::recover_from_event_log;

fn insert_event(id: u32) -> KernelEvent {
    KernelEvent::InsertRecord {
        id: RecordId(id),
        vector: FxpVector::new_zeros(16),
        metadata: None,
        tag: 0,
    }
}

/// Pulls a counter's current value out of rendered Prometheus text.
/// Returns 0.0 if the metric has never been recorded (not present at all),
/// matching how an operator would read a freshly-registered-but-untouched
/// counter.
fn counter_value(text: &str, name: &str) -> f64 {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(name) {
            // Accept both `name <value>` and `name{labels} <value>`.
            if rest.starts_with(' ') || rest.starts_with('{') {
                if let Some(v) = line.rsplit(' ').next() {
                    if let Ok(parsed) = v.parse::<f64>() {
                        return parsed;
                    }
                }
            }
        }
    }
    0.0
}

fn histogram_sample_count(text: &str, name: &str) -> f64 {
    counter_value(text, &format!("{name}_count"))
}

/// Duplicated from `valori_node::telemetry::DURATION_BUCKETS` — `valori-storage`
/// cannot depend on `valori-node` (wrong dependency direction), so this test
/// installs the same bucket config `valori-node`'s real `init_telemetry()`
/// applies, to prove these histograms render as real Prometheus histograms
/// (bucketed, `histogram_quantile()`-compatible) once a consumer configures
/// buckets — not the summary-only default `metrics-exporter-prometheus` 0.12
/// falls back to otherwise. Keep in sync with the `valori-node` constant.
const DURATION_BUCKETS: &[f64] = &[
    0.0001, 0.0005, 0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
    60.0,
];

#[test]
fn wal_commit_fsync_and_replay_metrics_report_real_values() {
    let recorder = PrometheusBuilder::new()
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Suffix("_duration_seconds".to_string()),
            DURATION_BUCKETS,
        )
        .unwrap()
        .build_recorder();
    let handle = recorder.handle();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    let dir = tempdir().unwrap();
    let log_path = dir.path().join("events.log");

    // ── Scenario 1: default cadence (flush_every = 1) ──────────────────────
    // One commit must be exactly one logical event and exactly one fsync.
    {
        let event_log = EventLogWriter::open(&log_path, Some(16)).unwrap();
        let journal = EventJournal::new();
        let mut committer = EventCommitter::new(event_log, journal, KernelState::new());

        let committed_before = counter_value(&handle.render(), "valori_events_committed_total");
        let fsync_before = counter_value(&handle.render(), "valori_wal_fsync_total");
        let duration_samples_before =
            histogram_sample_count(&handle.render(), "valori_event_commit_duration_seconds");

        committer.commit_event(insert_event(0)).unwrap();

        let text = handle.render();
        assert_eq!(
            counter_value(&text, "valori_events_committed_total") - committed_before,
            1.0,
            "one commit must add exactly one to the logical events-committed counter"
        );
        assert_eq!(
            counter_value(&text, "valori_wal_fsync_total") - fsync_before,
            1.0,
            "a default-cadence (flush_every=1) commit must be exactly one physical fsync"
        );
        assert_eq!(
            histogram_sample_count(&text, "valori_event_commit_duration_seconds")
                - duration_samples_before,
            1.0,
            "commit_event_ns must record exactly one commit-duration sample per call"
        );
        assert_eq!(counter_value(&text, "valori_wal_fsync_failures_total"), 0.0);
        assert_eq!(counter_value(&text, "valori_wal_write_failures_total"), 0.0);

        // Real rendered output: with buckets configured this must be a true
        // Prometheus histogram (`_bucket{le=...}` series + `_sum`/`_count`),
        // not the library's summary-only default (`quantile="0"/"1"`) —
        // `histogram_quantile()` in PromQL requires the `_bucket` form.
        assert!(
            text.contains("# TYPE valori_event_commit_duration_seconds histogram"),
            "with DURATION_BUCKETS configured, the duration metric must render as a \
             histogram (bucketed), not a summary: {text}"
        );
        assert!(
            text.contains(r#"valori_event_commit_duration_seconds_bucket{le="+Inf"}"#),
            "a histogram-typed metric must always include the +Inf bucket"
        );
        assert!(
            text.contains("valori_event_commit_duration_seconds_sum"),
            "histogram output must include a _sum series"
        );
    }

    // ── Scenario 2: explicit batching opt-in (flush_every = 4) ─────────────
    // 3 single-event commits below the threshold must add 3 to the logical
    // counter but ZERO to the physical fsync counter (still buffered); the
    // eventual explicit flush must add exactly ONE fsync for all 3 — never 3.
    {
        let log_path_2 = dir.path().join("events2.log");
        let event_log = EventLogWriter::open(&log_path_2, Some(16)).unwrap();
        let journal = EventJournal::new();
        let mut committer =
            EventCommitter::new(event_log, journal, KernelState::new()).with_flush_every(4);

        let committed_before = counter_value(&handle.render(), "valori_events_committed_total");
        let fsync_before = counter_value(&handle.render(), "valori_wal_fsync_total");

        for i in 0..3u32 {
            committer.commit_event(insert_event(i)).unwrap();
        }
        let mid = handle.render();
        assert_eq!(
            counter_value(&mid, "valori_events_committed_total") - committed_before,
            3.0,
            "3 buffered commits must still add 3 to the logical counter"
        );
        assert_eq!(
            counter_value(&mid, "valori_wal_fsync_total") - fsync_before,
            0.0,
            "3 commits under an explicit flush_every=4 threshold must trigger ZERO fsyncs yet"
        );

        committer.flush_pending().unwrap();
        let after = handle.render();
        assert_eq!(
            counter_value(&after, "valori_wal_fsync_total") - fsync_before,
            1.0,
            "flushing 3 buffered events must be exactly ONE physical fsync, not 3 \
             (this is the 'N committed events must not report N fsyncs' requirement)"
        );
    }

    // ── Scenario 3: commit_batch_ns always fsyncs immediately, once ────────
    {
        let log_path_3 = dir.path().join("events3.log");
        let event_log = EventLogWriter::open(&log_path_3, Some(16)).unwrap();
        let journal = EventJournal::new();
        let mut committer = EventCommitter::new(event_log, journal, KernelState::new());

        let committed_before = counter_value(&handle.render(), "valori_events_committed_total");
        let fsync_before = counter_value(&handle.render(), "valori_wal_fsync_total");

        let events: Vec<_> = (0..5u32).map(insert_event).collect();
        committer.commit_batch(events).unwrap();

        let text = handle.render();
        assert_eq!(
            counter_value(&text, "valori_events_committed_total") - committed_before,
            5.0,
            "a 5-event batch must add 5 to the logical counter"
        );
        assert_eq!(
            counter_value(&text, "valori_wal_fsync_total") - fsync_before,
            1.0,
            "a 5-event batch must be exactly ONE physical fsync, not 5"
        );
    }

    // ── Scenario 4: event-log replay — success records a duration sample ───
    {
        let replay_before =
            histogram_sample_count(&handle.render(), "valori_replay_duration_seconds");
        let failures_before = counter_value(&handle.render(), "valori_replay_failures_total");

        let (_state, _journal, count) = recover_from_event_log(&log_path).unwrap();
        assert_eq!(count, 1, "scenario 1 wrote exactly one event to this log");

        let text = handle.render();
        assert_eq!(
            histogram_sample_count(&text, "valori_replay_duration_seconds") - replay_before,
            1.0,
            "a successful recover_from_event_log must record one duration sample"
        );
        assert_eq!(
            counter_value(&text, "valori_replay_failures_total") - failures_before,
            0.0,
            "a successful replay must not increment the failure counter"
        );
    }

    // ── Scenario 5: event-log replay — a malformed log counts as a failure ─
    {
        let bad_path = dir.path().join("corrupt.log");
        // Shorter than even the legacy v2 header (16 bytes) — guaranteed to
        // fail header parsing, same technique as
        // `wal_validation.rs::event_log_shorter_than_header_is_rejected`.
        std::fs::write(&bad_path, [0u8; 10]).unwrap();

        let failures_before = counter_value(&handle.render(), "valori_replay_failures_total");
        let replay_samples_before =
            histogram_sample_count(&handle.render(), "valori_replay_duration_seconds");

        let result = recover_from_event_log(&bad_path);
        assert!(result.is_err(), "a truncated header must fail replay");

        let text = handle.render();
        assert_eq!(
            counter_value(&text, "valori_replay_failures_total") - failures_before,
            1.0,
            "a failed replay must increment the failure counter exactly once"
        );
        assert_eq!(
            histogram_sample_count(&text, "valori_replay_duration_seconds") - replay_samples_before,
            0.0,
            "a failed replay must not record a success-duration sample"
        );
    }
}
