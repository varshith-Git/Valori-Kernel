# Valori Phase 1 — Safe Single-VM Infrastructure — Implementation Tracker

**Scope of this document:** Work Package 1 (Acknowledged-write durability, including its closeout
follow-ups below) and Work Package 2 (Collection and Project Authorization) — the two work packages
given concrete requirements and acceptance criteria so far. Later work packages (observability, cost,
single-VM deployment topology, etc.) are referenced in the brief's framing but not detailed with
requirements/acceptance criteria, so they are not tracked here yet.

**Baseline:** `VALORI_CURRENT_STATE.md` (Phase 1 audit) + `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md`
(Phase 2 investigation), both already on disk, read-only inputs, not modified by this work.

**Repos touched:** `Valori-Kernel` only. `valori-ui` was not touched — Work Package 1 as specified is
entirely a data-plane (Valori-Kernel) concern; nothing in it names a valori-ui change.

**Pre-existing uncommitted work not touched by this tracker:** `crates/valori-node/src/{api_keys,server,cluster_server}.rs`,
`crates/valori-node/tests/{api_contract,api_keys,api_object_store}.rs`, `crates/valori-storage/src/object_store.rs`,
`docs/{authentication,endpoints}.md` were already modified in the working tree before this task started
(API-key route/collection-scoping work, per `VALORI_CURRENT_STATE.md` §12's note on the uncommitted
diff). This work package does not revert or rely on those changes; it edits different, non-overlapping
regions of `server.rs`/`cluster_server.rs` only where unavoidable (route registration for a new
diagnostic, if added) and otherwise touches other files entirely.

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

A dedicated review of the diff against `INVARIANTS.md`/`.claude/rules/determinism.md` found no I-04 or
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

## Follow-ups (not in this work package's stated scope, named per the brief's "document the blocker"
instruction)

- True group commit (ack waits for the covering fsync) — see 1.2.
- Snapshot-to-WAL-chain-head binding (chain-of-custody across compaction) — see 1.3/A4.
- WAL/event-log compaction (unbounded local disk growth, `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §3
  Risk 2/C3) — not part of WP1's acceptance criteria.
- Fault-injection tests for fsync/WAL-write failure and a real SIGKILL+restart harness — see table above.
