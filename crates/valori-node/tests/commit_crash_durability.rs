// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! WP1.1 regression guard: a `EventCommitter::commit_event_ns` call that
//! returns `Ok(Committed)` must be durable on disk even if the process is
//! killed (`abort()`, equivalent to `kill -9`) immediately afterward — no
//! graceful shutdown, no `Drop`, no explicit `flush_pending()`/`flush_log()`.
//!
//! This is the real-process-level sibling of
//! `valori-storage::events::event_commit::tests::single_commit_is_durable_before_returning`:
//! that test proves the buffer is empty after `commit_event_ns` returns;
//! this test proves the same thing survives an actual abrupt process death,
//! the same way `crash_durability.rs` already does for the lower-level
//! `EventLogWriter::append()` path. Before the WP1 fix (default
//! `flush_every` = 64), this exact scenario with `N_EVENTS` well under that
//! threshold would have lost every event: the child would die with all of
//! them still sitting in `EventCommitter::write_buf`, never fsynced.

use std::process::Command;

use valori_kernel::event::KernelEvent;
use valori_kernel::state::kernel::KernelState;
use valori_kernel::types::id::RecordId;
use valori_kernel::types::vector::FxpVector;
use valori_node::events::event_commit::EventCommitter;
use valori_node::events::event_journal::EventJournal;
use valori_node::events::event_log::EventLogWriter;
use valori_node::events::event_replay::recover_from_event_log;

const CHILD_LOG_ENV: &str = "COMMIT_CRASH_DURABILITY_CHILD_LOG";
// Deliberately well under the old DEFAULT_WRITE_BUFFER_SIZE (64) — a
// low-volume workload that would never have crossed the old batch
// threshold, matching WP1's "low-volume workload below the historical
// batch threshold" required test.
const N_EVENTS: u32 = 10;
const DIM: usize = 16;

/// Child half of the crash test. Commits N_EVENTS through the default
/// (synchronous) `EventCommitter` and dies without unwinding or running
/// destructors — `Drop::drop`'s own `flush_pending()` never gets a chance
/// to run, so any durability here comes only from `commit_event_ns` itself.
#[test]
fn commit_crash_child_commits_then_dies() {
    let Ok(path) = std::env::var(CHILD_LOG_ENV) else {
        return;
    };

    let event_log = EventLogWriter::open(&path, Some(DIM as u32)).unwrap();
    let journal = EventJournal::new();
    let live_state = KernelState::new();
    // Uses the default `EventCommitter::new` config — no `with_flush_every`
    // override — so this exercises exactly the safe synchronous default
    // (see `single_commit_is_durable_before_returning` in
    // `valori-storage::events::event_commit` for the in-process assertion
    // that the default really is 1).
    let mut committer = EventCommitter::new(event_log, journal, live_state);

    for i in 0..N_EVENTS {
        let event = KernelEvent::InsertRecord {
            id: RecordId(i),
            vector: FxpVector::new_zeros(DIM),
            metadata: None,
            tag: 0,
        };
        committer.commit_event(event).unwrap();
    }

    std::process::abort();
}

#[test]
fn committed_events_survive_abrupt_death_without_explicit_flush() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.log");

    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "commit_crash_child_commits_then_dies",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD_LOG_ENV, &path)
        .status()
        .unwrap();
    assert!(
        !status.success(),
        "child process must die via abort, not exit cleanly"
    );

    let (state, _journal, count) = recover_from_event_log(&path).unwrap();
    assert_eq!(
        count, N_EVENTS as u64,
        "every event acknowledged by commit_event_ns must be on disk after a crash, \
         even with no explicit flush and well under the old 64-event batch threshold"
    );
    for i in 0..N_EVENTS {
        assert!(state.get_record(RecordId(i)).is_some());
    }
}
