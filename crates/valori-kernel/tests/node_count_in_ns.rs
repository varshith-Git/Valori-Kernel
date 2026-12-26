// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Phase 3 (stats API) — `KernelState::node_count_in_ns` is a NEW, O(N_ns)
//! accessor (walks the maintained `namespace_node_heads` intrusive linked
//! list), added alongside the pre-existing, O(N_total_nodes)
//! `iter_nodes_in_ns`. This test proves the new fast path agrees with the
//! slow, already-trusted one across multiple namespaces and after
//! deletions — not just that it compiles.

use valori_kernel::event::KernelEvent;
use valori_kernel::state::kernel::KernelState;
use valori_kernel::types::enums::NodeKind;
use valori_kernel::types::id::NodeId;

#[test]
fn node_count_in_ns_agrees_with_the_slow_filtered_iterator() {
    let mut state = KernelState::new();

    // Namespace 0: 3 nodes, then delete the middle one.
    for i in 0..3u32 {
        state
            .apply_event_ns(
                &KernelEvent::CreateNode {
                    id: NodeId(i),
                    kind: NodeKind::Record,
                    record: None,
                },
                0,
            )
            .unwrap();
    }
    // Namespace 1: 2 nodes (ids continue from the SAME global counter —
    // next_node_id is process-wide, not per-namespace).
    for i in 3..5u32 {
        state
            .apply_event_ns(
                &KernelEvent::CreateNode {
                    id: NodeId(i),
                    kind: NodeKind::Record,
                    record: None,
                },
                1,
            )
            .unwrap();
    }

    assert_eq!(state.node_count_in_ns(0), 3);
    assert_eq!(state.node_count_in_ns(1), 2);
    assert_eq!(
        state.node_count_in_ns(2),
        0,
        "an empty namespace must report 0, not error"
    );
    assert_eq!(
        state.node_count_in_ns(0),
        state.iter_nodes_in_ns(0).count(),
        "the new O(N_ns) count must agree with the pre-existing O(N_total) iterator"
    );
    assert_eq!(state.node_count_in_ns(1), state.iter_nodes_in_ns(1).count());

    // Delete the middle node of namespace 0 and recheck.
    state
        .apply_event_ns(&KernelEvent::DeleteNode { id: NodeId(1) }, 0)
        .unwrap();
    assert_eq!(state.node_count_in_ns(0), 2);
    assert_eq!(
        state.node_count_in_ns(0),
        state.iter_nodes_in_ns(0).count(),
        "after a deletion, the fast count must still agree with the slow iterator"
    );

    // Out-of-range namespace id must not panic.
    assert_eq!(state.node_count_in_ns(u16::MAX), 0);
}
