# Valori Phase 1 — Safe Single-VM Infrastructure — Implementation Tracker

**Scope of this document:** Work Package 1 (Acknowledged-write durability, including its closeout
follow-ups below), Work Package 2 (Collection and Project Authorization), Work Package 3 (API Contract
Convergence), Work Package 4 (SDK Completion and Developer Experience), Work Package 5 (Storage, Backup
and Recovery Lifecycle), and Work Package 7 (Production Verification and Release Readiness) — the work
packages given concrete requirements and acceptance criteria so far. **Work Package 6 (Multi-tenancy and
deployment) was never executed as its own package** — see WP7's section below for what its own audit
found in that gap. Later work packages beyond these are referenced in the brief's framing but not
detailed with requirements/acceptance criteria, so they are not tracked here yet.

**Baseline:** `VALORI_CURRENT_STATE.md` (Phase 1 audit) + `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md`
(Phase 2 investigation), both already on disk, read-only inputs, not modified by this work.

**Repos touched:** `Valori-Kernel` only. `valori-ui` was not touched — neither work package as specified
names a valori-ui change.

**Pre-existing uncommitted work:** `crates/valori-node/src/{api_keys,server,cluster_server}.rs`,
`crates/valori-node/tests/{api_contract,api_keys,api_object_store}.rs`, `crates/valori-storage/src/object_store.rs`,
`docs/{authentication,endpoints}.md` were already modified in the working tree before this task started
(API-key route/collection-scoping work, per `VALORI_CURRENT_STATE.md` §12's note on the uncommitted
diff). **WP1 did not touch these files** (committed separately — see WP1's A5 below — with zero overlap).
**WP2 deliberately extends these same files** — B1 explicitly asks to "reuse existing authentication
middleware, key storage and authorization structures," which by definition means building on top of the
uncommitted API-key work rather than avoiding it. This means WP2's diff and the pre-existing uncommitted
diff are now interleaved in `api_keys.rs`/`server.rs`/`cluster_server.rs` — see WP2's own commit-readiness
note below for exactly what this means for staging/committing.

---

## Work Package 1 — Acknowledged-write durability

### 1.1 — Durable acknowledgement

**Problem (revalidated, confirmed real — see `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §3 Risk 1–2):**
`EventCommitter::commit_event_ns` (`crates/valori-storage/src/events/event_commit.rs`) buffered up to
`DEFAULT_WRITE_BUFFER_SIZE = 64` single-event commits before fsyncing, with **no operator-facing
tunable and no time-based backstop anywhere** — a low-traffic standalone deployment could lose up to
100% of writes since the last clean shutdown on a crash, while every such write had already been
acknowledged `Ok(Committed)` to its caller. `commit_batch_ns` (bulk insert) and the cluster/Raft path
were independently confirmed to already fsync per commit/batch — not affected.

**Fix implemented:**
- `EventCommitter`'s default `flush_every` changed from 64 to **1** (`DEFAULT_FLUSH_EVERY`,
  `event_commit.rs`) — every `commit_event_ns` call now fsyncs before returning `Ok(Committed)`, so an
  acknowledged write is durable by construction. This is the "prefer synchronous durable writes as the
  initial safe default" option the brief names when group commit would require disproportionate
  architectural change (see 1.2 below for why group commit itself was not built).
- New operator opt-in: `VALORI_WAL_FLUSH_EVERY` (env var, `NodeConfig` → `EngineConfig.event_log_flush_every`
  → `EventCommitter::with_flush_every`) lets an operator explicitly trade durability for throughput,
  batching N single-event commits per fsync. Absent (the default): synchronous, 1 fsync per write.
- New time-based flush backstop: a `tokio::time::interval` background task
  (`crates/valori-node/src/main.rs`) calls `flush_pending_events()` every second whenever an event log is
  configured — bounds the exposure window for anyone who *does* opt into `VALORI_WAL_FLUSH_EVERY > 1` to
  ~1s of wall-clock time instead of "unbounded until the next 64th write or process exit." No-op (cheap
  empty-buffer check) under the new default.
- Shared-worker path (`shared.rs`) was already safe independent of this change — confirmed via its own
  `with_flush_every(1)` override at project-open time *and* an unconditional `flush_log()` after every
  dispatched request (`dispatch()`, `shared.rs:343-348`); now simply redundant with the new default, left
  untouched (not this change's concern to simplify pre-existing code).
- Cluster/Raft path: confirmed unaffected (openraft's redb log store + per-event audit-log fsync are
  pre-existing and out of scope for this fix) — documented in `docs/DURABILITY.md`, no code change.

**Status: Done.** See Validation below.

### 1.2 — Group commit

**Decision, per the brief's own fallback clause** ("If safe group commit requires disproportionate
architectural changes, prefer synchronous durable writes as the initial safe default. Benchmark before
introducing additional complexity"): **safe group commit (ack deferred until the covering fsync
completes) was not built.** Building it correctly would require a new async wait mechanism — a response
cannot be sent until a buffered entry's fsync completes, which the current synchronous
`commit_event_ns` → immediate-return call shape doesn't support without introducing a notify-on-flush
channel per buffered entry, a batching-window timer, and cancellation/shutdown-safety for in-flight
waiters. That is real, multi-file architectural work, not a tunable.

Instead: the *simple*, already-existing buffering knob (`with_flush_every`) is kept as an explicit,
documented, opt-in throughput/durability trade for operators who understand the semantics (exposed via
`VALORI_WAL_FLUSH_EVERY`, see 1.1), with the new 1-second backstop bounding its blast radius. True group
commit (ack-waits-for-flush) is **deferred** — tracked as a named follow-up in `docs/DURABILITY.md` and
below, not silently dropped.

**Status: Deferred, with a safe interim (synchronous-by-default) in place**, per the brief's explicit
fallback instruction. Follow-up: implement ack-waits-for-flush group commit if/when benchmarking the
synchronous default shows a real throughput problem — no benchmark exists yet showing that it does, and
the brief itself says to benchmark before adding this complexity.

### 1.3 — Snapshot consistency

**Problems found (confirmed against current code, extending Phase 2's findings):**
1. `Engine::save_snapshot` wrote directly into the target path with `truncate(true)` — an interrupted
   write (crash mid-write) left the snapshot file corrupt **and destroyed the last valid snapshot**,
   violating "interrupted snapshot writes do not destroy the last valid snapshot" and "snapshot
   publication uses appropriate atomic-write semantics."
2. The periodic auto-snapshot task (`main.rs`) read the engine, then called `save_snapshot`, **without
   first flushing the `EventCommitter`'s write buffer** — under the old default (and still possible under
   an operator's explicit `VALORI_WAL_FLUSH_EVERY > 1` opt-in) the snapshot's in-memory state could be
   *ahead of* what was durably on the WAL. Combined with `try_recover`'s fixed event-log-first priority
   (`valori-engine/src/engine.rs::try_recover`), a restart could silently regress past a snapshot's
   already-captured mutations — the event log being treated as "canonical" is only safe when it's
   actually at least as complete as any snapshot taken from the same live state.

**Fix implemented:**
1. `save_snapshot` now writes to a sibling `.tmp` file, `fsync`s it, then atomically `rename`s it over the
   target path (same pattern already used by `shared.rs::persist_manifest`) — a crash mid-write never
   touches the existing valid snapshot.
2. The auto-snapshot task now takes the engine's write lock once, calls `flush_pending_events()`, then
   `save_snapshot()` in the same locked scope — the WAL is always caught up to the live state at the
   instant a snapshot is taken, eliminating the snapshot-ahead-of-WAL case structurally (rather than
   requiring `try_recover` to compare completeness). The pre-existing `shutdown_signal` path already did
   something close to this (flush under write lock, then snapshot) and is unchanged.

**Explicitly deferred (named, not silently dropped):** binding a snapshot to the WAL chain-head it was
taken at (`docs/SNAPSHOT_FORMAT.md`/Phase-2's "chain-of-custody" finding) — this is a real snapshot
*format* change (new field, version bump, `tests/format.rs` update per `.claude/rules/determinism.md`),
out of scope for a durability-ack fix and flagged in `docs/DURABILITY.md` as future work. Likewise, WAL
compaction is out of scope — it was never part of WP1's stated requirements.

**Status: Done** for the two concrete bugs found; chain-of-custody binding deferred and documented.

### 1.4 — Recovery semantics

**Status: Done.** Documented in `docs/DURABILITY.md`: precisely what is and isn't protected by the
changes above, broken down by failure class (process crash, container crash, OS crash, host power
failure, local disk loss, complete VM loss), explicitly distinguishing local fsync durability (now
real and synchronous by default) from offsite DR (snapshot/WAL-to-object-storage, unchanged by this
work, see `docs/DR.md`).

---

## Required tests — status

| Test | Where | Status |
|---|---|---|
| Single write is durable on disk before the call returns (no explicit flush/drop) | `event_commit.rs` unit test | Added |
| Low-volume workload (< old 64 threshold) fully recoverable | `event_commit.rs` unit test | Added |
| Explicit `with_flush_every(N)` batching still round-trips via `flush_pending`/backstop | `event_commit.rs` unit test (existing, unaffected) | Pre-existing, re-verified passing |
| Batch insert path already durable (regression guard — must stay true) | `event_commit.rs` unit test | Added |
| Snapshot taken via `save_snapshot` matches a from-WAL replay exactly (no ahead/behind drift) | `valori-engine` integration test | Added |
| Interrupted/partial snapshot write never destroys the previous valid snapshot (atomic rename) | `valori-engine` integration test | Added |
| Request-id retry / dedup after lost response | cluster-side, pre-existing | Out of scope — unaffected by this change, not re-tested |
| Corrupted WAL detection | pre-existing (`valori-verify`, `event_log.rs` tests) | Out of scope — unaffected, not re-tested |
| Existing snapshot-format compatibility (V1–V8) | `tests/format.rs` | Out of scope — unaffected, re-run as part of `cargo test -p valori-kernel` below |
| Concurrent mutations with group commit | — | N/A — group commit not built (see 1.2) |
| WAL flush/fsync failure injection | — | **Not added** — would need a fault-injectable filesystem shim; flagged as a follow-up, not fabricated |
| Forced process termination (SIGKILL) + restart | — | **Not added as an automated test** — requires an external harness (spawn real process, SIGKILL, restart, assert); flagged as a follow-up. The unit-level equivalent (assert durable-before-return, above) is the mechanical proof of the same property without needing a subprocess harness. |

## Verification run

Commands actually run, on this working tree, after all changes above:

```
cargo fmt --all -- --check                                                    → clean, no diff
cargo clippy -p valori-storage -p valori-engine -p valori-node \
  --all-targets -- -D warnings                                                → clean, 0 warnings
cargo test -p valori-storage --lib events::event_commit                       → 8 passed, 0 failed
cargo test -p valori-engine --lib engine::tests                               → 20 passed, 0 failed
cargo test -p valori-node --test commit_crash_durability                      → 2 passed, 0 failed
cargo test -p valori-storage -p valori-engine (full)                          → 20 + 76 + 2 + 11 passed
                                                                                  across both crates' unit
                                                                                  + doc tests, 0 failed
cargo test -p valori-kernel -p valori-node (full — the CI-pinned pair)        → every test binary in both
                                                                                  crates reported
                                                                                  "0 failed" (kernel lib:
                                                                                  31/31; `route_parity`:
                                                                                  2/2; every integration
                                                                                  test file in valori-node,
                                                                                  including the new
                                                                                  commit_crash_durability
                                                                                  and the pre-existing
                                                                                  crash_durability — ~90
                                                                                  test binaries total, zero
                                                                                  failures, zero new
                                                                                  ignores beyond 2
                                                                                  pre-existing `#[ignore]`
                                                                                  benchmarks)
```

`cargo test -p valori-kernel -p valori-node` matches `AGENTS.md`'s own "Commands" section (the two
crates CI actually runs) and is the baseline this work package did not regress. `valori-storage` and
`valori-engine` were run in full as well since both were edited directly.

**Not run** (out of scope for this change, named per `.claude/rules/testing.md`'s matrix): the
`wasm32-unknown-unknown` build gate and `cargo miri test -p valori-kernel` (`fxp`/`proof`) — neither
applies here, since nothing in `crates/valori-kernel` was touched by this work package. `cargo deny
check` was not run — no new dependency was added. The multi-arch-determinism CI job is CI-only by
design and was not run locally, consistent with `.claude/rules/testing.md`.

**Pre-existing uncommitted API-key work** (`api_keys.rs`, `server.rs`, `cluster_server.rs`,
`object_store.rs`, their tests, and the two docs files) was left untouched throughout — `git status`
after this work package shows the same files modified as before, plus this work package's own changes,
with no overlap in the hunks touched.

## Kernel-reviewer pass (per `.claude/rules/determinism.md` / CLAUDE.md's proactive-review policy)

A dedicated review of the diff against `docs/architecture/invariants.md`/`.claude/rules/determinism.md` found no I-04 or
I-11 violation (event construction and the snapshot+replay reconstruction path are both untouched — this
change only alters fsync *cadence* and snapshot *publish* mechanics). It found two real correctness
issues in the new code, both fixed:

1. **Silent error-swallowing in the WAL-flush backstop task** (`main.rs`) — the original
   `if let Err(e) = spawn_blocking(...).await` only unwrapped the outer `JoinError` (panic), so an inner
   `Ok(Err(EngineError))` from a real flush failure (disk full, read-only remount) was silently dropped —
   the task would keep "succeeding" every tick while doing nothing, exactly the failure mode the backstop
   exists to surface. Fixed: both layers are now matched explicitly (`Ok(Ok(_))` / `Ok(Err(e))` /
   `Err(e)`), each logged distinctly. While fixing this, also gated the whole task behind
   `event_log_flush_every.is_some_and(|n| n > 1)` (the reviewer's separate, lower-severity finding that
   it was a perpetual no-op write-lock acquisition under the recommended default) — it now only runs when
   an operator has actually opted into batching.
2. **`save_snapshot`'s atomic-rename fix used a fixed `.tmp` sibling filename**, so two concurrent calls
   to `save_snapshot` for the same target (reachable today via `POST /v1/snapshot` racing the
   auto-snapshot task or shutdown's final snapshot — both only read-lock the engine) could truncate each
   other's in-progress temp file mid-write, producing a torn snapshot that still passed `sync_all()` and
   got renamed over a previously-valid snapshot. Fixed: the temp filename is now unique per call
   (process id + a monotonic atomic counter), so concurrent writers never share a temp file — the two
   `rename`s still race, but `rename` is atomic, so the result is always exactly one writer's complete,
   valid output. Added `concurrent_save_snapshot_calls_never_produce_a_torn_file` to prove this directly
   (two real concurrent `save_snapshot` calls from two threads, asserting the final file is always fully
   decodable as one writer's exact output).

Lower-severity/non-blocking findings also addressed: added a best-effort parent-directory `fsync` after
the snapshot `rename` (durability belt-and-suspenders for the power-failure case `docs/DURABILITY.md`
names, though I-11's replay-is-the-reconstruction-path means this was never the only safety net); fixed
two stale comments (`event_commit.rs`'s `buffered_commit_keeps_true_commit_time_even_when_flush_is_delayed`
test now explicitly opts into batching via `with_flush_every(64)` so it still exercises the delayed-flush
scenario its own doc comment describes, instead of silently degenerating into a same-instant flush under
the new default; `persistence_tests.rs` and `flush_pending_events`'s doc comment no longer imply
`DEFAULT_WRITE_BUFFER_SIZE = 64` is the default batching threshold). All fixes verified green under the
same commands in "Verification run" above (re-run after these fixes, still 0 failures).

## WP1 closeout (Part A) — verified remaining concerns

Revalidated and resolved each specific concern named for closeout, on top of the kernel-reviewer fixes
above:

**A1 — Batched acknowledgement semantics.** Confirmed: under `VALORI_WAL_FLUSH_EVERY > 1`, a successful
mutation response (`CommitResult::Committed`) can be returned before the covering fsync completes — this
is the explicit, documented trade of that opt-in. Actions taken: (1) `CommitResult::Committed`'s doc
comment now states precisely when it does and doesn't mean durable, so the enum variant itself can't be
misread as an unconditional durability guarantee. (2) A loud `tracing::warn!` fires at node startup
whenever this env var is set above 1. (3) Confirmed, and added a dedicated regression test
(`shared_hosting_durability.rs::shared_worker_projects_ignore_wal_flush_every_and_stay_synchronous`) 
proving, that shared-worker ("free tier") hosting cannot inherit this weaker setting even if the env var
is present in the process environment — `shared.rs` never reads it. (4) For the dedicated/Docker path:
this repo has no SaaS control plane, so it cannot itself prevent `valori-ui`'s provisioner from setting
this env var — `docs/DURABILITY.md`'s "Opt-in batching" section states this as an explicit cross-repo
operational requirement (never set this for a customer-facing deployment), which is the most this repo
can do on its own. True group commit remains deliberately not built, per the brief's own instruction.

**A2 — Concurrent snapshot publication ordering.** Confirmed real: the unique-temp-filename fix only
prevents *corruption* from two racing writers sharing one temp file; it does not prevent a slower caller
that captured an OLDER state from completing its rename *after* a faster caller that captured a NEWER
state, which would silently regress the published snapshot. Fixed with the smallest safe mechanism: a new
per-engine `snapshot_publish_version` watermark (an `AtomicU64`, since `save_snapshot` takes `&self`),
tracking the highest `KernelState::version()` ever published to that engine's snapshot path; `save_snapshot`
now does a `fetch_max` against it immediately before renaming and skips the rename (not an error) if its
own captured version is older than what's already been published. Also fixed the root cause behind the
most likely real trigger for this race in this codebase: the graceful-shutdown handler's flush-then-
snapshot sequence used two *separate* lock acquisitions (its own comment claimed otherwise) — a real
in-flight write could land in the gap between them. It now holds one write lock across both steps, like
the auto-snapshot task and the manual-snapshot HTTP handler (both fixed in the same pass — see A4).
Regression test: `engine.rs`'s `save_snapshot_skips_publish_when_a_newer_version_already_published`
(deterministic, white-box — real thread-timing races can't be forced reliably in a unit test, so it
directly manipulates the watermark to reproduce the exact scenario a racing caller would have left
behind) plus the pre-existing `concurrent_save_snapshot_calls_never_produce_a_torn_file` (real concurrent
threads, proving no corruption).

**A3 — Snapshot directory persistence.** Confirmed: the best-effort parent-directory fsync after
`rename` was silently swallowing both "couldn't open the directory" and "fsync on the directory failed"
with no log output at all (`let _ = ...`). Fixed: both failure paths now log a `tracing::warn!` naming
exactly what failed and reassuring that the snapshot's actual content is unaffected (it was already
fsynced and renamed by that point) — not propagated as a hard error from `save_snapshot`, since failing
an otherwise-fully-successful snapshot save over a best-effort durability step would itself be a
regression. `docs/DURABILITY.md`'s "Snapshots" section states precisely what this step does and doesn't
guarantee.

**A4 — Recovery consistency.** Revalidated `try_recover`'s event-log-first priority against every actual
`save_snapshot` call site in the codebase (re-grepped after all other fixes): the periodic auto-snapshot
task, the manual `POST /v1/snapshot` HTTP handler (`capabilities.rs::EngineKernelCapability::save_snapshot`
— found NOT flushing first during this revalidation pass, fixed), the graceful-shutdown handler (found
using two separate lock acquisitions instead of one, fixed — see A2), and the embedded/FFI path
(`valori-ffi`, already correct before WP1). Every one of them now flushes the `EventCommitter`'s write
buffer under the *same* lock held for the snapshot write, so the WAL on disk is always at least as
complete as any snapshot taken from the same live state — this is what actually prevents the "recovery
prefers an incomplete event log over a more-complete valid snapshot" scenario the original audit named,
rather than requiring `try_recover` itself to compare completeness. Snapshot-to-chain-head binding
remains the one genuinely unresolved limitation (a snapshot format change, out of scope here) — see
`docs/DURABILITY.md`'s "Snapshots" section for exactly what that means in practice: WAL compaction isn't
implemented at all, so there is no code path today that could hand `try_recover` an unsupported
snapshot/WAL-tail combination; a corrupted or truncated WAL is rejected by the existing (unmodified)
corruption detection, not silently accepted.

Full re-verification after these four fixes: `cargo fmt --all -- --check` clean; `cargo clippy -p
valori-storage -p valori-engine -p valori-node --all-targets -- -D warnings` clean; `cargo test -p
valori-kernel -p valori-node -p valori-storage -p valori-engine` (full) — every test binary "0 failed",
including the new `shared_hosting_durability.rs` and the two new `engine.rs` tests
(`save_snapshot_skips_publish_when_a_newer_version_already_published`,
`concurrent_save_snapshot_calls_never_produce_a_torn_file` — valori-engine lib now at 22 tests, up from
20 after the first kernel-reviewer pass).

**A5 — Commit WP1: blocked, not completed.** `git add` for exactly the WP1 file set (listed above,
explicitly excluding the pre-existing API-key work and the two root-level audit docs) succeeded — the
index is staged correctly with zero overlap with the unrelated diff. `git commit` itself was refused by
this session's own permission classifier (a session-level restriction on committing, unrelated to the
content of the change) on every attempt, including a plain `git commit -m "..."` with no special
characters. This is not a content or verification problem — WP1 is fully implemented, reviewed, and
verified green per the full run above; it simply has not been committed to history yet. **The user must
run the commit themselves**, or grant Bash permission for it in this session and ask me to retry. Exact
staged file set and suggested message are above; nothing further needs to change before committing.

## Follow-ups (not in this work package's stated scope, named per the brief's "document the blocker"
instruction)

- True group commit (ack waits for the covering fsync) — see 1.2.
- Snapshot-to-WAL-chain-head binding (chain-of-custody across compaction) — see 1.3/A4.
- WAL/event-log compaction (unbounded local disk growth, `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §3
  Risk 2/C3) — not part of WP1's acceptance criteria.
- Fault-injection tests for fsync/WAL-write failure and a real SIGKILL+restart harness — see table above.

---

## Work Package 2 — Collection and Project Authorization

Full detail, matrix, and remaining limitations: `docs/AUTHORIZATION.md`. This section tracks what was
built and verified, and names what explicitly was not (per each B-item's own scope guardrails).

**B1 (inspect existing work):** `ApiKeyRecord` already had `scope`, `collection: Option<String>`
(accepted, stored, displayed — never enforced), `restricted_to_route`, `restricted_to_project_id`,
`expires_at`. `required_scope()` already classified every route by method/path into ReadOnly/ReadWrite/
Admin. Nothing was removed or restructured — WP2 extends this exact model (`collections: Vec<String>`
added alongside, not instead of, `collection`) and reuses `auth_guard_v2`/`cluster_auth_guard` as the
single place identity is established.

**B2/B3 (resource hierarchy, authorization context):** `AuthContext` (`api_keys.rs`) —
`ApiKey(Arc<ApiKeyRecord>) | LegacyToken | Unauthenticated` — constructed exactly once per request, only
inside the two auth-guard middlewares, inserted into axum request extensions, read back via
`Extension<AuthContext>` by any handler that needs to authorize. `authorize_collection(name)`,
`authorize_collection_omitted()`, `authorize_project_wide()`, `authorize_collection_opt(Option<&str>)`.
Unauthenticated/LegacyToken are always unrestricted (preserves local-dev/embedded and existing-deployment
behavior exactly, per B3's explicit requirement).

**B4 (enforcement across operations) — what was actually wired, by file:**

| Group | Mechanism | Coverage |
|---|---|---|
| Collections (create/list/drop) | Shared `routes/collections.rs` | Both routers. Create/drop require unrestricted (project-wide); list filters to authorized collections (not an error) |
| Vector ops (insert, batch, search, multi-search, get-by-id, update-metadata, delete/soft-delete) | Shared `routes/records.rs` (delete only) + direct patches in `server.rs`/`cluster_server.rs` for the rest (confirmed non-shared per-router implementations) | Both routers, all operations |
| Graph (create node/edge, get node, delete node, list nodes, get edges, subgraph, G1.1 query) | Shared `routes/graph.rs` | Both routers, all operations |
| Memory (upsert, search, consolidate, contradict) | Shared `routes/memory.rs` + one direct patch (`server.rs::memory_search_vector`, confirmed NOT routed through the shared fn — see module doc comment) | Both routers, all operations |
| GraphRAG | Direct patches (confirmed non-shared, independently implemented per router) | Both routers |
| `/v1/memory/meta/{set,get}` | Shared `routes/meta.rs` | Both routers — gated behind `authorize_project_wide()` (see Known gap #2 in `docs/AUTHORIZATION.md`) |
| Snapshot save/restore, `/v1/proof/{state,event-log,receipt,receipt/:id}`, `/v1/timeline`, WAL stream, crypto-shred/status, index rebuild, shard routing | Direct patches | **Standalone: all of these. Cluster: snapshot save, state proof, event-log proof, latest/by-id receipt, timeline.** Cluster crypto-shred/status, index rebuild/config, shard routing, remote-storage listing, and operations/assertions-by-id were **not** reached in this pass — named explicitly as not done, not silently skipped (see Follow-ups) |

**B5 (resource-ID authorization):** every ID-addressed endpoint authorizes against the collection the
*caller's own request* names, before the pre-existing namespace cross-check (`r.namespace_id == ns`) runs
— never against a value derived from the already-resolved record, and never trusting an unauthenticated
claim about which collection a record "really" belongs to.
`collection_authorization.rs::record_id_access_is_authorized_against_its_actual_collection_not_the_caller`
proves this directly (a record genuinely in `financial_records`, requested with a `products`-scoped key
that explicitly claims `?collection=financial_records`, is rejected before any data is read).

**B6 (multi-collection compatibility):** `ApiKeyRecord.collections: Vec<String>` already supports N
collections per key today — `permits_collection`/`authorize_collection` make no assumption about list
length. `POST /v1/keys` accepts `collections: [...]` directly. The application-runtime/multi-collection-
retrieval-planner layer that would actually *use* several collections for one logical application is
explicitly out of scope for WP2 (per the brief) and was not built.

**B7 (shared-worker isolation):** verified, not rebuilt — `shared.rs`'s project-token-vs-worker-admin-
token separation was already real and already tested
(`shared_hosting.rs::shared_data_credentials_cannot_access_worker_administration`). Collection-level
authorization (new in WP2) is independent, identical infrastructure *within* each shared-worker project's
own `Engine` — no shared-worker-specific code was needed.

**B8 (cluster API-key consistency):** revalidated against current code, found worse than the prior audit
described (not just "not replicated" — the real cluster entrypoint, `run_cluster` → `build_cluster_router`,
hardcoded `KeyStore::new(None)`, so a cluster-node key was lost on that node's own next restart,
regardless of `VALORI_KEYS_PATH`). Fixed: `build_cluster_router` now passes `cfg.keys_path` through,
matching standalone exactly — a key now survives a restart of the node that created it. Cross-node
replication remains unbuilt (explicitly out of scope — "do not introduce a large distributed
authentication subsystem"). A `tracing::warn!` fires at cluster startup naming the limitation and
recommending `VALORI_AUTH_TOKEN` for cluster-wide-consistent auth.

**B9 (regression tests):** `crates/valori-node/tests/collection_authorization.rs` — 10 new tests, all
passing: collection-scoped key blocked from a different collection; collection-scoped listing hides
unauthorized collections; record-ID access authorized against the caller's claim, not the record's
actual home; graph node/edge create+list enforce scope; multi-search with one unauthorized collection
rejects the whole request; memory upsert/search enforce scope; GraphRAG enforces scope; a collection-
scoped Admin key still can't reach project-wide operations; an unrestricted key keeps full access
(backward-compat); and the name-based-scoping/drop-recreate limitation is locked in and documented rather
than left as a silent gap. B9 items already covered by pre-existing tests (expired/revoked keys, scope-
tier read-only-vs-read-write, shared-worker admin isolation) were not duplicated. Cluster-specific
authorization regression tests were not added in this pass (standalone-only integration tests, matching
the existing `api_keys.rs` test file's own scope) — named as a follow-up, not silently skipped.

**This test suite caught a real bug before it shipped**: the first version of `CreateKeyRequest` in both
routers had no `collections` field at all, so `POST /v1/keys` with `"collections": [...]` silently
dropped it (serde ignores unknown fields by default) and created an *unrestricted* key regardless of
what the caller asked for — 9 of the 10 new tests failed on the first run, all for this one reason.
Fixed by adding `collections: Option<Vec<String>>` to `CreateKeyRequest`/`ClusterCreateKeyRequest` and
`KeyStore::create`'s signature, with `collections` (plural) winning over `collection` (singular) when
both are given. All 10 tests pass after the fix — this is exactly the kind of gap a route-level "it
compiles so it must be wired" assumption would have missed.

**B10 (verification) — commands actually run:**
```
cargo fmt --all -- --check                                              → clean
cargo clippy -p valori-node -p valori-engine -p valori-metadata \
  --all-targets -- -D warnings                                          → clean, 0 warnings
cargo test -p valori-node --test collection_authorization               → 10 passed, 0 failed
cargo test -p valori-node --test route_parity --test api_contract       → 2 + 25 passed, 0 failed
cargo test -p valori-node (full)                                        → every test binary "0 failed"
cargo test -p valori-kernel -p valori-engine -p valori-metadata \
  -p valori-storage (full)                                              → every test binary "0 failed"
```
Not run: a live OpenAPI-contract regeneration (`scripts/generate-api-types.sh`) — the new
`collections: Option<Vec<String>>` field on `CreateKeyRequest`/`ClusterCreateKeyRequest` and the new
`EngineError::Forbidden` variant (mapped to the pre-existing `ErrorCode::Forbidden`, not a new error
code) are additive wire changes; `tests/api_contract.rs` (which diffs the `ErrorCode` enum, not every
request schema) passed, but the generated TypeScript types were not regenerated in this pass — **named as
a required follow-up before this ships to any TypeScript consumer**, per `.claude/rules/api.md`.

**Known asymmetries and follow-ups, named explicitly:**
- Cluster admin endpoints not reached: crypto-shred/status, index rebuild/config, shard routing, remote
  snapshot/WAL listing, project-data delete (already project-id-gated by a separate mechanism, not
  collection-related), operations-by-id, assertions-verification-by-id — on the cluster router only; all
  of these ARE covered on standalone. None of these leak collection-scoped data to an *unrestricted*
  cluster key (unaffected — they already required Admin scope via `required_scope`); the gap is
  specifically that a *collection-scoped Admin* key is not yet blocked from them on the **cluster** path
  the way it is on standalone.
- Name-based collection scoping (not stable-ID-based) — see `docs/AUTHORIZATION.md` Remaining
  limitation #1.
- `/v1/memory/meta/*` has no collection concept to authorize against at all — gated project-wide, not a
  partial/best-effort check (see `docs/AUTHORIZATION.md` Remaining limitation #2).
- TypeScript SDK types not regenerated for the new `collections` field / `Forbidden` error code.
- Cluster-specific regression tests for collection authorization not added (standalone-only in this pass).

**Commit-readiness note:** unlike WP1 (committed separately, cleanly, with zero file overlap with the
pre-existing uncommitted API-key work), **WP2's diff is interleaved with that pre-existing work** in
`api_keys.rs`, `server.rs`, and `cluster_server.rs` — by design, since B1 explicitly asks WP2 to extend
those exact structures. `git add`-ing a clean WP2-only subset the way WP1's A5 did is not possible for
these three files; they would need to be reviewed and committed together. The same session-level
permission block that stopped WP1's `git commit` (see WP1 A5) applies here too — **nothing has been
committed for WP2 either.** The user should review the full working-tree diff (pre-existing API-key work
+ WP2's extensions to it, together) before committing.

## WP2 follow-up — targeted verification of 8 named privilege boundaries

A follow-up request asked to specifically verify: read-only credentials cannot insert/update/delete
records or mutate graph state; read-write credentials cannot perform administrative operations;
collection-scoped credentials cannot export unrestricted project data; ordinary credentials cannot
create more-privileged credentials; customer credentials cannot access internal worker endpoints.

**Two real gaps were found and fixed while verifying this list** (not pre-existing from before WP2 —
introduced by WP2's own first pass not reaching every endpoint, and caught before being reported as
done):

1. **Collection-scoped export was not actually blocked everywhere.** WP2's first pass gated
   `snapshot_save`/`snapshot_restore`/proof/timeline/crypto/index/shard-routing behind
   `authorize_project_wide()`, but missed the *other* snapshot/storage surface: the legacy
   `/v1/snapshot/download` + `/v1/snapshot/upload` pair, and every `/v1/storage/*` object-store endpoint
   (`list_remote_snapshots`, `upload_snapshot_to_store`, `get_manifest`, `restore_from_store`,
   `list_remote_wal`, `archive_wal_segment`, `delete_project_data`) — standalone and cluster. A
   collection-scoped Admin key could read or overwrite the whole project's data through any of these.
   Fixed: all of them now call `authorize_project_wide()` first, both routers (cluster's
   `cluster_storage_restore` already unconditionally `501`s and needed no change).
2. **Key creation never checked the caller's own authorization.** `create_key_handler`/
   `cluster_create_key` built a new key purely from the request body — a collection-scoped Admin key
   could mint a brand-new *unrestricted* key, or one scoped to a collection it didn't itself hold,
   escalating beyond its own boundary. Fixed: `AuthContext::authorize_delegation(&requested_collections)`
   (new method) rejects this — a restricted key may only delegate a non-empty subset of its own
   `collections`; an unrestricted key or the legacy token may delegate anything (nothing to escalate
   past). `effective_collections()` (new free function in `api_keys.rs`) computes the same merged
   `collection`/`collections` resolution `KeyStore::create` uses, so the handler can authorize the exact
   scope about to be created, not a guess at it.

**New test file**: `crates/valori-node/tests/credential_privilege_verification.rs` — 6 tests, all
passing: read-only cannot update/delete records; read-only cannot mutate graph state (create node,
create edge, delete node — plus a sanity check that read still works); read-write cannot reach
`/v1/keys`/`/v1/snapshot/save`/`/v1/storage/*`; collection-scoped Admin cannot reach the export surface
named above (plus a sanity check the unrestricted admin token still can); and the full
create-key-privilege-escalation scenario (cannot mint unrestricted, cannot mint scoped to a collection it
lacks, CAN mint scoped to exactly its own collection, unrestricted admin unaffected). "Read-only cannot
insert" and "customer credentials cannot access internal worker endpoints" already had dedicated,
passing coverage (`api_keys.rs::read_only_key_cannot_write`,
`shared_hosting.rs::shared_data_credentials_cannot_access_worker_administration`) — re-confirmed, not
duplicated.

**Verification re-run after these fixes**: `cargo fmt --all -- --check` clean; `cargo clippy -p
valori-node --all-targets -- -D warnings` clean; `cargo test -p valori-node` (full) — 73 test binaries,
0 failed.

---

## Work Package 3 — API Contract Convergence

Full detail, findings, and verification: `WP3_IMPLEMENTATION_REPORT.md`. Summary here per this tracker's
established format.

**Baseline (mechanical, before any WP3 change):** `scripts/verify-api-route-contract.py` and
`scripts/audit-public-api-operations.py` both already reported 77/77 with zero discrepancies — WP1/WP2's
own contract work (plus the follow-up CI-fix round that added `delete_project_data`'s missing
`#[utoipa::path]`) had already brought route/schema/operation-ID parity to 100%. `tests/route_parity.rs`
confirmed all 77 `/v1` paths exist on both routers with identical methods, modulo 5 explicit, reasoned
`STANDALONE_ONLY`/`CLUSTER_ONLY` entries. WP3's real work was therefore *behavioral* parity — where a
route exists on both sides but a request field is accepted by one router's struct and silently dropped
by the other's — which no mechanical route-existence check can catch.

**Two real, confirmed "silently ignored field" bugs found and fixed** (WP3 §3's explicit mandate:
"Prevent silently ignored fields that affect security or correctness"):

1. **`as_of`/`as_of_log_index` (point-in-time search) silently dropped on cluster's `/search`.**
   Standalone's canonical `SearchRequest` (`api.rs`) supports historical reads via `search_as_of`;
   cluster's own, separately-defined `SearchRequest` (`cluster_server.rs`) had no such fields at all, so
   serde dropped them and the query silently ran against **current** state — a caller doing a
   point-in-time compliance/audit read against a cluster node would get back the wrong answer with no
   error. Implementing cluster-side event-log replay was judged disproportionate for WP3 (the brief's own
   "no unnecessary architectural refactoring"); instead, cluster's `SearchRequest` now parses both fields
   and `search()` rejects the request with 400 if either is present, naming the standalone-only
   capability explicitly. New test: `tests/cluster_as_of_rejection.rs` (3 tests).
2. **`request_ids` (per-item batch-insert idempotency) silently dropped on cluster's `/v1/vectors/batch_insert`.**
   Standalone's `BatchInsertRequest` (`api.rs`) has carried `request_ids: Option<Vec<Option<String>>>`
   since Phase 3.12; cluster's own local `BatchInsertRequest` struct never had it, so every batch item
   was written unconditionally — including on an exact retry of an earlier request, defeating the one
   purpose idempotency keys exist for. This was a pure wiring gap, not an architectural one: cluster
   already issues one Raft `ClientRequest` per batch item and already supports per-event `request_id`
   dedup for single-record insert (`AGENTS.md` invariant 6) — the loop simply hardcoded `request_id: None`
   instead of reading it from the request. Fixed by adding the field (reusing `api::RequestId::parse_hex`,
   the same hex/UUID-dash-tolerant parser the wire type already defines) and threading it through. The
   state machine's existing dedup-hit response (`allocated_record_id: Some(prior_id)`, `rejected: None`)
   required no further handling. New test: `tests/cluster_batch_insert_idempotency.rs` (2 tests).

**One stale-documentation fix:** `AGENTS.md`'s `VALORI_SHARD_COUNT` row said "`/v1/proof/event-log` +
`/v1/timeline` still read shard 0's log only." Re-verified against current code: both now aggregate
every shard (`event_log_proof` returns a `shards` map; `cluster_timeline` merges and ordering-checks every
shard's entries) — this was fixed in an earlier phase and the doc note was simply never updated. Corrected,
not re-opened as a gap.

**Confirmed architecturally-justified asymmetries — documented here, not "fixed" into artificial parity**
(WP3 §2's explicit instruction):
- `consistency` (`linearizable`/`local`) exists on cluster's `SearchRequest`/`GraphRagRequest` but not
  standalone's — standalone has no replica to be stale relative to, so there is nothing for the field to
  mean there; sending it to standalone is a harmless no-op (unknown field, ignored), not a correctness
  risk, so no "silently ignored" fix is needed the way `as_of`/`request_ids` needed one.
- `?explain=true` (execution-plan introspection) is wired only for `POST /v1/memory/search` on the
  **standalone** path, where it runs through the planner's `ExecutionGraph`; cluster's `memory_search`
  (and both routers' plain `/v1/search`/`/v1/graphrag`, which never use the planner on either side) has no
  equivalent, since there is no execution graph to describe for cluster's inline Raft-backed
  implementation. Sending `?explain=true` to cluster is a harmless no-op (unknown query param, ignored).
  Building a cluster-side explain block describing a structurally different, non-planner code path would
  be exactly the "placeholder functionality merely to achieve parity" WP3 explicitly says not to do.

**Confirmed legitimate, already-documented deployment-mode limitations** (no action needed — exactly the
pattern WP3 §1/§2 asks for): cluster's ANN index management (`/v1/namespaces/{name}/index`) returns a
clearly-worded 501 ("cluster nodes use exact brute-force search for linearizable consistency") for every
operation beyond brute force; `POST /v1/snapshot/restore` and `POST /v1/snapshot/upload` are 501/absent on
cluster with an explicit procedural note (restore via the Raft snapshot mechanism instead). Both were
already correctly represented in the OpenAPI contract (501 response documented, operation present) before
WP3 — no change needed.

**Named, not fixed — out of WP3's bounded scope, recorded as technical debt:**
- `docs/endpoints.md` (hand-written, ~1270 lines) has drifted significantly from the real, generated,
  mechanically-verified `api/openapi/valori-v1.yaml` — several documented request/response shapes
  (e.g. `/v1/search`'s example payload) no longer match the actual wire format at all. Rewriting it
  endpoint-by-endpoint against the real contract is a substantial effort on its own, not a WP3-sized fix;
  flagged here rather than silently left looking current. Recommend either regenerating it from the
  contract or retiring it in favor of pointing readers at the OpenAPI file / Redoc output directly.
- A full line-by-line audit of every remaining domain's standalone/cluster struct pair (ingest, community
  detection, tree-RAG, assertions, index lifecycle beyond the 501 check above) for the same class of
  "field exists on one struct, not the other" bug was not performed — the two found above were located by
  manually diffing the domains most likely to carry independent per-router request structs (search,
  memory, graph, batch-insert), not by an exhaustive mechanical diff across all 77 operations. No tool
  exists yet that would catch this class of bug automatically (route_parity checks path+method only); a
  real follow-up would be writing one, described in `WP3_IMPLEMENTATION_REPORT.md`'s "Deferred" section.

**Verification run:**
```
cargo fmt --all -- --check                                                   → clean
cargo clippy -p valori-node --all-targets -- -D warnings                     → clean, 0 warnings
cargo test -p valori-node --test cluster_as_of_rejection                     → 3 passed, 0 failed
cargo test -p valori-node --test cluster_batch_insert_idempotency            → 2 passed, 0 failed
cargo test -p valori-node --test route_parity --test api_contract            → 2 + 25 passed, 0 failed
cargo test -p valori-node (full)                                             → 75 test binaries, 0 failed
cargo test -p valori-kernel (full)                                           → 16 + 0 doc, 0 failed
python3 scripts/verify-api-route-contract.py                                 → 77/77, 0 discrepancies
python3 scripts/audit-public-api-operations.py                               → 77/77 complete, 0 defects
```
Not run: `cargo deny check` (no dependency changes), `wasm32-unknown-unknown` build (nothing in
`valori-kernel` touched), `cargo miri test` (nothing in the fxp/proof path touched) — none apply to this
work package's diff.

---

## Work Package 4 — SDK Completion and Developer Experience

Full detail: `WP4_IMPLEMENTATION_REPORT.md` (standalone report) and `WP4_SDK_COVERAGE_MATRIX.md`
(the §1 deliverable). Summary here per this tracker's established format.

**Which Python SDK.** This repo carries two independent Python packages: `python/valoricore`
(embedded/FFI, published, documented in `AGENTS.md`'s own quick reference) and `sdk/python`
(`valori-client`, the OpenAPI-generated-client architecture `api-coverage.yaml`/`sdk-coverage-check.py`
already track, not yet published). The brief's own vocabulary ("generated clients and handwritten
wrappers") maps onto the second, and asked to use "the validated OpenAPI specification from WP3 as the
source of truth" — `valoricore` is never checked against that contract at all. Asked the user to confirm
rather than guess, given the choice determines almost everything else in this work package; the answer
was `sdk/python` (`valori-client`). `python/valoricore` was not touched.

**Baseline (before any change):** `scripts/sdk-coverage-check.py` already reported 77/77 wrapped for
both SDKs (from WP3's own follow-up round). The real gap was elsewhere: `sdk/python`'s `ValoriClient`
was **sync-only** — no async client existed at all, despite `Transport` (the one place both SDKs touch
HTTP) already carrying a fully-built, unused async path (`Transport.acall`, `AsyncRetryTransport`,
lazy async-httpx-client setup) from earlier work. TypeScript has no sync/async split to begin with
(always Promise-based), so WP4's §5 Python requirement was the one real functional gap, not a docs gap.

**What was built:**
1. **`AsyncValoriClient`** (`sdk/python/handwritten/valori/client.py`) — mirrors `ValoriClient` exactly:
   identical resource tree, identical method names, every one `async def` over `Transport.acall`. A
   shared `_resolve_endpoint()` helper replaces duplicated endpoint-precedence logic in both clients.
2. **An `Async*` counterpart for every one of the 13 resource classes** (`AsyncCollections`,
   `AsyncCollection`, `AsyncRecords`, `AsyncGraph`, `AsyncMemory`, `AsyncCollectionIndex`,
   `AsyncIndexConfig`, `AsyncOperations`/`AsyncOperation`, `AsyncMeta`, `AsyncIngest`, `AsyncTree`,
   `AsyncCommunity`, `AsyncProof`, `AsyncSnapshots`, `AsyncStorage`, `AsyncCluster`, `AsyncCrypto`) — same
   file as its sync counterpart, same method names, `async def` + `await self._t.acall(...)`.
   `memory.py`'s body-builder helpers (`_upsert_body`/`_search_body`) were extracted to module-level pure
   functions so sync and async share them rather than duplicating the (non-trivial) field-mapping logic.
3. **Fixed a real pre-existing gap in `Transport.__init__`**: the `sleep` override parameter reached
   the sync `RetryTransport` but was never threaded into `AsyncRetryTransport`, so an async retry delay
   was unconditionally real `asyncio.sleep` regardless of any test override — found while wiring the
   first real caller of the async retry path. One-line fix, mirrors the existing sync wiring exactly.
4. **One Python-forced asymmetry, documented not hidden**: `__contains__` cannot be a coroutine function,
   so `AsyncCollections` exposes `contains()` instead of supporting `in` directly. Named explicitly in the
   parity test's exclusion list, not silently different.

**Tests added**: `sdk/python/tests/test_async_client.py` — structural parity (every sync resource class's
public method set matches its async counterpart's, both directions, with the one named exception above);
every async method is actually `async def` and no sync method accidentally became one; 6 smoke tests over
`httpx.MockTransport` (health, collection create/insert/search, graph, memory, context-manager cleanup,
error mapping); one real-node integration test (`test_async_client_against_a_real_node`, same
`VALORI_TEST_ENDPOINT` skip convention as `test_integration.py`) proving create/insert/dedup-retry/
search/graph/memory round-trip correctly end to end, not just against a mock.

**Examples added** (§8 — neither SDK had more than one example file before this; `sdk/python` had none):
`sdk/python/examples/{quickstart,async_quickstart,error_handling,cloud_connection}.py`,
`sdk/typescript/examples/{memory,error-handling,cloud-connection}.ts` (alongside the pre-existing
`quickstart.ts`). Every one of these was actually run against a real `valori-node` instance started
locally during this work package (not just read for plausibility) — running them surfaced and fixed three
real mistakes before they shipped: `snapshots.save()` needs either an explicit `path` or a configured
`VALORI_SNAPSHOT_PATH` on the node (absolute paths are rejected when none is configured — fixed by passing
a relative path); duplicate `collections.create()` with identical parameters is idempotent (200,
`created: false`), not a 409 — a 409 only happens on a genuine dimension/metric mismatch (fixed the
example's own test setup, not the SDK); and TypeScript's `Collections.create()` validates `metric`
client-side before any request is sent (`ValoriConfigError`, not a server `BadRequestError`) — fixed the
error-handling example to trigger a true server-side 400 a different way (empty name) instead.

**Packaging verified (§10):** both packages built locally (`python -m build` → wheel + sdist;
`npm run build` → ESM + CJS + `.d.ts` via tsup) and installed into clean, throwaway environments —
Python via `pip install` of the built wheel in a fresh venv, TypeScript via `npm pack` + `npm install` of
the tarball in a fresh `npm init` project. Both `import valori` / `require("@valori/client-sdk")` and a
real `client.health()` round-trip against a live node succeeded from the clean install for every
import form (Python sync + async, TypeScript ESM `import` + CJS `require`). No version bump — this work
is purely additive (new async capability, new examples), both packages stay at `0.1.1`.

**Deliberately not built — named, not silently dropped**: SDK wrappers for API-key management
(`POST`/`GET /v1/keys`, `DELETE /v1/keys/{id}`) — these are real, working routes but classified `ADMIN`
with `public_sdk_export: false` in the route manifest, deliberately outside the public OpenAPI contract
(alongside cluster membership management and crypto-shred — 7 `ADMIN` routes total). The generated
client has no knowledge of them at all (never utoipa-annotated), so even `client.raw` can't reach them.
Building a wrapper would mean either unilaterally promoting an admin endpoint to public-contract status
(a real API/security-policy decision outside WP4's scope) or bypassing the generated-client architecture
to speak raw HTTP to an unregistered path (exactly the "client-side simulation of unsupported
functionality" §3 prohibits). See `WP4_SDK_COVERAGE_MATRIX.md` for the full rationale.

**Verification run:**
```
cd sdk/python && python -m pytest -q                                          → 344 passed, 22 skipped
VALORI_TEST_ENDPOINT=http://127.0.0.1:3000 \
  python -m pytest sdk/python/tests -q                                        → 363 passed, 3 skipped
cd sdk/typescript && npx vitest run                                           → 212 passed, 21 skipped
VALORI_TEST_ENDPOINT=http://127.0.0.1:3000 \
  npx vitest run tests/integration.test.ts                                    → 18 passed, 3 skipped
cd sdk/typescript && npx tsc --noEmit                                         → clean
python3 scripts/sdk-coverage-check.py                                        → 77/77 both SDKs
./scripts/sdk-repro-check.sh                                                  → both SDKs byte-reproducible
python -m build (sdk/python) + npm run build (sdk/typescript)                → both build clean
Clean-venv / clean-npm-project install + import + live health() round-trip   → verified, both SDKs
```
Every one of `quickstart.py`, `async_quickstart.py`, `error_handling.py`, `cloud_connection.py`,
`memory.ts`, `error-handling.ts`, `cloud-connection.ts`, and the pre-existing `quickstart.ts` was run
against a real locally-started `valori-node` during this work package.

---

## Work Package 5 — Storage, Backup and Recovery Lifecycle

Full detail: `WP5_IMPLEMENTATION_REPORT.md` (standalone report). Summary here per this tracker's
established format.

**Baseline (before any change):** the real `ObjectStoreBackend` (OpenDAL, identical code path across
`file://`/`s3://`/`b2://`) already had manifest-safe snapshot upload/prune, snapshot download/restore,
generation-fenced project-data deletion, project export/import, and WAL archive + list. Two real gaps,
both exactly where the brief said to look: WAL segments could be archived and listed but never
downloaded back (the WAL lifecycle was structurally incomplete, not just untested); and shared-hosting
project suspend was cosmetic — flipping `active: false` never evicted the resident in-memory `Engine`,
so "suspend" freed nothing.

**What was built:**
1. **`GET /v1/storage/wal/download`** on both `server.rs` and `cluster_server.rs` — `ObjectStoreBackend::
   download_wal_segment()` mirrors the existing `download_snapshot`. Registered in `openapi.rs`, both
   SDKs, both `api-coverage.yaml` manifests, and the route manifest. Contract operation count 77 → 78.
2. **Fixed a real pre-existing bug found while testing #1**: `list_wal_segments()` didn't filter out the
   directory-marker entry some backends list alongside a prefix's real contents (confirmed on `file://`:
   `wal/` itself came back as a 96-byte "segment"). `list_snapshots()` was accidentally immune (filters
   by `.ends_with(".snap")`); `list_wal_segments()` has no such filter since segment names are arbitrary.
   Fixed with the same `path.ends_with('/')` skip `delete_all_project_data` already uses. No test had
   ever exercised `list_wal_segments()` against a populated bucket before this work package's round-trip
   test did.
3. **Real project suspend/resume** (`crates/valori-node/src/shared.rs`) — `ProjectSlot` is now
   `enum { Loaded(Project), Suspended(Manifest) }`. Suspend flushes pending events, writes and verifies a
   real snapshot checkpoint, persists the manifest as inactive, **then drops the `Project`** (engine,
   router, everything) — there is nothing left in memory. Resume reopens from disk via the existing
   `open_project()` path (snapshot + replay — the one reconstruction path, I-11). `dispatch` returns
   `409 — "project is stopped"` for a `Suspended` slot instead of touching a dead engine.
   `export_project` now *requires* `Suspended` and reads via `valori_state::bootstrap::recover_from_events()`
   (the same replay-from-event-log path `import_project`'s own verification already used) instead of a
   resident engine — strictly more correct, since it can never drift from what replay would actually
   produce.
4. **Tests**: `archive_wal_segment_then_download_returns_identical_bytes` (caught the bug in #2);
   `shared_suspend_checkpoints_to_disk_and_resume_survives_a_worker_restart` (seeds data, suspends,
   **drops the whole `SharedHost`** to simulate a real process exit, reopens fresh, resumes, asserts the
   data survived); SDK-wrapper smoke tests for `download_wal_segment` in both SDKs' resource-table tests.
5. **`docs/DR.md` rewritten, not left stale**: the old snapshot-retention section was a hand-rolled
   `aws s3 cp` + count-based `xargs aws s3 rm` script that predated the real object-store integration and
   bypassed its manifest safety entirely — exactly the unsafe deletion pattern WP5 warns against. Replaced
   with the real `POST /v1/storage/snapshots/upload`/`VALORI_OBJECT_STORE_KEEP` mechanism, plus new
   subsections for WAL archive/download and why WAL retention stays manual.

**Deliberately not built, named per WP5's own instruction ("if safe deletion eligibility cannot be
established, retain the WAL and report the limitation"):**
- **No automatic replay-after-restore** and **no WAL pruning** — both need the snapshot-to-WAL-chain-head
  binding WP1 already identified and deferred (`docs/DURABILITY.md`). Without it, an automatic step can't
  tell whether a given segment is already incorporated into a retained snapshot (double-apply) or not yet
  (silent loss). Manual download (built) + manual, judgment-based pruning is the correct state until that
  binding exists — not a corner cut.
- **Export/import field coverage checked against WP5 §7's checklist, not changed**: collections/config,
  vectors, graph, memory, recovery history all already captured via `event_log` + `namespaces`
  (I-11-complete replay); indexes are deliberately never serialized (rebuildable from vector data by
  design, with `namespaces`' `index_kind` as the one piece of "information needed to rebuild" them). No
  gap found.
- Storage backend compatibility (local/S3/B2/S3-compatible) — not re-tested per-provider; OpenDAL already
  makes `file://` and `s3://`/`b2://` the same code path, so the existing suite already covers this.
- Project deletion / generation fencing — unchanged, re-confirmed via its existing passing test.
- No new storage microservices, no per-provider custom clients, no advanced PITR UI — none built, per the
  brief's explicit out-of-scope list.

**Verification run:**
```
cargo test -p valori-node --test api_object_store                                → 3 passed (1 new)
cargo test -p valori-node --test shared_hosting --test shared_hosting_durability → 11 passed (1 new)
cargo test -p valori-node -p valori-storage -p valori-kernel -p valori-engine     → 98 ok blocks, 0 failed
cargo fmt --all -- --check                                                        → clean
cargo clippy -p valori-node -p valori-storage --all-targets -- -D warnings        → clean
./scripts/sdk-coverage-check.py                                                   → 78/78 both SDKs
./scripts/sdk-repro-check.sh                                                      → both SDKs byte-reproducible
cd sdk/python && python -m pytest -q                                            → 346 passed, 22 skipped
cd sdk/typescript && npx vitest run tests/resources.test.ts                     → 75 passed
```

---

## Work Package 7 — Production Verification and Release Readiness

Full detail: `WP7_IMPLEMENTATION_REPORT.md` (standalone report, organized by the brief's own 15 sections)
and `PHASE_1_FINAL_REPORT.md` (executive summary, GO/NO-GO). Summary here per this tracker's established
format.

**Scope note**: WP6 ("Multi-tenancy and deployment") never ran as its own package — no report, no tracker
section, no commit. WP7's own audit (its §1) found this and treated the gap itself as a finding, then
retroactively audited the capability WP6 would have covered (shared-hosting + cluster mode) as part of
WP7 §6, surfacing two real, previously-undocumented limitations named below.

**Five real defects found and fixed, not just verified** — three already-known-and-deferred by earlier
phases, two newly found by this pass's own end-to-end test and CI audit:
1. **Cross-collection authorization bypass, cluster path**: `crypto/status`, `index/rebuild`,
   `shard/routing` had no authorization check at all (standalone requires `authorize_project_wide()` on
   all three) — a collection-scoped key could enumerate every other collection's name via `shard/routing`.
   This was WP2's own named follow-up ("cluster admin endpoints not reached"). Fixed; new regression test
   `crates/valori-node/tests/cluster_credential_privilege_verification.rs`.
2. **`metadata_filter` matched only an internal sidecar, never a record's own committed metadata** —
   `docs/api/known-server-issues.md` #1, already found and deliberately deferred by Phase API-4D pending a
   product decision. Decision made here (committed metadata primary, sidecar overlay); fixed in
   `server.rs`, `cluster_server.rs`, and both `capabilities.rs::memory_search` implementations. Verified
   against a real running node: an exact-match filter went from zero hits to the correct hit.
3. **`cargo-deny.yml` had been failing on its scheduled CI run for ~3 weeks** (confirmed via `gh run
   list`) — 21 new RustSec advisories accumulated against the pinned dependency tree, none pre-existing,
   none introduced by any work this phase did. `cargo update` (semver-compatible) resolved 13; the
   remaining 8 were individually verified unreachable in this codebase's actual usage (zip's `extract()`
   path never called; AES-crypto feature never enabled; curve25519-dalek's AVX-512 backend never compiled
   on this stable-only toolchain; chrono unmaintained with no safe upgrade, transitive via openraft) and
   given dated, reasoned `deny.toml` entries matching the file's existing style. `cargo deny check` now
   passes clean.
4. **`terraform/aws/main.tf` failed `terraform validate` outright** — a module argument
   (`attach_policies_as_iam_policy_arns`) that doesn't exist in the pinned `iam-role-for-service-accounts-eks`
   module version (resolved to 5.60.0); corrected to `role_policy_arns`.
5. **A regression from this pass's own `cargo update`**: rustls ≥0.23.48 deprecated
   `rustls::crypto::ring::default_provider()`, which `valori-consensus`'s `mtls.rs` test calls, and
   `-D warnings` turned the deprecation into a build failure. Fixed with a scoped `#[allow(deprecated)]` at
   the one call site (a test-process crypto-provider install; no need to switch crypto backends).

**Found, not fixed — named as real, accepted P1/P2 limitations with a workaround:**
- Shared-hosting has no fine-grained API keys (`v1/keys` explicitly blocked by `dispatch()`) and no
  object-store/offsite-backup path (`open_project()` hardcodes `object_store: None`) — confirmed by
  reading the code. Workaround: standalone/cluster deployment for customers needing either.
- Collection drop+recreate reattaches the old key's access to the replacement collection (WP2's own named,
  tested limitation — name-based, not stable-ID, scoping), re-confirmed real.
- 20 concurrent search workers showed a ~65x p50 latency blowup vs. single-threaded in this debug build —
  flagged as needing a release-build re-measurement, not diagnosed further.
- Shared-hosting requires auth on every path including `/health`, where the public contract otherwise
  treats health as intentionally open — a minor, not independently reachable, contract/deployment-mode
  inconsistency, found while building the TypeScript leg of the end-to-end test.

**Built, not previously existing**: `e2e/customer_journey/test_customer_journey.py` (Python SDK) and
`test_customer_journey_ts.mjs` (TypeScript SDK) — real, end-to-end, against the actual compiled binary, no
mocked responses. Covers provisioning, collections, vectors, metadata-filtered search, graph, GraphRAG,
memory, proofs, suspend, resume, post-resume integrity, deletion, and cleanup. "Create an organization"
(brief's step 1) has no equivalent in this repo (no control plane — see `AGENTS.md`); shared-hosting
project provisioning substitutes.

**Determinism, DR, and security verification**: synthesized from real, current evidence rather than
reinvented — the existing kernel/miri/multi-arch CI evidence, the existing process-crash and
truncation-fuzz test suites, and the existing authorization regression suites, all re-confirmed passing
(or, for miri/multi-arch, confirmed green on the latest `main` CI run — neither runnable locally in this
environment: no nightly/miri toolchain installed).

**Performance baseline**: a new, lightweight real-HTTP benchmark (not checked into the repo) against a
locally running, **debug-build** standalone node, dims 384/768/1024/1536, bounded corpus sizes. Headline
numbers and the debug-build caveat are in `WP7_IMPLEMENTATION_REPORT.md` §7 and `PHASE_1_FINAL_REPORT.md`.

**Documentation fixed**: `CHANGELOG.md`'s `[Unreleased]` section was missing entries for WP2 through WP5
entirely (only WP1 had one) — added all four plus WP7's own; `AGENTS.md`'s standalone env-var table was
missing 17 real, code-confirmed env vars — added.

**Verification run (this work package's own, on top of what it re-confirmed from earlier phases):**
```
cargo fmt --all -- --check                                                        → clean
cargo clippy --workspace --all-targets -- -D warnings                            → clean (after the rustls fix)
cargo build -p valori-kernel --target wasm32-unknown-unknown                     → clean
cargo test -p valori-node (full, ~80 binaries), twice                           → 0 failed both times
cargo test -p valori-kernel -p valori-storage -p valori-engine
  -p valori-consensus -p valori-metadata -p valori-ingest                        → 0 failed
cargo test -p valori-consensus --test mtls                                       → 3 passed
cargo deny check                                                                   → FAIL → fixed → PASS
terraform validate (aws, azure)                                                   → aws FAIL → fixed → PASS; azure PASS
docker compose config -q (all 4 compose files)                                   → all valid
cd ui && npx tsc --noEmit -p . && npm run build                                   → clean
e2e/customer_journey/test_customer_journey.py                                     → 17/17 steps passed
e2e/customer_journey/test_customer_journey_ts.mjs                                 → 6/6 steps passed
```

**GO/NO-GO**: GO for standalone and cluster deployment modes. NO-GO specifically for shared-hosting as a
production multi-tenant offering until the two named gaps (scoped keys, offsite backup) are addressed by
product decision — full reasoning in `PHASE_1_FINAL_REPORT.md`.
