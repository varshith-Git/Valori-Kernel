// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 1.5 verification: proves — for real, not by citing an empty
//! `valori-kernel` diff — that Phase 1's metrics instrumentation does not
//! change any deterministic database output.
//!
//! Runs an identical workload twice in one process: once BEFORE any
//! `metrics` recorder is installed (the crate's global default is a no-op
//! recorder, so every `counter!`/`histogram!`/`gauge!` call Phase 1 added
//! is a true no-op — "instrumentation disabled"), then installs a real
//! `PrometheusBuilder` recorder and runs the identical workload again
//! ("instrumentation enabled" — every one of those calls now actually
//! records). `metrics` 0.21 allows exactly one recorder install per
//! process and has no way to uninstall/swap it, so "disabled run first,
//! install, enabled run second" is the only true on/off comparison
//! obtainable inside a single process; it needs no second test binary and
//! no hash hand-off between processes.
//!
//! What is compared between the two runs, and why each form was chosen:
//!   - `read_all_segments()`'s `Vec<(namespace_id, KernelEvent)>` — the
//!     logical WAL operation sequence, deliberately NOT the raw WAL bytes:
//!     each on-disk entry also carries `wall_time_secs` and a timestamp-
//!     derived chain hash (`valori_wire::chain_advance_v2`), which legitimately
//!     differ between any two real-time runs regardless of instrumentation.
//!     Comparing raw bytes would conflate that non-deterministic operational
//!     metadata with deterministic database state — exactly what this
//!     phase's brief says not to do. `KernelEvent` itself carries no
//!     timestamp by construction (see `event.rs`'s determinism guarantees).
//!   - `hash_state_blake3()` of the `KernelState` recovered independently by
//!     `recover_from_event_log()` from each run's own WAL — the project's
//!     own deterministic state fingerprint (`docs/architecture/invariants.md` I-09/I-10),
//!     computed via the one documented reconstruction path, snapshot+replay
//!     (I-11), not by reaching into `EventCommitter`'s private live state.
//!   - the raw snapshot-encoded bytes of that same recovered state —
//!     a second, independent, stronger check (byte-for-byte, not just a
//!     hash) covering records, graph nodes/edges and namespace state at
//!     once.
//!   - `search_l2_ns()` results, to directly cover "search results and
//!     ordering" as its own explicit comparison.
//!
//! This does not re-test kernel correctness — it tests only that every
//! `metrics::` call Phase 1/1.5 added is a pure, state-invisible side
//! effect. That is the actual risk surface here, because every edit landed
//! in `valori-storage` (`event_log.rs`, `event_commit.rs`, `event_replay.rs`),
//! never in `valori-kernel` — confirmed separately via `git diff --stat --
//! crates/valori-kernel`, which this test corroborates with a real run
//! rather than standing in for.

use metrics_exporter_prometheus::PrometheusBuilder;
use tempfile::tempdir;
use valori_kernel::event::KernelEvent;
use valori_kernel::index::SearchResult;
use valori_kernel::snapshot::blake3::hash_state_blake3;
use valori_kernel::snapshot::encode::encode_state;
use valori_kernel::state::kernel::KernelState;
use valori_kernel::types::enums::{EdgeKind, NodeKind};
use valori_kernel::types::id::{EdgeId, NodeId, RecordId};
use valori_kernel::types::scalar::FxpScalar;
use valori_kernel::types::vector::FxpVector;
use valori_storage::events::event_commit::EventCommitter;
use valori_storage::events::event_journal::EventJournal;
use valori_storage::events::event_log::EventLogWriter;
use valori_storage::events::event_replay::{read_all_segments, recover_from_event_log};

/// Deterministic, non-random, non-time-derived vector — every element is a
/// pure function of `seed`.
fn vector(seed: i32) -> FxpVector {
    let mut v = FxpVector::new_zeros(8);
    for (i, s) in v.as_mut_slice().iter_mut().enumerate() {
        *s = FxpScalar(seed.wrapping_mul(1000).wrapping_add(i as i32));
    }
    v
}

struct WorkloadOutcome {
    logical_events: Vec<(u16, KernelEvent)>,
    event_count: u64,
    recovered_hash: [u8; 32],
    recovered_snapshot_bytes: Vec<u8>,
    search_results: Vec<SearchResult>,
}

fn run_workload(log_path: &std::path::Path) -> WorkloadOutcome {
    let event_log = EventLogWriter::open(log_path, Some(16)).unwrap();
    let journal = EventJournal::new();
    let mut committer = EventCommitter::new(event_log, journal, KernelState::new());

    // Single-event vector insertion. Record/node/edge ids must exactly
    // match the kernel's own allocation counters (`next_id()`,
    // `next_node_id()`, `next_edge_id()` — all start at 0), not an
    // arbitrary id of the caller's choosing.
    committer
        .commit_event(KernelEvent::InsertRecord {
            id: RecordId(0),
            vector: vector(1),
            metadata: None,
            tag: 0,
        })
        .unwrap();
    committer
        .commit_event(KernelEvent::InsertRecord {
            id: RecordId(1),
            vector: vector(2),
            metadata: None,
            tag: 0,
        })
        .unwrap();

    // Batch vector insertion.
    let batch: Vec<KernelEvent> = (2..6u32)
        .map(|i| KernelEvent::InsertRecord {
            id: RecordId(i),
            vector: vector(i as i32),
            metadata: None,
            tag: 0,
        })
        .collect();
    committer.commit_batch(batch).unwrap();

    // Graph node + edge creation.
    committer
        .commit_event(KernelEvent::CreateNode {
            id: NodeId(0),
            kind: NodeKind::Record,
            record: Some(RecordId(0)),
        })
        .unwrap();
    committer
        .commit_event(KernelEvent::CreateNode {
            id: NodeId(1),
            kind: NodeKind::Record,
            record: Some(RecordId(1)),
        })
        .unwrap();
    committer
        .commit_event(KernelEvent::CreateEdge {
            id: EdgeId(0),
            from: NodeId(0),
            to: NodeId(1),
            kind: EdgeKind::Relation,
        })
        .unwrap();

    drop(committer); // release the WAL file handle before re-reading it

    // Recovered database state — the one documented reconstruction path
    // (docs/architecture/invariants.md I-11), independent of the committer's in-memory state.
    let (recovered, _journal, event_count) = recover_from_event_log(log_path).unwrap();

    let mut results = [SearchResult::default(); 3];
    let found = recovered.search_l2_ns(&vector(1), &mut results, 0);

    let mut snapshot_bytes = Vec::new();
    encode_state(&recovered, &mut snapshot_bytes).unwrap();

    WorkloadOutcome {
        logical_events: read_all_segments(log_path, None).unwrap(),
        event_count,
        recovered_hash: hash_state_blake3(&recovered),
        recovered_snapshot_bytes: snapshot_bytes,
        search_results: results[..found].to_vec(),
    }
}

#[test]
fn metrics_instrumentation_does_not_change_deterministic_output() {
    let dir = tempdir().unwrap();

    // Phase A — DISABLED: no recorder installed yet.
    let outcome_disabled = run_workload(&dir.path().join("disabled.log"));

    // Install a real recorder. From this point on every `metrics::` call
    // Phase 1/1.5 added actually records — this is the only point in the
    // process where instrumentation flips from off to on.
    let recorder = PrometheusBuilder::new().build_recorder();
    metrics::set_boxed_recorder(Box::new(recorder))
        .expect("this test is the only one in this binary that installs a recorder");

    // Phase B — ENABLED: identical workload, fresh state, identical inputs.
    let outcome_enabled = run_workload(&dir.path().join("enabled.log"));

    assert_eq!(
        outcome_disabled.event_count, outcome_enabled.event_count,
        "the same workload must commit the same number of events whether or not \
         instrumentation is active"
    );
    assert_eq!(
        outcome_disabled.logical_events, outcome_enabled.logical_events,
        "the logical WAL operation sequence (namespace_id + KernelEvent, with no \
         timestamp or chain-hash metadata) must be identical with instrumentation on vs off"
    );
    assert_eq!(
        outcome_disabled.recovered_hash, outcome_enabled.recovered_hash,
        "the BLAKE3 state hash of the independently-recovered KernelState must be \
         identical with instrumentation on vs off"
    );
    assert_eq!(
        outcome_disabled.recovered_snapshot_bytes, outcome_enabled.recovered_snapshot_bytes,
        "the raw snapshot-encoded bytes of the recovered KernelState must be byte-for-byte \
         identical with instrumentation on vs off"
    );
    assert_eq!(
        outcome_disabled.search_results, outcome_enabled.search_results,
        "vector search results and their ordering must be identical with instrumentation \
         on vs off"
    );
}
