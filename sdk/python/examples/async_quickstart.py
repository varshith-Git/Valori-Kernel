#!/usr/bin/env python3
# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""The same tour as ``quickstart.py``, over ``AsyncValoriClient``.

    cargo build -p valori-node --release
    VALORI_DIM=8 ./target/release/valori-node &
    python3 examples/async_quickstart.py

Demonstrates the async context manager (``async with``), which guarantees
``aclose()`` runs even if an operation raises.
"""

from __future__ import annotations

import asyncio
import os
import uuid

from valori import AsyncValoriClient, NotFoundError

DIM = int(os.environ.get("VALORI_TEST_DIM", "8"))
COLLECTION = "async-quickstart-demo"


def vec(seed: int) -> list:
    return [((seed + i) % 10) / 10 for i in range(DIM)]


async def main() -> None:
    async with AsyncValoriClient(
        endpoint=os.environ.get("VALORI_ENDPOINT", "http://127.0.0.1:3000"),
        api_key=os.environ.get("VALORI_API_KEY"),
    ) as client:
        health = await client.health()
        print(f"node: {health.status} · mode={health.mode} · version={health.version}")
        print(f"client: {client}")  # the API key renders as ***

        try:
            await client.collections.delete(COLLECTION)
        except NotFoundError:
            pass

        docs = await client.collections.create(COLLECTION, dimension=DIM, metric="squared_l2")
        print(f"created collection {docs.name}")

        inserted = await docs.records.insert(
            vec(1),
            text="Section 3.1 Training — AdamW optimizer, lr 3e-4",
            metadata={"author": "Alice", "year": 2024},
            request_id=str(uuid.uuid4()),
        )
        print(f"inserted record #{inserted.id} (deduplicated={inserted.deduplicated})")

        # Concurrent batch inserts, the thing an async client is actually for —
        # both requests are in flight on the same event loop at once.
        await asyncio.gather(
            docs.records.insert(vec(2), text="Section 3.2 Data — 1.4T tokens"),
            docs.records.insert(vec(3), text="Section 4 Eval — MMLU 71.2"),
        )

        hits = await docs.search(vec(1), 3, query_text="what optimizer is used?")
        print(f"search returned {len(hits.results or [])} hit(s)")

        doc_node = await docs.graph.create_node(1, record_id=inserted.id)
        chunk_node = await docs.graph.create_node(2, record_id=inserted.id)
        await docs.graph.create_edge(doc_node.node_id, chunk_node.node_id, 1)

        sub = await docs.graph.subgraph(doc_node.node_id, depth=2)
        print(f"subgraph: {len(sub.nodes or [])} nodes, {len(sub.edges or [])} edges")

        memory = await docs.memory.upsert(vec(1), metadata={"role": "note"})
        print(f"memory upserted: {memory.memory_id}")

        rag = await docs.graphrag(vec(1), k=3, depth=2)
        print(f"graphrag: {len(rag.hits or [])} hit(s)")

        proof = await client.proof.state()
        print(f"state hash: {proof.final_state_hash}")

        await client.collections.delete(COLLECTION)
        print("done")


if __name__ == "__main__":
    asyncio.run(main())
