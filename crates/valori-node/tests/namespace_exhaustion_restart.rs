// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 2 WP2.11.B — namespace lifetime exhaustion investigation.
//!
//! Question: does the 1024-collection limit
//! (`valori_kernel::types::id::MAX_NAMESPACES` /
//! `valori_metadata::collection::MAX_COLLECTIONS`) represent (a) the
//! maximum number of CONCURRENTLY ACTIVE collections, (b) the maximum
//! number of collections EVER CREATED in a project's lifetime (dropped ones
//! included), or (c) some other constraint?
//!
//! Phase 1.5 already established, from reading `CollectionRegistry::create`/
//! `drop` directly, that it's (b): `next_id` only increments and is never
//! reused on drop. This test adds what Phase 1.5 did NOT verify: whether
//! that non-reuse survives a process restart — i.e. whether it's an
//! in-memory-only property that a crash could silently reset (which would
//! actually make it (a), not (b), in practice), or whether it's durable.
//!
//! Answer, demonstrated below: durable. `Engine::try_recover()`'s
//! event-log-first path calls `rebuild_namespaces_from_journal`, which
//! replays every `AutoCreateNamespace`/`DropNamespace` event and advances
//! `next_id` past every id it has ever seen — including dropped ones, and
//! including legacy pre-fix entries with an empty name (see that function's
//! own doc comment in `valori-engine/src/engine.rs`, landed in this
//! repository's `fix/namespace-registry-restore-next-id` branch,
//! `ffc4e81`). This test is the first one in the workspace to exercise that
//! path specifically for the namespace-id-never-reused property across a
//! real recover-from-event-log cycle (not just an in-process create/drop).

use valori_engine::engine::Engine;
use valori_node::config::NodeConfig;
use valori_node::EngineFromNodeConfig;

#[test]
fn namespace_ids_are_never_reused_across_a_process_restart() {
    let dir = tempfile::tempdir().unwrap();
    let log_path = dir.path().join("events.log");

    let mut cfg = NodeConfig::default();
    cfg.event_log_path = Some(log_path.clone());

    // ── "Process 1": create three collections, drop the middle one ────────
    let (id_a, id_c) = {
        let mut engine = Engine::new(&cfg);
        let id_a = engine
            .create_collection_with_config(
                "a",
                4,
                valori_domain::Metric::SquaredL2,
                valori_domain::IndexKind::Brute,
            )
            .unwrap();
        let id_b = engine
            .create_collection_with_config(
                "b",
                4,
                valori_domain::Metric::SquaredL2,
                valori_domain::IndexKind::Brute,
            )
            .unwrap();
        let id_c = engine
            .create_collection_with_config(
                "c",
                4,
                valori_domain::Metric::SquaredL2,
                valori_domain::IndexKind::Brute,
            )
            .unwrap();
        assert_eq!(
            [id_a, id_b, id_c],
            [1, 2, 3],
            "ids allocate in creation order starting at 1"
        );

        engine.drop_collection("b").unwrap();
        assert_eq!(
            engine.list_collections().len(),
            2,
            "dropping 'b' removes it from the live registry"
        );
        (id_a, id_c)
    }; // engine (and its EventCommitter/EventLogWriter) dropped here — the
       // synchronous default flush cadence means everything above is
       // already fsynced to log_path by this point.

    // ── "Process 2": a fresh Engine, recovered from the same event log ────
    let mut engine2 = Engine::new(&cfg);
    let mode = engine2.try_recover();
    assert!(
        matches!(mode, valori_engine::engine::RecoveryMode::EventLog(_)),
        "recovery must use the event-log path (the one that rebuilds namespaces from the \
         journal), not fall through to a fresh/empty start: got {mode:?}"
    );

    let recovered = engine2.list_collections();
    assert_eq!(
        recovered.len(),
        2,
        "exactly 'a' and 'c' must survive recovery — 'b' stays dropped: {recovered:?}"
    );
    assert!(recovered
        .iter()
        .any(|(name, id)| name == "a" && *id == id_a));
    assert!(recovered
        .iter()
        .any(|(name, id)| name == "c" && *id == id_c));

    // ── The actual question: does the id counter continue past 'b', or
    // does recovery reset it and let a new collection reclaim id 2? ───────
    let id_d = engine2
        .create_collection_with_config(
            "d",
            4,
            valori_domain::Metric::SquaredL2,
            valori_domain::IndexKind::Brute,
        )
        .unwrap();
    assert_eq!(
        id_d, 4,
        "a collection created AFTER a restart must get the NEXT id (4), never the dropped \
         id 2 'b' used — this is the durable, cross-restart form of 'ids are never reused': \
         it is a lifetime-allocation counter, not just an in-memory one that a crash could \
         silently reset"
    );
}
