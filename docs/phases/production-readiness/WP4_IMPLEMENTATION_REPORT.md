# WP4 — SDK Completion and Developer Experience — Implementation Report

Full requirement-by-requirement tracking: the "Work Package 4" section of `PHASE_1_IMPLEMENTATION_TRACKER.md`.
The API-to-SDK coverage matrix (§1's own deliverable): `WP4_SDK_COVERAGE_MATRIX.md`. This is the
standalone summary the brief asked for.

## Scope decision made with the user

This repo carries **two independent Python packages**: `python/valoricore` (embedded/FFI SDK, published,
the one `AGENTS.md`'s own quick-reference documents) and `sdk/python` (`valori-client`, the
OpenAPI-generated-client + handwritten-wrapper architecture that `api-coverage.yaml` and
`scripts/sdk-coverage-check.py` already track). The brief's own language ("generated clients and
handwritten wrappers", "use the validated OpenAPI specification from WP3 as the source of truth") maps
onto the second, not the first — `valoricore` is never checked against the OpenAPI contract by any tool
in this repo. This is a real fork in what "complete the Python SDK" means, not a judgment call safe to
make silently, so it was put to the user before any implementation started. **Answer: `sdk/python`
(`valori-client`).** `python/valoricore` was not touched by this work package.

## Starting point

```
scripts/sdk-coverage-check.py   → python 77/77 wrapped, typescript 77/77 wrapped — PASS, already true
```
Both SDKs already wrapped every public contract operation with a real, tested method (WP3's own
follow-up round closed the last gap, `delete_project_data`). TypeScript is always Promise-based, so §5's
async requirement doesn't apply to it. **Python's `ValoriClient` was sync-only — no async client existed
at all**, even though `Transport` (the shared HTTP layer both SDKs — well, both *clients within*
`sdk/python` — touch) already had a fully-built, entirely unused async path: `Transport.acall()`,
`AsyncRetryTransport`, lazy `httpx.AsyncClient` setup. That was WP4's one real functional gap.

## Changes made

1. **`AsyncValoriClient`** — new class in `sdk/python/handwritten/valori/client.py`, mirroring
   `ValoriClient` field-for-field: same constructor signature, same endpoint/api-key resolution
   (extracted to a shared `_resolve_endpoint()` helper to avoid duplicating that precedence logic),
   same 12 top-level resources, `async with` support (`__aenter__`/`__aexit__`/`aclose()`).
2. **An `Async*` mirror of all 13 resource classes** across `collections.py`, `records.py`, `graph.py`,
   `memory.py`, `index.py`, `node.py` (9 classes), `operations.py` — every public method re-expressed as
   `async def` calling `await self._t.acall(...)` instead of `self._t.call(...)`. Pure body-construction
   helpers (`build()`, `memory.py`'s `_upsert_body`/`_search_body`, now module-level) are shared, not
   duplicated, since they do no I/O.
3. **Fixed a real pre-existing bug in `Transport.__init__`**: the test-injectable `sleep` override
   reached `RetryTransport` (sync) but was never passed to `AsyncRetryTransport`, so an async retry delay
   was unconditionally real `asyncio.sleep` regardless of any override — found while writing the first
   test that actually exercises the async retry path. One-line fix mirroring the existing sync wiring.
4. **New tests**: `sdk/python/tests/test_async_client.py` — structural sync/async parity (parametrized
   over all 18 class pairs, both directions, with the one named Python-forced exception), an
   is-actually-`async def` / is-actually-not-`async def` sanity sweep, 6 mock-based smoke tests, and one
   real-node integration test proving insert/retry-dedup/search/graph/memory round-trip correctly.
5. **New examples** (neither SDK had more than one before this): 4 new Python scripts
   (`quickstart.py`, `async_quickstart.py`, `error_handling.py`, `cloud_connection.py`) and 3 new
   TypeScript scripts (`memory.ts`, `error-handling.ts`, `cloud-connection.ts`), alongside the
   pre-existing `quickstart.ts`.
6. **README updates**: both SDK READMEs gained an Examples table; the Python README gained an "Async"
   section; a stale "76/76" coverage-check command comment in the Python README (missed in an earlier
   work package's otherwise-complete pass) was corrected to 77/77.
7. **`WP4_SDK_COVERAGE_MATRIX.md`** — the §1 deliverable: full operation-by-operation table plus the
   domain-grouped summary the brief's own list asks for, including the one documented, intentional
   exclusion (API-key management — see below).

## Files modified

```
sdk/python/handwritten/valori/client.py                AsyncValoriClient, _resolve_endpoint
sdk/python/handwritten/valori/transport.py              sleep -> AsyncRetryTransport fix
sdk/python/handwritten/valori/__init__.py               export AsyncValoriClient, AsyncCollection, AsyncOperation
sdk/python/handwritten/valori/resources/__init__.py     export all 17 new Async* classes
sdk/python/handwritten/valori/resources/collections.py  AsyncCollection, AsyncCollections
sdk/python/handwritten/valori/resources/records.py      AsyncRecords
sdk/python/handwritten/valori/resources/graph.py        AsyncGraph
sdk/python/handwritten/valori/resources/memory.py       AsyncMemory; shared body-builder extraction
sdk/python/handwritten/valori/resources/index.py        AsyncCollectionIndex, AsyncIndexConfig
sdk/python/handwritten/valori/resources/node.py         9 Async* classes (Meta/Ingest/Tree/Community/Proof/Snapshots/Storage/Cluster/Crypto)
sdk/python/handwritten/valori/resources/operations.py   AsyncOperation, AsyncOperations
sdk/python/tests/conftest.py                            make_async_client helper
sdk/python/tests/test_async_client.py                   new (28 tests)
sdk/python/examples/quickstart.py                       new
sdk/python/examples/async_quickstart.py                 new
sdk/python/examples/error_handling.py                   new
sdk/python/examples/cloud_connection.py                 new
sdk/python/README.md                                    Async section, Examples table, stale coverage-count fix
sdk/typescript/examples/memory.ts                        new
sdk/typescript/examples/error-handling.ts                new
sdk/typescript/examples/cloud-connection.ts              new
sdk/typescript/README.md                                 Examples table
WP4_SDK_COVERAGE_MATRIX.md                               new
PHASE_1_IMPLEMENTATION_TRACKER.md                        WP4 section added
```

No change to `api/openapi/valori-v1.yaml`, `sdk/python/generated/`, `sdk/typescript/generated/`,
`sdk/*/api-coverage.yaml`, or any Rust source — this work package built an async client over an
already-complete sync contract surface; it did not change what the contract covers.

## Security/correctness defects fixed

1. **Async retry delays ignored test/caller overrides** (`Transport.__init__`) — not a production
   security issue (production always wants real `asyncio.sleep`), but it meant any future test of
   async retry *timing* (backoff, jitter, `Retry-After` honoring) would have silently measured real
   wall-clock delays instead of the intended deterministic probe, exactly the class of flaky-or-wrong
   test this project's own sync-side convention (`_sleep` injection) exists to prevent.

## Before / after behavior

| Scenario | Before | After |
|---|---|---|
| `from valori import AsyncValoriClient` | `ImportError` — did not exist | Works, full resource tree |
| `await docs.records.insert(...)` | N/A | Round-trips through `Transport.acall`, same dedup/error semantics as sync |
| Two operations concurrently via `asyncio.gather` | Not possible (no async client) | Works — demonstrated in `async_quickstart.py` |
| A test injects a `sleep` override into an async-path `Transport` | Silently ignored; `AsyncRetryTransport` always used real `asyncio.sleep` | Honored, matching the sync path |
| `"docs" in client.collections` (async) | N/A | No direct equivalent (Python can't make `__contains__` async) — `await client.collections.contains("docs")` instead, documented |

## Tests executed

```
cd sdk/python && python -m pytest -q                                          → 344 passed, 22 skipped
VALORI_TEST_ENDPOINT=http://127.0.0.1:3000 VALORI_TEST_DIM=8 \
  python -m pytest sdk/python/tests -q                                        → 363 passed, 3 skipped (cluster-only)
cd sdk/typescript && npx vitest run                                           → 212 passed, 21 skipped
VALORI_TEST_ENDPOINT=http://127.0.0.1:3000 VALORI_TEST_DIM=8 \
  npx vitest run tests/integration.test.ts                                    → 18 passed, 3 skipped
cd sdk/typescript && npx tsc --noEmit                                         → clean
python3 scripts/sdk-coverage-check.py                                        → python 77/77, typescript 77/77, PASS
./scripts/sdk-repro-check.sh                                                  → both SDKs byte-reproducible, PASS
```

All 8 example scripts (4 new Python, 3 new TypeScript, the pre-existing `quickstart.ts`) were run
against a real, locally-started `valori-node` during this work package — not just read for plausibility.
Doing so caught and fixed 3 real mistakes before they shipped (see tracker for detail): `snapshots.save()`
needs a configured or explicit path; duplicate `collections.create()` with identical parameters is
idempotent, not a conflict (409 only fires on a genuine dimension/metric mismatch); and TypeScript's
`Collections.create()` validates `metric` client-side, so an invalid-metric 400 never reaches the server
to demonstrate `BadRequestError` the way the example first assumed.

## Packaging verification (§10)

```
cd sdk/python && python -m build                      → wheel + sdist built; generated/ confirmed present, examples/ confirmed absent from the wheel
pip install <wheel> (fresh venv)                       → import valori; sync + async health() against a live node, both succeeded
cd sdk/typescript && npm run build                    → tsup: ESM + CJS + .d.ts, clean
npm pack (fresh npm-init project) + npm install <tgz>  → import (ESM) and require (CJS) both succeeded; health() against a live node, both succeeded
```
No version bump — both packages stay at `0.1.1`; this work is additive, not a contract or breaking
change. Neither package was published (no PyPI/npm upload attempted, per §10's explicit instruction).

## API compatibility impact

**Additive only.** `AsyncValoriClient` is an entirely new export alongside the existing `ValoriClient` —
no existing class, method, or field changed shape. The `Transport.__init__` fix changes *when* an async
retry delay happens under a test-only `sleep` override that no production caller sets; production
behavior (real `asyncio.sleep`) is unchanged.

## Remaining blockers / deferred (named, not silently dropped)

1. **API-key management has no SDK wrapper, by design** — see `WP4_SDK_COVERAGE_MATRIX.md`'s "Deliberately
   not wrapped" section. Not a gap left unaddressed; a real architectural boundary (non-public,
   non-contract-registered routes) this work package chose not to cross.
2. **`python/valoricore` was not audited against the OpenAPI contract** — out of scope per the scope
   decision above. If a future work package wants `valoricore`'s remote-client half checked for the same
   77-operation completeness `sdk/python` already has, that is new, separately-scoped work, not an
   extension of this one.
3. **No new mechanical tool was built to catch "sync/async method sets drift apart" automatically on its
   own going forward beyond the test added here** — `test_sync_and_async_resource_expose_the_same_methods`
   in `test_async_client.py` is the regression guard; it runs as part of the normal `pytest` suite
   (including CI's existing `sdk-python.yml` job), so no additional CI wiring was needed.
4. **TypeScript examples were not exercised by the `sdk-integration-node.sh` harness or added to CI** —
   they were run manually against a real node during this work package (see "Tests executed" above) but,
   like the pre-existing `quickstart.ts`, remain developer-run documentation, not an automated CI gate.
   Unifying example-running into CI would be a reasonable, separately-scoped follow-up, not attempted here
   to avoid scope creep into "advanced... testing infrastructure" WP4 §11 names as out of scope.
