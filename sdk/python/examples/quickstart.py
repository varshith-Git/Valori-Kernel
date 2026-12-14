#!/usr/bin/env python3
# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""End-to-end tour of the sync ergonomic layer against a live node.

    cargo build -p valori-node --release
    VALORI_DIM=8 ./target/release/valori-node &
    python3 examples/quickstart.py

Every call here is a handwritten wrapper — nothing reaches for ``client.raw``.
See ``async_quickstart.py`` for the identical tour over ``AsyncValoriClient``.
"""

from __future__ import annotations

import os
import uuid

from valori import NotFoundError, ValoriClient

DIM = int(os.environ.get("VALORI_TEST_DIM", "8"))
COLLECTION = "quickstart-demo"


def vec(seed: int) -> list:
    """A deterministic unit-ish vector, so runs are reproducible."""
    return [((seed + i) % 10) / 10 for i in range(DIM)]


def main() -> None:
    client = ValoriClient(
        endpoint=os.environ.get("VALORI_ENDPOINT", "http://127.0.0.1:3000"),
        api_key=os.environ.get("VALORI_API_KEY"),
    )

    health = client.health()
    print(f"node: {health.status} · mode={health.mode} · version={health.version}")
    print(f"client: {client}")  # the API key renders as ***

    # ── collections ───────────────────────────────────────────────────────────
    # dimension + metric are always required; nothing is created implicitly.
    try:
        client.collections.delete(COLLECTION)
    except NotFoundError:
        pass

    docs = client.collections.create(COLLECTION, dimension=DIM, metric="squared_l2")
    print(f"created collection {docs.name}")

    # ── records ───────────────────────────────────────────────────────────────
    # request_id makes the write dedupable on the node and retryable in the SDK.
    inserted = docs.records.insert(
        vec(1),
        text="Section 3.1 Training — AdamW optimizer, lr 3e-4",
        metadata={"author": "Alice", "year": 2024},
        request_id=str(uuid.uuid4()),
    )
    print(f"inserted record #{inserted.id} (deduplicated={inserted.deduplicated})")

    docs.records.insert_batch(
        [vec(2), vec(3)],
        texts=["Section 3.2 Data — 1.4T tokens", "Section 4 Eval — MMLU 71.2"],
    )

    # ── search, with metadata filtering ─────────────────────────────────────────
    hits = docs.search(vec(1), 3, query_text="what optimizer is used?")
    print(f"search returned {len(hits.results or [])} hit(s)")

    filtered = docs.search(vec(1), 3, metadata_filter={"author": "Alice"})
    print(f"metadata-filtered search returned {len(filtered.results or [])} hit(s)")

    # ── graph ─────────────────────────────────────────────────────────────────
    doc_node = docs.graph.create_node(1, record_id=inserted.id)
    chunk_node = docs.graph.create_node(2, record_id=inserted.id)
    docs.graph.create_edge(doc_node.node_id, chunk_node.node_id, 1)

    nodes = docs.graph.list_nodes(limit=50)
    for node in nodes.nodes or []:
        print(f"  graph node {node.node_id} (kind={node.kind})")

    sub = docs.graph.subgraph(doc_node.node_id, depth=2)
    print(f"subgraph: {len(sub.nodes or [])} nodes, {len(sub.edges or [])} edges")

    # ── memory ────────────────────────────────────────────────────────────────
    memory = docs.memory.upsert(vec(1), metadata={"role": "note"})
    print(f"memory upserted: {memory.memory_id}")
    recalled = docs.memory.search(vec(1), 3)
    print(f"memory search returned {len(recalled.results or [])} hit(s)")

    # ── graphrag ──────────────────────────────────────────────────────────────
    rag = docs.graphrag(vec(1), k=3, depth=2)
    print(f"graphrag: {len(rag.hits or [])} hit(s)")

    # ── proof ─────────────────────────────────────────────────────────────────
    proof = client.proof.state()
    print(f"state hash: {proof.final_state_hash}")

    # ── snapshot ──────────────────────────────────────────────────────────────
    # A relative filename is written inside the node's own configured data
    # directory (VALORI_SNAPSHOT_PATH / VALORI_EVENT_LOG_PATH's directory);
    # omit `path` entirely to use the node's own configured default instead.
    snap = client.snapshots.save(path="quickstart.snapshot")
    print(f"snapshot saved: {snap}")

    client.collections.delete(COLLECTION)
    print("done")
    client.close()


if __name__ == "__main__":
    main()
