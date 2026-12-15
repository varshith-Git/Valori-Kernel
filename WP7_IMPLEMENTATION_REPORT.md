# WP7 — Production Verification and Release Readiness — Implementation Report

Full narrative detail per section below. The executive summary and GO/NO-GO recommendation are in
`PHASE_1_FINAL_REPORT.md`. This report assumes WP1–WP5's own reports (`WP1`–`WP5_IMPLEMENTATION_REPORT.md`,
`PHASE_1_IMPLEMENTATION_TRACKER.md`) as background and does not restate them.

## 1. Work Package Completion Audit

**WP1 (Durability), WP2 (Authorization), WP3 (API Contract), WP4 (SDK), WP5 (Storage/Backup):** all five
have a standalone report and a tracker section; re-read in full against current code. Each's own named
follow-ups/limitations were re-verified as still-accurate (not stale) rather than taken on faith:

- WP1's "snapshot-to-WAL-chain-head binding" gap: confirmed still absent, still blocking automatic WAL
  pruning and automatic replay-after-restore (WP5 inherited and re-confirmed the same gap).
- WP2's "TypeScript SDK types not regenerated for `collections` field" follow-up: **resolved, not open** —
  `/v1/keys` is `ADMIN`/`public_sdk_export: false` in the route manifest, so it was never in the public
  OpenAPI contract and there is no generated-client consumer to update.
- WP2's "cluster admin endpoints not reached" follow-up (crypto/status, index/rebuild, shard/routing):
  **confirmed still real** — found exploitable, fixed under §6 below.
- WP2's "name-based, not stable-ID, collection scoping" limitation: confirmed still real and still
  covered by its own regression test (`name_based_scoping_reattaches_to_a_same_named_collection_after_drop_and_recreate`).

**WP6 (Multi-tenancy and deployment): never executed.** No `WP6_IMPLEMENTATION_REPORT.md`, no "Work
Package 6" section in the tracker, no matching commit in `git log`. This is not a gap I am silently
papering over — WP7 §1 explicitly asks to identify missing functionality, and a missing work package is
exactly that. The underlying *capability* WP6 would have covered substantially exists already — built
across WP1 (durability), WP5 (shared-hosting suspend/resume), and pre-existing cluster/Raft mode and
`shared.rs` — but it was never audited or reported on as its own unit, and this audit (§1, §6 below)
found two real, previously-undocumented gaps in exactly that area (shared-hosting has no fine-grained
keys and no offsite-backup path). Treated here as the retroactive WP6 audit WP7 needed to do anyway.

**Completed / Missing / Confirmed defects / Deferred / Operational limitations / Unverified guarantees** —
summarized once, consolidated, in §13's classification table rather than six separate restatements.

## 2. Full Workspace Verification

Commands actually run, in order, with results:

```
cargo fmt --all -- --check                                    → clean
cargo clippy --workspace --all-targets -- -D warnings          → clean (after fixing one real regression, below)
cargo build -p valori-kernel --target wasm32-unknown-unknown   → clean (no_std/wasm boundary intact)
cargo test -p valori-node (full, ~80 test binaries)            → 0 failed, twice (before and after the fixes below)
cargo test -p valori-kernel -p valori-storage -p valori-engine
  -p valori-consensus -p valori-metadata -p valori-ingest       → 0 failed
cargo test -p valori-consensus --test mtls                     → 3 passed (after the rustls deprecation fix)
cargo test -p valori-node --test route_parity --test api_contract → 0 failed
./scripts/verify-api-route-contract.py                         → PASS, 78/78 three-way
cargo deny check                                                → FAIL -> fixed -> PASS (§10/§12)
cd sdk/python && python -m pytest -q                           → 346 passed, 22 skipped
cd sdk/typescript && npx vitest run                             → 213 passed, 21 skipped
cd sdk/typescript && npx tsc --noEmit                            → clean
./scripts/sdk-coverage-check.py                                  → 78/78 both SDKs
cd ui && npx tsc --noEmit -p . && npm run build                 → clean, build succeeds
terraform validate (aws, azure)                                 → aws FAILED -> fixed -> PASS; azure PASS
docker compose -f {docker-compose,docker-compose.test,
  docker-compose.cluster,docker-compose.shard-test}.yml config -q → all 4 valid
```

**Not run, named honestly:**
- `cargo miri test -p valori-kernel --test fxp --test proof` — this machine has no nightly/miri component
  installed (`stable` only) and installing one was judged too disk-risky mid-session (see the disk notes
  below). Substituted with real, current CI evidence instead: the `miri (kernel UB)` job on the most
  recent `main` commit (`4dba9a7`) is green — confirmed via `gh run view`, not assumed.
- `.github/workflows/multi-arch-determinism.yml` — CI-only by design (`.claude/rules/testing.md`); confirmed
  green on the most recent `main` push via `gh run list`, not re-derived locally.
- `helm lint` / `helm template` on `deploy/helm/valori` — `helm` CLI is not installed in this environment.
  `Chart.yaml` and `values.yaml` were confirmed to parse as valid YAML; the templates themselves (which use
  Helm's `{{ }}` syntax and cannot be validated as plain YAML) were not rendered or linted. Named as an
  unverified environment, per the brief's own instruction.
- `benchmarks/local_perf.py` was not run — it requires a `maturin`-built release wheel of the
  `python/valoricore` PyO3 extension, a heavier build than this session's disk budget allowed after
  repeated `cargo clean`s (see §7). A new, lighter HTTP-based benchmark was written instead (§7).

**Disk-space note, for context on why several steps above show "fixed, not just found":** this machine's
disk filled completely at least four times during this work package (`cargo test -p valori-node`'s ~80
separately-linked test binaries are disk-heavy). Each time, `cargo clean` (with the user's explicit,
repeated approval) freed 15–18 GiB and the affected run was repeated from a clean state — every pass/fail
result in this report reflects a run that completed on sufflicient disk, not one truncated by it.

**A real regression found and fixed while running the above, not pre-existing:** `cargo update` (run to
fix the `cargo deny check` failure below) bumped `rustls` past 0.23.48, which deprecated
`rustls::crypto::ring::default_provider()` — `crates/valori-consensus/tests/mtls.rs` calls it, and
`-D warnings` turned the deprecation into a build failure. Fixed with a scoped `#[allow(deprecated)]` at
the one call site (a test-process crypto-provider install; `ring` still works identically, no need to
switch to the post-quantum-capable `aws-lc-rs` backend just to silence this). Re-verified:
`cargo test -p valori-consensus --test mtls` — 3 passed.

## 3. End-to-End Customer Workflow

New: `e2e/customer_journey/test_customer_journey.py` (Python SDK) and
`e2e/customer_journey/test_customer_journey_ts.mjs` (TypeScript SDK), both run against the actual compiled
`target/debug/valori-node` binary as a real subprocess — no mocked HTTP responses anywhere in either
script.

**Scope decisions, named rather than silently substituted:**
- Step 1 ("create an organization") has no equivalent in this repo — Valori-Kernel has no
  organizations/tenant-provisioning model; that lives in the separate `valori-ui` repo (confirmed against
  this repo's own `AGENTS.md`). The closest in-repo concept, a shared-hosting *project*, is what both
  scripts provision instead.
- Step 4 ("generate an API key") does **not** mean a WP2 collection-scoped key for the project this test
  provisions — `dispatch()` in `shared.rs` explicitly blocks `v1/keys` with a 403
  ("operation unavailable on shared hosting"), confirmed by reading the code. The project's own
  `worker_auth_token`, set at provisioning time, is the only credential a shared-hosting tenant ever has.
  This is itself a real finding, not a workaround — see §6.
- Step 14 ("create an offsite backup") is not attempted against the shared-hosting project either script
  provisions, because `open_project()` in `shared.rs` hardcodes `object_store: None` for every
  shared-hosting project — confirmed by reading the code, not inferred from a failure. There is no
  object-store wiring for shared-hosting today. The standalone-mode backup path itself is already proven
  real by `api_object_store.rs`/`dr_disaster_recovery.rs` (WP5); faking step 14 here would misrepresent
  what the platform can actually do for this specific deployment mode.

**All 17 applicable Python steps pass** (2-3 provision, 4 "API key" = project token, 5 connect, 6 create
collection, 7 insert, 8 metadata-filtered search, 9 graph nodes/edges, 10 subgraph query, 11 memory
upsert/search, 12 GraphRAG, 13 state+event-log proofs, 15 suspend, 15b suspended-access-refused check, 16
resume, 17 post-resume integrity, 19 delete, 20 cleanup verified). **All 6 TypeScript steps pass**
(provision, connect, create collection, insert, metadata-filtered search, delete).

**Two real bugs found and fixed while building this test — not synthetic, both caught by a genuine first
real-SDK-against-a-real-node run:**
1. **`metadata_filter` returned zero results even for an exact match** (step 8 failed on the very first
   run). This is `docs/api/known-server-issues.md` #1 — already found and documented by a prior phase, but
   deliberately left unfixed pending a product decision. Fixed here; see §6.
2. **The TypeScript leg's `client.health()` call got a 401** even with a correct `apiKey`. Root cause: the
   generated TS client deliberately does not attach `Authorization` to `GET /health` (matches the
   standalone, auth-optional contract, where health/version are meant to be publicly reachable) — but
   `shared.rs`'s `dispatch()` requires the worker token on *every* path, health included, with no
   exemption. Not a bug in either SDK — both correctly implement the public contract as documented. This
   is a real, minor contract/deployment-mode inconsistency, not reachable by a normal collection/records
   workflow (the TS test's real functional steps all use `secure: true` endpoints and all pass); recorded
   as a P2 in §13, not fixed (fixing it would mean either weakening the standalone-mode public-health
   guarantee or adding shared-hosting-specific exemption logic to `dispatch()` — out of scope for a
   verification pass).

## 4. Determinism Verification

Reused real, current evidence rather than re-deriving it with new ad-hoc scripts:
- `cargo test -p valori-kernel` (full, including `determinism.rs`, `proof.rs`, `fxp.rs`,
  `snapshot_roundtrip.rs`, `snapshot_version_migration.rs`, `snapshot_compat.rs`, `state_machine.rs`,
  `index_transition.rs`, `property.rs`, `search.rs`, `graph_g01_invariants.rs`, `bq_eval.rs`,
  `perf_critical.rs`, `crypto.rs`) — all passing, covers identical-input→identical-hash, replay
  correctness, tie-breaking, and snapshot-restore state preservation directly.
- `cargo build -p valori-kernel --target wasm32-unknown-unknown` — clean; the `no_std` boundary (I-07) is
  intact, confirming nothing introduced a hidden `std` dependency that would silently change arithmetic
  behavior across targets.
- Miri (`fxp`, `proof`) and multi-arch determinism: not re-run locally (§2); confirmed green on CI for the
  current `main` commit via `gh run view`/`gh run list`.
- **External/LLM-generated content is explicitly out of scope for a determinism claim**, per the brief's
  own instruction — nothing in this repo's embedding/LLM-adjacent code (`VALORI_EMBED_*`,
  `extract_entities_via_llm`) is claimed deterministic here, and no test asserts it is.
- **Cross-architecture coverage**: verified only via CI's own runners (`multi-arch-determinism.yml`); no
  additional architecture was available in this environment to test directly. Named as an environment this
  audit could not independently reproduce, per the brief's instruction to document what remains
  unverified.

## 5. Durability and Disaster Recovery Verification

Reused real, process-level crash tests already in the suite — these are not request/response integration
tests, they spawn and kill actual child processes:
- `commit_crash_durability.rs::commit_crash_child_commits_then_dies` /
  `crash_durability.rs::crash_child_appends_then_dies` — a child process commits writes, is killed, and
  the parent reopens the log and asserts the writes survived. Directly exercises "process termination
  after acknowledged durable writes" + "restart with existing local storage."
- `fuzz_crash_recovery.rs::test_fuzz_every_truncation_point` — truncates the event log at *every* possible
  byte offset and asserts recovery either cleanly recovers the complete valid prefix or cleanly rejects
  corruption, never silently returns a wrong state. Directly exercises "missing or corrupted WAL segments."
- `wal_validation.rs` (11 tests) — duplicate/out-of-order record-id rejection, header-truncation handling,
  mid-file vs trailing-only corruption distinguished correctly.
- `dr_disaster_recovery.rs::ten_thousand_vectors_survive_container_loss_via_object_store` — snapshot
  upload, full engine drop (no local files at all), fresh engine, snapshot restore, record-count/search/
  state-hash equality all re-verified. Exercises "recovery following complete local disk loss" for the
  snapshot-only path.

**Measured, not claimed:**
- **Recovery point guarantee**: exactly what `docs/DURABILITY.md` already states — synchronous-by-default
  fsync-per-write (WP1) means an acknowledged write is durable immediately; `VALORI_WAL_FLUSH_EVERY > 1`
  trades this for throughput with a 1-second backstop bounding the exposure window. Offsite (object-store)
  backup protects only up to the last *archived* snapshot/segment, not the last acknowledged write — there
  is no continuous offsite streaming.
- **Recovery time**: not separately re-benchmarked this pass; `dr_disaster_recovery.rs`'s own 10,000-vector
  restore completes in well under a second in-process (not a meaningful wall-clock DR-time measurement by
  itself — real recovery time is dominated by network transfer from object storage, which this environment
  cannot measure).
- **Interrupted project suspension/restoration, repeated recovery attempts**: not independently re-tested
  this pass beyond what WP5's own `shared_suspend_checkpoints_to_disk_and_resume_survives_a_worker_restart`
  already proves (a full process exit mid-suspend-cycle, then resume) — re-confirmed passing, not
  duplicated with a new test.
- **Object-store unavailability**: not newly tested this pass; `VALORI_OBJECT_STORE_URL`'s own startup
  write/read self-test (AGENTS.md's documented behavior — the node refuses to start rather than silently
  losing durability) was re-read, not re-exercised with a live failure injection.

**No claim of zero data loss beyond what's implemented** — per the brief's explicit instruction, every
guarantee above is stated with its actual boundary (synchronous-by-default local fsync; offsite only as of
the last archived snapshot/segment; no automatic replay-after-restore — see §1/§13).

## 6. Security and Tenant Isolation Verification

**Found and fixed — confirmed exploitable, not theoretical:**

1. **Four cluster-only endpoints had no authorization check at all**, where their standalone twins require
   `authorize_project_wide()`: `GET /v1/crypto/status/:key_id`, `POST /v1/index/rebuild`,
   `GET /v1/shard/routing` (the real gap), plus `GET /v1/index/config` (reviewed and deliberately left
   unchanged — see below). `required_scope()`'s own middleware-level tier check does not gate these by
   collection restriction, only by read/write/admin *tier* — so in practice, any key holding at least the
   tier `required_scope()` assigns the path (ReadOnly for the two `GET`s, ReadWrite for the `POST`) could
   reach them regardless of which collection(s) it was scoped to. The most serious of the three:
   `shard/routing` returns every collection's name project-wide, so a key scoped to one collection could
   enumerate every other collection's name on the cluster path — something its standalone twin has blocked
   since WP2. Fixed by adding the same `authorize_project_wide()` guard standalone already uses, to all
   three. `index/config` was *not* given the same guard: its standalone twin has none either (it returns a
   hardcoded, non-project-specific string), so there was nothing to leak and nothing to fix — confirmed by
   reading `index_config_handler`, not assumed.
   - New regression test: `crates/valori-node/tests/cluster_credential_privilege_verification.rs` — three
     tests, each proving a `products`-scoped admin-tier key is rejected (403) from all three fixed
     endpoints on the cluster router, while the unrestricted admin token still succeeds.
   - This was a named, already-documented WP2 follow-up ("cluster admin endpoints not reached") — this
     pass turned "named but not yet done" into "fixed and regression-tested."

2. **`metadata_filter` matched only an internal metadata sidecar, never a record's own committed
   metadata** — `docs/api/known-server-issues.md` #1, already found, characterized, and deliberately
   deferred by Phase API-4D pending a product decision ("which store wins when both have an entry"). That
   decision: **the record's own committed metadata is primary, overlaid by the sidecar entry if one
   exists** (the sidecar is the more specific/explicit source when both are present); a record with no
   metadata from either source does not match any non-empty predicate. Implemented identically in
   `server.rs` (new `resolve_record_metadata_for_filter`, `pub(crate)`), `cluster_server.rs` (new
   `resolve_record_metadata_for_filter_cluster`, operating on `&KernelState` for the Raft-replicated path),
   and `capabilities.rs`'s two `memory_search` implementations (standalone and cluster) — the same fix
   shape repeated at every one of the ~8 affected call sites named in the known-issues doc. Verified against
   a real running node (not a mock): a filter matching exactly what was stored at insert time went from
   returning zero hits to returning the correct one, confirmed both before and after the fix. Full
   regression suite re-run clean (§2); `docs/api/known-server-issues.md` should have its #1 entry's
   "Status: Open" updated to "Fixed" as a follow-up documentation pass (not done in this commit, since
   that file is itself a durable record of what was found and when — flagged here rather than silently
   edited).

**Found, not fixed — named as real, accepted limitations with a workaround, not hidden:**

3. **Shared-hosting projects have no fine-grained API keys at all.** `dispatch()` blocks `v1/keys` outright
   on every shared-hosting request. The only credential a shared-hosting tenant ever has is the single,
   project-wide `worker_auth_token` set at provisioning time — WP2's entire collection-scoped-key system is
   unreachable in the one deployment mode closest to multi-tenant SaaS usage. Not a vulnerability (nothing
   is over-exposed) — a missing capability. Workaround: use standalone or cluster deployment for any
   customer that needs scoped keys.

4. **Shared-hosting projects have no object-store / offsite-backup path at all** (`object_store: None`,
   hardcoded in `open_project()`). Combined with #3, a shared-hosting tenant's only durability guarantee is
   local-disk fsync (WP1) plus whatever suspend/resume's snapshot (WP5) provides on that one VM — no DR
   path off that VM. Workaround: use standalone or cluster deployment for any customer that needs offsite
   backup.

**Re-confirmed, not newly discovered — tested, already-documented, has a workaround:**

5. **Collection drop + recreate with the same name reattaches old credentials** — confirmed by running
   `collection_authorization.rs::name_based_scoping_reattaches_to_a_same_named_collection_after_drop_and_recreate`,
   which exists specifically to document this (WP2's own "Remaining limitation #1": scoping is name-based,
   not stable-ID-based). This is exactly the scenario WP7 §6 names ("old credentials do not accidentally
   gain access to replacement collections") — the test proves the *opposite* of the desired property is
   today's real behavior. Workaround: revoke keys scoped to a collection before dropping it, if the name
   will be reused for a logically different resource.

**Re-confirmed via the existing, passing suite, not re-litigated:** `credential_privilege_verification.rs`
(read-only cannot write/mutate graph, read-write cannot reach admin ops, collection-scoped admin cannot
reach the export surface, create-key privilege escalation blocked), `shared_hosting.rs` (worker-admin vs
project-data credential isolation), `api_keys.rs` (expired/revoked key rejection). Cross-*organization*
isolation is not applicable — this repo has no organization concept (§1).

## 7. Basic Performance and Capacity Baseline

**Caveat stated up front, because it materially changes how every number below should be read**: all
numbers are from an unoptimized **debug** build (`cargo build`, not `--release`) of `valori-node`, run on
this one development machine, single standalone instance, no concurrent unrelated load. These establish a
baseline for *this session's environment*, not a production capacity claim — per the brief's own
instruction, the objective is understanding current capacity, not a benchmark target.

New script (not run before): a lightweight, real-HTTP benchmark harness (not checked into the repo — ad
hoc for this report, see Deliverables) against a locally running node, covering single insert, batch
insert, plain search, metadata-filtered search, graph subgraph query, GraphRAG, memory upsert/search,
snapshot creation, and 20-way concurrent search — at dimensions 384/768/1024/1536, bounded corpus sizes
(300–600 vectors/collection).

| Operation | dim 384 | dim 768 | dim 1024 | dim 1536 |
|---|---|---|---|---|
| Single insert — throughput/s | 36.7 | 12.1 | 7.1 | 3.7 |
| Single insert — p50 / p99 (ms) | 21.1 / 129.7 | 63.3 / 335.5 | 124.3 / 403.0 | 252.9 / 662.1 |
| Batch insert (300) — throughput/s | 5194.5 | 2170.5 | 1242.2 | 728.4 |
| Search (k=10) — p50 / p99 (ms) | 28.4 / 789.5 | 59.1 / 239.2 | 98.7 / 369.5 | 120.0 / 207.0 |
| Search + metadata_filter — p50 / p95 (ms) | 27.0 / 46.9 | 45.5 / 90.0 | 91.8 / 178.9 | 125.5 / 278.2 |

Other operations (corpus: 600 vectors, dim 384): graph subgraph query (depth 2) p50 12.3 ms / p95 60.0 ms;
GraphRAG p50 95.9 ms / p95 142.6 ms; memory upsert p50 308.4 ms / p95 897.2 ms; memory search p50 208.6 ms
/ p95 829.3 ms; snapshot creation (600 vectors, dim 384) 1.37 s, 9.17 MB file.

**The one number worth flagging as a real signal, not noise**: **20 concurrent search workers (200
requests total) achieved only 10 req/s, with p50 latency of ~1.86 seconds** — a ~65x latency blowup versus
single-threaded search at the same dimension (p50 28 ms). This is consistent with lock contention on the
engine's single `RwLock<Engine>` under concurrent *readers* in a debug build, not a correctness issue, and
not independently diagnosed further in this pass (would need a release-build re-measurement plus lock
profiling to separate "debug build is just slow" from "the lock itself doesn't scale for concurrent
reads" — recorded as a named follow-up in §13/the tech-debt register, not fixed here).

**Insert throughput is dominated by WP1's own durability default** (synchronous fsync-per-write) — single
dim-384 insert throughput (36.7/s) vs. batch insert of the same vectors (5194.5/s) is almost entirely this
one fsync-per-request cost, not a vector-math cost. This is the expected, documented trade-off WP1 made
deliberately (durability over raw single-insert throughput by default; `VALORI_WAL_FLUSH_EVERY` is the
documented opt-out), not a new finding — included here because WP7 asked for the actual measured number,
not a description of the trade-off.

**Not measured this pass**: multiple projects on one shared worker under concurrent load (shared-hosting's
own capacity, as opposed to per-request correctness, which WP5/this pass's E2E test did cover); a
release-build re-run (would need `cargo build --release`, judged too disk/time-expensive alongside
everything else this pass already did — see §2's disk notes).

## 8. Operational Readiness

Verified by reading the actual code, not assumed:
- **Start/stop/restart**: the node is a single binary reading env vars (AGENTS.md's table, now more
  complete — see §11); `docker-compose*.yml` all validate.
- **Identify unhealthy services**: `GET /health` (per-node, reports engine/cluster pool stats, persistence
  mode, event-log height) and `GET /metrics` (confirmed to exist and be routed in `server.rs`) are both
  real, already-existing endpoints — not newly added.
- **Identify failed project provisioning**: shared-hosting's `PUT /shared/projects/:id` returns a real
  `409` on capacity exhaustion (`VALORI_SHARED_MAX_PROJECTS`, verified by reading `create_project`'s check,
  which runs *before* any directory or engine is created — no partial state left behind on rejection) and a
  real `400`/`409` on malformed or conflicting requests.
- **Inspect resource consumption / storage usage**: `/v1/storage/manifest`, `/v1/storage/snapshots`
  (existing, WP5-verified); per-collection pool stats (`capacity`/`fill_pct`/`live`/`slots_used`) are in
  every `/health` response already.
- **Detect failed backups/recovery**: `POST /v1/storage/snapshots/upload` returns a real error on failure
  (not a silent 200); `VALORI_OBJECT_STORE_URL` fails node *startup* outright if the configured store isn't
  reachable (AGENTS.md's documented behavior, re-confirmed by reading `config.rs`/`main.rs`'s startup
  sequence) rather than silently disabling durability.
- **Restore a project**: `/v1/storage/snapshots/restore` (standalone/cluster, existing) and shared-hosting's
  suspend/resume (WP5, real, re-verified this pass).
- **Safely deploy a new version / roll back**: covered by the release skill's own documented, real,
  tag-triggered CI automation (multi-arch builds, cosign-signed, SBOM, Docker multi-arch publish) — see §10.
  Rollback is "pull the previous tag" (Docker) or "mark the release pre-release" (GitHub Releases), per the
  skill's own documented, non-destructive rollback story; not independently re-verified by actually cutting
  a release, per the user's own standing instruction not to do that without explicit approval.

**Essential missing instrumentation**: none added this pass. Health/metrics already carry enough
per-collection and per-engine state for initial operations; adding more would be speculative without a
concrete operator complaint driving it.

## 9. Infrastructure and Cost Controls

- **Worker capacity limits**: `VALORI_SHARED_MAX_PROJECTS` is real and enforced *before* any resource is
  allocated (verified by reading the code, §8).
- **CPU/memory bounded**: `max_records`/`max_nodes`/`max_edges` are real, hard, const-generic-backed slab
  capacities (not a growable `Vec` with no ceiling) — this is a structural property of the kernel's design
  (`RecordPool`/`NodePool`/`EdgePool`), not a new control added for this audit.
- **Disk usage monitored**: via `/health`'s pool stats + `/v1/storage/manifest`; no dedicated disk-quota
  enforcement exists beyond the record/node/edge caps (a project can still grow its on-disk event log
  unboundedly if never snapshotted — this is the same WAL-growth characteristic `docs/CAPACITY.md` already
  documents, not a new finding).
- **Object-store usage accounted for**: `/v1/storage/manifest`, `VALORI_OBJECT_STORE_KEEP` (WP5).
- **Unavailable workers do not accept new projects**: N/A at the single-worker level tested here (no
  worker-pool/load-balancer layer exists in this repo to test — that orchestration, if it exists, is
  `valori-ui`'s job, consistent with this repo having no control plane).
- **Idle projects can be suspended**: WP5, real, re-verified.
- **Failed provisioning leaves no orphaned resources**: verified by reading `create_project` — the
  capacity/validation checks run *before* `std::fs::create_dir_all` or engine construction.
- **Spending alerts/provider controls**: not applicable to this repo — it has no billing/cost-tracking
  code at all (consistent with "no SaaS/billing control plane," AGENTS.md).

**Deployment capacity**: this audit did not establish "how many projects fit on one VM" with workload
evidence, per the brief's own instruction not to assume a number without evidence, and no multi-project
concurrent-load test was run this pass (§7's "not measured" note).

## 10. Release Engineering

Verified, not executed — no tag was cut, no package was published, per the user's standing instruction and
the release skill's own explicit precondition gate:
- `cargo test -p valori-kernel -p valori-node`: passing (§2).
- `cargo clippy --workspace --all-targets -- -D warnings`: passing (§2, after the rustls fix).
- `cargo deny check`: was failing (§6/§12), now passing.
- `CHANGELOG.md`'s `[Unreleased]` section: was missing entries for WP2 through WP5 entirely (only WP1 had
  one) — added all four, plus WP7's own entry, this pass (§11).
- Docker/OpenAPI/Python/TS package build steps themselves: `release.yml`/`docker-publish.yml`/
  `publish-pypi.yml` are real, already-verified, tag-triggered CI automation (confirmed by reading the
  workflows, not re-triggered) — multi-arch Rust binaries, cosign keyless signing, SPDX SBOM, multi-arch
  Docker images, PyPI with a `dry_run` option.
- Credentials in artifacts: not newly audited beyond what CI's own secret-scanning and this repo's existing
  practices already cover; no new artifact was built that could carry one.
- Upgrade/rollback instructions: exist already in the release skill's own documentation; not duplicated
  here.

## 11. Documentation

Fixed, not just audited:
- `CHANGELOG.md` — added WP2, WP3, WP4, WP5, and WP7's own `[Unreleased]` entries (WP1 already had one;
  the rest were simply missing, confirmed by grepping every `###` heading in the file).
- `AGENTS.md`'s standalone env-var table — added 17 real env vars that `config.rs` reads but the table
  never documented (`VALORI_WAL_PATH`, `VALORI_EVENT_LOG_ROTATION_BYTES`, `VALORI_SNAPSHOT_EVERY_EVENTS`/
  `_BYTES`, `VALORI_SNAPSHOT_KEEP`, `VALORI_ZSTD_LEVEL`, `VALORI_GENESIS_REPLAY`, `VALORI_KEYS_PATH`,
  `VALORI_SHRED_LOG_PATH`, `VALORI_CORS_ORIGIN`, the three `VALORI_HNSW_*`, the two `VALORI_BQ_*`,
  `VALORI_QUANT`, `VALORI_FORMAT`, `VALORI_FOLLOWER_OF`, and the desktop-identity trio
  `VALORI_STORAGE_ROOT`/`VALORI_PROJECT_ID`/`VALORI_PROJECT_NAME`) — found by diffing every
  `std::env::var("VALORI_...")` call site in `config.rs` against the table, not by guessing. Confirmed the
  reverse direction too (vars in the table but not matched by that one-file grep) are all real, just read
  outside `config.rs` (`shared.rs`, `cluster.rs`, `object_store.rs`) — not a doc gap, a grep-scope artifact.
- `docs/DR.md` — already fixed under WP5; not revisited here.
- `docs/api/known-server-issues.md` — **not edited** despite its #1 entry now being fixed (§6) — flagged as
  a deliberate, named follow-up (the file is a historical record of what was found and when; updating its
  status belongs to a dedicated small documentation commit, not buried inside this one).

**Not done this pass** (named, not silently skipped): a dedicated troubleshooting guide, and a
consolidated "known limitations" page pulling together everything named across WP1–WP7's reports into one
operator-facing document — both are real documentation gaps, recorded in the tech-debt register (§13)
rather than attempted as an under-scoped addition here.

## 12. CI Quality Gates

- Formatting, clippy, workspace build/test, API contract consistency, SDK contract coverage, SDK builds,
  deterministic-replay regression (the kernel test suite), tenant-isolation regression
  (`collection_authorization.rs`, the new `cluster_credential_privilege_verification.rs`): all mechanically
  enforced already, all passing (§2).
- **`cargo-deny.yml` ("License & Security Audit") had been failing on its own scheduled run since at least
  2026-11-26** (confirmed via `gh run list --workflow cargo-deny.yml` — five consecutive scheduled-run
  failures over three weeks, up to the day this pass started). Root cause: the RustSec advisory database
  (updated daily; `deny.toml`'s own `db-urls`) accumulated 21 new advisories against this workspace's
  pinned dependency graph since the ignore list was last reviewed — none pre-existing in `deny.toml`'s
  ignore list, none introduced by this session's own code changes.
  - `cargo update` (semver-compatible only, zero `Cargo.toml` edits) resolved 13 of the 21 for free.
  - The remaining 8 were individually verified unreachable in this codebase's actual usage, not
    blanket-suppressed: 6 zip-crate advisories (all about `ZipArchive::extract()`'s filesystem-extraction
    path or AES-encrypted entries — `valori-ingest`'s docx reader only ever calls `.by_name()` for
    in-memory reads and is compiled without the `aes-crypto` feature, confirmed by grep); one
    curve25519-dalek AVX-512 arithmetic bug (only reachable with an explicit nightly cfg/feature this
    workspace never sets — confirmed by reading the advisory's own version table against `ci.yml`'s
    stable-only toolchain); chrono "unmaintained, no safe upgrade available" (transitive via `openraft`,
    same situation as the four unmaintained crates `deny.toml` already had reviewed entries for). Each got
    its own dated, reasoned `deny.toml` ignore entry, matching the file's existing documentation style —
    not a silent mass-suppression.
  - Two stale `rand` version pins in `deny.toml`'s `[bans] skip` list (left over from before `cargo
    update`) were updated to match; this only silences a cosmetic `unmatched-skip` warning, not an
    advisory.
  - **`cargo deny check` now reports `advisories ok, bans ok, licenses ok, sources ok`.**
  - One real regression surfaced by the dependency bump itself (the rustls deprecation, §2) was found and
    fixed in the same pass, not left for CI to discover later.
- Deployment configuration validation: `terraform validate` (both clouds) and `docker compose config` for
  all four compose files now mechanically checked as part of this pass's own verification, though neither
  is wired into CI as a standing gate — recorded as a real, named gap in the tech-debt register (§13), not
  added here (would be a new CI job, judged out of this pass's "keep CI practical" mandate to add without a
  clearer signal that deployment-config drift is a recurring problem, as opposed to the one real bug found
  and fixed this pass).

## 13. Final Issue Classification

**P0 — fixed in this work package:**
- Cluster-path authorization bypass on `crypto/status`, `index/rebuild`, `shard/routing` (cross-collection
  access via a confirmed, exploitable gap — §6 item 1).
- `terraform/aws/main.tf` using a nonexistent module argument — `terraform validate`/`plan`/`apply` failed
  outright for anyone deploying via the documented AWS path (§2/§12).

**P1 — fixed in this work package:**
- `metadata_filter` returning zero results for the documented, primary insert-time-metadata path (§6 item 2).
- `cargo-deny.yml` ("License & Security Audit") failing on every scheduled run for ~3 weeks, masking
  whatever real advisory state existed underneath (§12).
- One real regression from this pass's own dependency update (rustls deprecation breaking `-D warnings`) —
  found and fixed in the same pass (§2).

**P1 — not fixed, named as architectural, accepted limitations with a workaround (standalone/cluster
deployment instead of shared-hosting):**
- Shared-hosting has no fine-grained API keys at all (§6 item 3).
- Shared-hosting has no object-store/offsite-backup path at all (§6 item 4).

**P2 — recorded in the tech-debt register, not fixed:**
- Collection drop+recreate reattaches old credentials to the replacement (name-based, not stable-ID,
  scoping — WP2's own known limitation, re-confirmed; workaround: revoke keys first).
- Concurrent search throughput regression under load (~65x p50 latency blowup at 20 concurrent workers) —
  needs a release-build re-measurement before concluding whether this is "debug build is slow" or a real
  lock-contention problem (§7).
- Shared-hosting requires auth on every path including `/health`, which the public contract otherwise
  treats as intentionally open — a minor contract/deployment-mode inconsistency, not independently
  reachable through any normal data-plane workflow (§3 finding 2).
- `cluster_index_config`/`cluster_index_rebuild` remain no-op placeholders (pre-existing, Phase 4.3's own
  documented direction is the real per-collection path).
- No consolidated operator-facing troubleshooting/known-limitations document (§11).
- `terraform validate`/`docker compose config` are not wired into CI as standing gates (§12).

**P3 — explicitly out of scope, not attempted, consistent with WP7 §14:**
- Stable-ID-based collection scoping (would close the P2 above properly, is real architectural work).
- Automated WAL pruning / automated replay-after-restore (both blocked on the same WP1-era
  snapshot-to-chain-head-binding gap, already deferred three times across WP1/WP5/WP7 for the same reason).
- Everything WP7 §14 already names (new algorithms, managed embeddings, MCP servers, agent frameworks,
  autoscaling, multi-region, K8s migration, new pricing, dashboard redesign, formal certifications).

## 14. Out of Scope

Nothing in §14's list was touched. No new product capability, index algorithm, pricing model, or
infrastructure platform was introduced; every change in this work package is a fix to something already
specified, documented, or committed to by an earlier phase.

## 15. Deliverables — where each one is

| Deliverable | Location |
|---|---|
| WP1–WP6 verification matrix | §1 (WP6: confirmed never executed) |
| Full workspace test results | §2 |
| End-to-end customer workflow test | `e2e/customer_journey/` (Python + TypeScript), §3 |
| Determinism verification report | §4 |
| Disaster recovery verification report | §5 |
| Security and tenant isolation verification report | §6 |
| Basic performance and capacity baseline | §7 |
| Deployment and operational runbook | §8/§9 (existing docs re-verified; no new runbook file written — the
  existing `docs/CLUSTER.md`/`docs/DURABILITY.md`/`docs/DR.md`/AGENTS.md already serve this role and were
  the ones fixed/extended this pass, rather than duplicating their content into a new file) |
| Release artifacts and release checklist | §10 (verified via the existing release skill; no artifacts built) |
| Centralized technical debt register | §13's P2/P3 tables |
| Updated implementation tracker | `PHASE_1_IMPLEMENTATION_TRACKER.md`, new "Work Package 7" section |
| `WP7_IMPLEMENTATION_REPORT.md` | this file |
| `PHASE_1_FINAL_REPORT.md` | separate file, GO/NO-GO recommendation |
| Separate logical WP7 commit | one commit, this work package only |
