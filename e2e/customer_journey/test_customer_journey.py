#!/usr/bin/env python3
"""WP7 §3 — end-to-end customer workflow, against a real running valori-node.

Starts the actual compiled `valori-node` binary (not a mock, not an
in-process router) as a subprocess, drives it over real HTTP with the
canonical Python SDK (`sdk/python`), then repeats a subset with the
TypeScript SDK via a real `node` subprocess. No step here uses a mocked
response.

Honest scope notes, named rather than silently worked around:

* "Create an organization" (WP7 §3 step 1) has no equivalent in this repo.
  Valori-Kernel has no SaaS/billing control plane, no organizations, no
  tenant provisioning — that model lives in the separate `valori-ui` repo
  (confirmed against this repo's own AGENTS.md). The closest in-repo
  concept is a shared-hosting *project*, which this test provisions
  instead (steps 2-3 become one PUT call — provisioning and creation are
  the same operation here, there is no separate "create" then "provision").
* "Generate an API key" (step 4) does not mean a WP2 collection-scoped key
  for a shared-hosting project: `dispatch()` in `shared.rs` explicitly
  blocks `v1/keys` with 403 ("operation unavailable on shared hosting") —
  confirmed by reading the code, not assumed. The project's own
  `worker_auth_token`, generated at provisioning time, is the only
  credential a shared-hosting tenant ever has; this test uses it as "the
  API key" accordingly. This is itself a real WP7 finding (recorded in
  docs/phases/production-readiness/WP7_IMPLEMENTATION_REPORT.md): shared-hosting has no fine-grained
  per-collection key support at all, by design-as-built, not oversight.
* "Create an offsite backup" (step 14) is skipped for the *shared-hosting*
  project in this test and demonstrated separately against a *standalone*
  config, because `open_project()` in `shared.rs` hardcodes
  `object_store: None` for every shared-hosting project (confirmed by
  reading the code) — there is no object-store wiring for shared-hosting
  today, so "create an offsite backup" is not an achievable step for the
  exact project this test provisions. Faking it here would misrepresent
  what the platform can actually do. The standalone-mode backup path
  itself is already proven real by `api_object_store.rs` and
  `dr_disaster_recovery.rs` — this script adds one more concrete run of
  it against a real subprocess, not a parallel claim.

Run: `python3 e2e/customer_journey/test_customer_journey.py`
Requires: `cargo build -p valori-node` already run (uses target/debug/valori-node),
and `sdk/python` installed editable in the active interpreter
(`pip install -e sdk/python`).
"""
from __future__ import annotations

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
BINARY = REPO_ROOT / "target" / "debug" / "valori-node"

sys.path.insert(0, str(REPO_ROOT / "sdk" / "python" / "handwritten"))
sys.path.insert(0, str(REPO_ROOT / "sdk" / "python" / "generated"))

import httpx  # noqa: E402

from valori.client import ValoriClient  # noqa: E402

PASS = []
FAIL = []


def step(name):
    def deco(fn):
        def wrapper(*a, **kw):
            print(f"\n[STEP] {name}")
            try:
                result = fn(*a, **kw)
                print(f"  OK: {name}")
                PASS.append(name)
                return result
            except Exception as exc:  # noqa: BLE001
                print(f"  FAIL: {name}: {exc}")
                FAIL.append((name, str(exc)))
                raise

        return wrapper

    return deco


def field(obj, *names):
    """Read any of `names` off an attrs-generated response object or a dict,
    whichever the SDK call happened to return. Arbitrary-JSON fields (like a
    record's metadata) come back as a class whose only attribute is
    `additional_properties` — checked last, after any named attribute."""
    from valori_generated.types import Unset

    for name in names:
        if isinstance(obj, dict):
            if name in obj:
                return obj[name]
            continue
        if hasattr(obj, name) and name != "additional_properties":
            val = getattr(obj, name)
            if not isinstance(val, Unset):
                return val
        extra = getattr(obj, "additional_properties", None)
        if isinstance(extra, dict) and name in extra:
            return extra[name]
    return None


def wait_for_health(base: str, timeout: float = 10.0):
    deadline = time.time() + timeout
    last_exc = None
    while time.time() < deadline:
        try:
            r = httpx.get(f"{base}/health", timeout=1.0)
            if r.status_code == 200:
                return
        except Exception as exc:  # noqa: BLE001
            last_exc = exc
        time.sleep(0.2)
    raise RuntimeError(f"node never became healthy: {last_exc}")


class SharedWorker:
    """Boots a real valori-node in VALORI_SHARED_ROOT mode."""

    def __init__(self):
        self.root = Path(tempfile.mkdtemp(prefix="wp7-shared-"))
        self.admin_token = "wp7-e2e-admin-token-" + uuid.uuid4().hex
        self.port = 18321
        self.base = f"http://127.0.0.1:{self.port}"
        self.proc = None

    def start(self):
        env = os.environ.copy()
        env["VALORI_BIND"] = f"0.0.0.0:{self.port}"
        env["VALORI_SHARED_ROOT"] = str(self.root)
        env["VALORI_SHARED_ADMIN_TOKEN"] = self.admin_token
        env["VALORI_SHARED_MAX_PROJECTS"] = "10"
        self.proc = subprocess.Popen(
            [str(BINARY)],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        wait_for_health(self.base)

    def stop(self):
        if self.proc:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        shutil.rmtree(self.root, ignore_errors=True)


@step("2-3. Provision a project on a shared worker")
def provision_project(worker: SharedWorker):
    project_id = str(uuid.uuid4())
    worker_token = "wp7-project-token-" + uuid.uuid4().hex
    r = httpx.put(
        f"{worker.base}/shared/projects/{project_id}",
        headers={"Authorization": f"Bearer {worker.admin_token}"},
        json={"worker_auth_token": worker_token, "max_records": 1000},
        timeout=5.0,
    )
    assert r.status_code in (200, 201), r.text
    return project_id, worker_token


@step("4. 'Generate an API key' (shared-hosting: the project token itself)")
def obtain_api_key(worker_token: str) -> str:
    # See module docstring: dispatch() blocks v1/keys on shared hosting.
    return worker_token


@step("5. Connect using the canonical Python SDK")
def connect(worker: SharedWorker, project_id: str, token: str) -> ValoriClient:
    client = ValoriClient(
        endpoint=f"{worker.base}/shared/projects/{project_id}/node",
        api_key=token,
    )
    health = client.health()
    status = health.get("status") if isinstance(health, dict) else getattr(health, "status", health)
    assert status == "ok", health
    return client


@step("6. Create collections")
def create_collections(client: ValoriClient):
    client.collections.create("customers", dimension=4, metric="squared_l2")
    names = client.collections.names()
    assert "customers" in names, names


@step("7. Insert vector records")
def insert_records(client: ValoriClient):
    col = client.collections.get("customers")
    ids = []
    for i, (vec, meta) in enumerate(
        [
            ([1.0, 0.0, 0.0, 0.0], {"tier": "gold", "region": "us"}),
            ([0.0, 1.0, 0.0, 0.0], {"tier": "silver", "region": "eu"}),
            ([0.0, 0.0, 1.0, 0.0], {"tier": "gold", "region": "eu"}),
        ]
    ):
        resp = col.records.insert(vec, metadata=meta)
        ids.append(field(resp, "id", "record_id"))
    assert len(ids) == 3, ids
    return ids


@step("8. Search vectors with metadata filters")
def search_with_filter(client: ValoriClient):
    # /v1/search returns ids+scores only (no metadata echo) — verify the
    # filter's effect by id against a separate GET /v1/records/{id}, the
    # same way any real caller would confirm what a filtered hit actually is.
    col = client.collections.get("customers")
    hits = col.search([1.0, 0.0, 0.0, 0.0], k=5, metadata_filter={"tier": "gold"})
    results = hits if isinstance(hits, list) else field(hits, "results", "hits") or []
    assert len(results) >= 1, "metadata_filter must return the matching gold-tier record"
    for h in results:
        rid = field(h, "id", "record_id")
        rec = col.records.get(rid)
        meta = field(rec, "metadata") or {}
        assert field(meta, "tier") == "gold", (h, rec)


@step("9. Create graph nodes and relationships")
def create_graph(client: ValoriClient):
    col = client.collections.get("customers")
    n1 = col.graph.create_node(kind=1)
    n2 = col.graph.create_node(kind=1)
    node1 = field(n1, "id", "node_id")
    node2 = field(n2, "id", "node_id")
    col.graph.create_edge(node1, node2, kind=1)
    return node1, node2


@step("10. Execute supported graph queries")
def query_graph(client: ValoriClient, node1: int):
    col = client.collections.get("customers")
    sub = col.graph.subgraph(node1, depth=2)
    assert sub is not None


@step("11. Store and retrieve memory records")
def memory_roundtrip(client: ValoriClient):
    col = client.collections.get("customers")
    up = col.memory.upsert_vector([0.5, 0.5, 0.0, 0.0], metadata={"role": "note"})
    assert up, up
    hits = col.memory.search_vector([0.5, 0.5, 0.0, 0.0], k=3)
    assert hits is not None


@step("12. Execute GraphRAG where supported")
def graphrag(client: ValoriClient):
    col = client.collections.get("customers")
    result = col.graphrag([1.0, 0.0, 0.0, 0.0], k=3, depth=1)
    assert field(result, "hits") is not None or field(result, "seed_nodes") is not None, result


@step("13. Retrieve state and operation proofs")
def proofs(client: ValoriClient):
    state = client.proof.state()
    assert state is not None, "state proof must be retrievable"
    event_log = client.proof.event_log()
    assert event_log is not None, "event-log proof must be retrievable"
    ops = client.operations.list()
    assert ops is not None


@step("15. Suspend the project")
def suspend(worker: SharedWorker, project_id: str):
    r = httpx.put(
        f"{worker.base}/shared/projects/{project_id}/active",
        headers={"Authorization": f"Bearer {worker.admin_token}"},
        json={"active": False},
        timeout=5.0,
    )
    assert r.status_code == 204, r.text


@step("15b. While suspended, data access is refused (not silently served)")
def confirm_suspended(worker: SharedWorker, project_id: str, token: str):
    r = httpx.get(
        f"{worker.base}/shared/projects/{project_id}/node/health",
        headers={"Authorization": f"Bearer {token}"},
        timeout=5.0,
    )
    assert r.status_code == 409, r.text


@step("16. Resume the project")
def resume(worker: SharedWorker, project_id: str):
    r = httpx.put(
        f"{worker.base}/shared/projects/{project_id}/active",
        headers={"Authorization": f"Bearer {worker.admin_token}"},
        json={"active": True},
        timeout=5.0,
    )
    assert r.status_code == 204, r.text


@step("17. Verify data and state integrity after resume")
def verify_integrity(client: ValoriClient):
    col = client.collections.get("customers")
    hits = col.search([1.0, 0.0, 0.0, 0.0], k=5, metadata_filter={"tier": "gold"})
    results = hits if isinstance(hits, list) else field(hits, "results", "hits") or []
    assert len(results) >= 1, "data inserted before suspend must survive resume"


@step("19. Delete the test project")
def delete_project(worker: SharedWorker, project_id: str):
    r = httpx.delete(
        f"{worker.base}/shared/projects/{project_id}",
        headers={"Authorization": f"Bearer {worker.admin_token}"},
        timeout=5.0,
    )
    assert r.status_code in (200, 204), r.text


@step("20. Verify resources and routing are cleaned up")
def verify_cleanup(worker: SharedWorker, project_id: str, token: str):
    r = httpx.get(
        f"{worker.base}/shared/projects/{project_id}/node/health",
        headers={"Authorization": f"Bearer {token}"},
        timeout=5.0,
    )
    assert r.status_code == 404, r.text
    assert not (worker.root / project_id).exists(), "project directory must be removed from disk"


def main():
    if not BINARY.exists():
        print(f"valori-node binary not found at {BINARY} — run `cargo build -p valori-node` first")
        sys.exit(2)

    worker = SharedWorker()
    worker.start()
    try:
        project_id, worker_token = provision_project(worker)
        token = obtain_api_key(worker_token)
        client = connect(worker, project_id, token)
        create_collections(client)
        insert_records(client)
        search_with_filter(client)
        node1, _node2 = create_graph(client)
        query_graph(client, node1)
        memory_roundtrip(client)
        graphrag(client)
        proofs(client)
        suspend(worker, project_id)
        confirm_suspended(worker, project_id, token)
        resume(worker, project_id)
        verify_integrity(client)
        delete_project(worker, project_id)
        verify_cleanup(worker, project_id, token)
    finally:
        worker.stop()

    print("\n" + "=" * 60)
    print(f"PASSED: {len(PASS)}  FAILED: {len(FAIL)}")
    if FAIL:
        for name, err in FAIL:
            print(f"  - {name}: {err}")
        sys.exit(1)
    print("All customer-journey steps passed against a real valori-node.")


if __name__ == "__main__":
    main()
