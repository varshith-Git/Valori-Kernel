# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""WP4 §5/§9 — AsyncValoriClient parity and smoke tests.

Two kinds of test:

1. Structural parity — every public method the sync client exposes has an
   identically-named counterpart on the async client (and vice versa), so a
   future addition to one side can't silently land only on the other. This is
   a mechanical check, not a behavioral one; it would not have caught the
   original gap (async methods simply didn't exist), but it's exactly the
   regression guard WP4 asked for to keep it from reopening.
2. Smoke tests — a representative operation per resource actually round-trips
   through the real wrapper code (body construction, generated endpoint call,
   response parsing) over `httpx.MockTransport`, proving the async path isn't
   just structurally present but functionally wired to `Transport.acall`.
"""

from __future__ import annotations

import inspect
import os
import uuid

import httpx
import pytest

import valori
from valori import resources as R

from .conftest import COLLECTIONS_OK, HEALTH_OK, INSERT_OK, SEARCH_OK, make_async_client

_INTEGRATION_ENDPOINT = os.environ.get("VALORI_TEST_ENDPOINT")
_INTEGRATION_DIM = int(os.environ.get("VALORI_TEST_DIM", "8"))

# ── structural parity ────────────────────────────────────────────────────────

#: (sync class, async class) pairs whose *public* method sets must match.
#: `__init__`/`__repr__`/`__str__`/`collection` (a plain property) and the
#: `_private` helpers are not operations and are excluded by `_public_methods`.
_PAIRS = [
    (R.Collections, R.AsyncCollections),
    (R.Collection, R.AsyncCollection),
    (R.Records, R.AsyncRecords),
    (R.Graph, R.AsyncGraph),
    (R.Memory, R.AsyncMemory),
    (R.CollectionIndex, R.AsyncCollectionIndex),
    (R.IndexConfig, R.AsyncIndexConfig),
    (R.Operations, R.AsyncOperations),
    (R.Operation, R.AsyncOperation),
    (R.Meta, R.AsyncMeta),
    (R.Ingest, R.AsyncIngest),
    (R.Tree, R.AsyncTree),
    (R.Community, R.AsyncCommunity),
    (R.Proof, R.AsyncProof),
    (R.Snapshots, R.AsyncSnapshots),
    (R.Storage, R.AsyncStorage),
    (R.Cluster, R.AsyncCluster),
    (R.Crypto, R.AsyncCrypto),
]

#: Known, Python-forced exceptions to strict parity, with why.
#: `__contains__` cannot be a coroutine function, so AsyncCollections exposes
#: an explicit `contains()` coroutine instead — not a missing operation, a
#: different spelling of the same one `in` can't express for an async call.
_KNOWN_ASYMMETRY = {
    (R.Collections, R.AsyncCollections): {"sync_only": {"__contains__"}, "async_only": {"contains"}},
}


def _public_methods(cls: type) -> set:
    return {
        name
        for name, member in vars(cls).items()
        if not name.startswith("_") and (inspect.isfunction(member) or isinstance(member, property))
    }


@pytest.mark.parametrize("sync_cls,async_cls", _PAIRS, ids=lambda c: c.__name__)
def test_sync_and_async_resource_expose_the_same_methods(sync_cls, async_cls):
    sync_methods = _public_methods(sync_cls)
    async_methods = _public_methods(async_cls)
    asymmetry = _KNOWN_ASYMMETRY.get((sync_cls, async_cls), {"sync_only": set(), "async_only": set()})

    missing_from_async = sync_methods - async_methods - asymmetry["sync_only"]
    missing_from_sync = async_methods - sync_methods - asymmetry["async_only"]
    assert not missing_from_async, (
        f"{sync_cls.__name__} has methods {sorted(missing_from_async)} with no "
        f"counterpart on {async_cls.__name__}"
    )
    assert not missing_from_sync, (
        f"{async_cls.__name__} has methods {sorted(missing_from_sync)} with no "
        f"counterpart on {sync_cls.__name__}"
    )


def test_every_async_resource_method_is_a_coroutine_function():
    for _, async_cls in _PAIRS:
        for name in _public_methods(async_cls):
            member = vars(async_cls).get(name)
            if isinstance(member, property):
                continue
            assert inspect.iscoroutinefunction(member), (
                f"{async_cls.__name__}.{name} is not async def"
            )


def test_every_sync_resource_method_is_not_a_coroutine_function():
    # The inverse check: nothing on the sync side accidentally became async.
    for sync_cls, _ in _PAIRS:
        for name in _public_methods(sync_cls):
            member = vars(sync_cls).get(name)
            if isinstance(member, property):
                continue
            assert not inspect.iscoroutinefunction(member), (
                f"{sync_cls.__name__}.{name} is unexpectedly async def"
            )


def test_async_client_top_level_shortcuts_match_sync_client():
    # `close`/`aclose` are lifecycle methods, not contract operations, and the
    # two clients' lifecycles differ on purpose: the sync client offers both
    # (it may be mixed with async usage of its own Transport), the async
    # client offers only `aclose` (there is nothing for a sync `close` to mean
    # on a client that never opened a sync httpx.Client).
    sync_shortcuts = _public_methods(valori.ValoriClient) - {"close", "aclose"}
    async_shortcuts = _public_methods(valori.AsyncValoriClient) - {"aclose"}
    assert sync_shortcuts == async_shortcuts


# ── smoke tests: the async path actually round-trips ─────────────────────────


@pytest.mark.asyncio
async def test_async_health():
    from .conftest import json_response

    client = make_async_client(json_response(HEALTH_OK))
    result = await client.health()
    assert result.status == "ok"
    assert client._recorder.last.method == "GET"
    assert client._recorder.last.url.path == "/health"
    await client.aclose()


@pytest.mark.asyncio
async def test_async_create_collection_and_insert_and_search():
    from .conftest import json_response

    client = make_async_client(json_response({"created": True, "id": 0, "name": "docs"}))
    await client.collections.create("docs", dimension=4, metric="squared_l2")
    assert client._recorder.last.url.path == "/v1/namespaces"
    assert client._recorder.body["dimension"] == 4

    client2 = make_async_client(json_response(INSERT_OK))
    docs2 = client2.collection("docs")
    inserted = await docs2.records.insert([0.1, 0.2, 0.3, 0.4], request_id="ins-1")
    assert inserted.id == 7
    assert client2._recorder.body["request_id"] == "ins-1"

    client3 = make_async_client(json_response(SEARCH_OK))
    docs3 = client3.collection("docs")
    results = await docs3.search([0.1, 0.2, 0.3, 0.4], k=5)
    assert results.results == []
    assert client3._recorder.body["collection"] == "docs"

    await client.aclose()
    await client2.aclose()
    await client3.aclose()


@pytest.mark.asyncio
async def test_async_graph_and_memory_smoke():
    from .conftest import json_response

    node_resp = {"node_id": 1}
    client = make_async_client(json_response(node_resp))
    docs = client.collection("docs")
    node = await docs.graph.create_node(1)
    assert node.node_id == 1
    assert client._recorder.last.url.path == "/v1/graph/node"

    memory_resp = {
        "memory_id": "rec:1", "record_id": 1, "document_node_id": 1,
        "chunk_node_id": 1, "log_index": 0,
    }
    client2 = make_async_client(json_response(memory_resp))
    docs2 = client2.collection("docs")
    mem = await docs2.memory.upsert([0.1, 0.2, 0.3, 0.4])
    assert mem.memory_id == "rec:1"

    await client.aclose()
    await client2.aclose()


@pytest.mark.asyncio
async def test_async_context_manager_closes():
    async with valori.AsyncValoriClient(
        "http://node.test",
        api_key="k",
        async_transport=httpx.MockTransport(lambda r: httpx.Response(200, json=HEALTH_OK)),
    ) as client:
        result = await client.health()
        assert result.status == "ok"
    # No assertion on internal state post-close beyond "did not raise" —
    # aclose() is best-effort cleanup, not a contract about future calls.


@pytest.mark.asyncio
async def test_async_collections_contains_and_get():
    from .conftest import json_response

    client = make_async_client(json_response(COLLECTIONS_OK))
    assert await client.collections.contains("docs") is True
    assert await client.collections.contains("ghost") is False

    client2 = make_async_client(json_response(COLLECTIONS_OK))
    handle = await client2.collections.get("docs")
    assert handle.name == "docs"

    await client.aclose()
    await client2.aclose()


@pytest.mark.asyncio
async def test_async_error_mapping_matches_sync():
    from valori.errors import CollectionNotFoundError

    def not_found(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(404, json={"error": "nope", "code": "collection_not_found"})

    client = make_async_client(not_found)
    with pytest.raises(CollectionNotFoundError):
        await client.collections.search_multi([0.1], 1, ["ghost"])
    await client.aclose()


# ── real-node integration (WP4 §9: not only mocked HTTP) ─────────────────────
# Same convention as test_integration.py: skipped unless VALORI_TEST_ENDPOINT
# points at a running node. `pytest sdk/python/tests -m integration` runs both
# the sync suite there and this one together.


@pytest.mark.integration
@pytest.mark.skipif(not _INTEGRATION_ENDPOINT, reason="VALORI_TEST_ENDPOINT is not set")
@pytest.mark.asyncio
async def test_async_client_against_a_real_node():
    async with valori.AsyncValoriClient(_INTEGRATION_ENDPOINT) as client:
        health = await client.health()
        assert health.status == "ok"

        name = f"sdk-async-it-{uuid.uuid4().hex[:8]}"
        docs = await client.collections.create(name, dimension=_INTEGRATION_DIM, metric="squared_l2")
        try:
            vector = [0.1] * _INTEGRATION_DIM
            rid = str(uuid.uuid4())
            inserted = await docs.records.insert(vector, request_id=rid)
            assert inserted.id >= 0

            # Retrying the identical request_id must dedup, not double-insert —
            # the same property the sync client guarantees.
            retried = await docs.records.insert(vector, request_id=rid)
            assert retried.id == inserted.id
            assert retried.deduplicated is True

            hits = await docs.search(vector, 3)
            assert len(hits.results) >= 1

            node = await docs.graph.create_node(1, record_id=inserted.id)
            assert node.node_id >= 0

            memory = await docs.memory.upsert(vector, metadata={"role": "it"})
            assert memory.record_id >= 0
        finally:
            await client.collections.delete(name)
