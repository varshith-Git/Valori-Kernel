#!/usr/bin/env python3
# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""Mapping server and network failures to typed SDK exceptions.

    cargo build -p valori-node --release
    VALORI_DIM=8 ./target/release/valori-node &
    python3 examples/error_handling.py

Every exception here is a real one the SDK raises for the scenario shown —
nothing is simulated or hand-constructed.
"""

from __future__ import annotations

import os

from valori import (
    BadRequestError,
    CollectionAlreadyExistsError,
    CollectionNotFoundError,
    ConflictError,
    NotFoundError,
    ValoriClient,
    ValoriConnectionError,
    ValoriTimeoutError,
)

DIM = int(os.environ.get("VALORI_TEST_DIM", "8"))
COLLECTION = "error-handling-demo"


def main() -> None:
    client = ValoriClient(endpoint=os.environ.get("VALORI_ENDPOINT", "http://127.0.0.1:3000"))

    # ── 404 — resource not found ────────────────────────────────────────────
    try:
        client.collection("does-not-exist").records.get(999)
    except CollectionNotFoundError as exc:
        print(f"404 as expected: {exc.message!r} (code={exc.code!r})")

    # ── 400 — invalid request ───────────────────────────────────────────────
    # The server may answer with any of several specific 400 codes depending
    # on which check fails first (empty name, bad metric, zero dimension) —
    # catch the shared base class rather than guessing the exact one.
    try:
        client.collections.create("", dimension=0, metric="not-a-real-metric")
    except BadRequestError as exc:
        print(f"400 as expected: {exc.message!r} (code={exc.code!r})")

    # ── 409 — conflict (re-creating a collection with a different dimension) ──
    # DELETE /v1/namespaces/{name} answers with the generic `not_found` code,
    # not the more specific `collection_not_found` the enum also defines, so
    # `CollectionNotFoundError` alone would not match here — same gotcha the
    # TypeScript quickstart documents for the identical call.
    #
    # Re-creating a collection with IDENTICAL dimension/metric is idempotent
    # (200, `created: false`) — dimension is what's immutable, not the name.
    try:
        client.collections.delete(COLLECTION)
    except NotFoundError:
        pass
    client.collections.create(COLLECTION, dimension=DIM, metric="squared_l2")
    try:
        client.collections.create(COLLECTION, dimension=DIM + 1, metric="squared_l2")
    except CollectionAlreadyExistsError as exc:
        # A specific subclass of ConflictError — catch whichever granularity
        # you need; both are correct here.
        assert isinstance(exc, ConflictError)
        print(f"409 as expected: {exc.message!r} (code={exc.code!r})")

    client.collections.delete(COLLECTION)

    # ── network failure — nothing listening on this port ────────────────────
    unreachable = ValoriClient(endpoint="http://127.0.0.1:1")
    try:
        unreachable.health()
    except ValoriConnectionError as exc:
        print(f"connection error as expected: {exc}")
    unreachable.close()

    # ── request timeout ───────────────────────────────────────────────────
    # A near-zero timeout against a real node reliably trips ValoriTimeoutError
    # without needing a slow-endpoint fixture.
    impatient = ValoriClient(
        endpoint=os.environ.get("VALORI_ENDPOINT", "http://127.0.0.1:3000"),
        timeout=0.0001,
    )
    try:
        impatient.health()
    except ValoriTimeoutError as exc:
        print(f"timeout as expected: {exc}")
    else:
        # Timing-dependent on a fast loopback — not a real failure, just a
        # reminder that 0.0001s is a race, not a guarantee.
        print("request completed before the 0.0001s timeout fired (a timing race, not a bug)")
    impatient.close()

    client.close()
    print("done")


if __name__ == "__main__":
    main()
