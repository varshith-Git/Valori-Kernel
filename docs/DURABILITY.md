# Durability and recovery semantics

This document states precisely what a successful write response means in Valori-Kernel, for each
deployment mode and each failure class. It was written as part of Phase 1 Work Package 1
("acknowledged-write durability") — see [implementation tracker](phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md) for what changed and why.

**Scope note:** this covers local durability (does an acknowledged write survive a crash on the host
it was written to) only. Offsite disaster recovery (object-storage-backed restore to a different host)
is a separate concern — see `docs/DR.md`.

## Standalone (single node, no Raft)

### What "committed" means

`POST`-ing a mutation (insert, delete, graph edge, collection create/drop, memory upsert/consolidate,
etc.) and receiving a successful response means: the event has been applied to the in-memory
`KernelState` **and** fsynced to the on-disk event log (`events.log`), in that order, before the HTTP
response is sent. This is `EventCommitter::commit_event_ns`'s default behavior
(`DEFAULT_FLUSH_EVERY = 1` — every commit triggers its own fsync). Batch inserts
(`commit_batch_ns`) always fsync the whole batch directly; this was already true before Phase 1 WP1 and
is unchanged.

An operator can opt out of this default via `VALORI_WAL_FLUSH_EVERY=N` (N > 1), which buffers up to N
single-event commits per fsync for higher throughput at the cost of a bounded durability window — see
"Opt-in batching" below. Absent this env var, every acknowledged write is durable before the client sees
`200 OK`.

### Failure classes

| Failure | Outcome for an acknowledged write (default config) |
|---|---|
| **Process crash** (panic, OOM-kill, `kill -9`) | Safe. The write was fsynced before the response was sent; the fsync'd bytes are on the OS page cache's way to disk and survive the process disappearing. |
| **Container crash/restart** (Docker OOM, `docker kill`) | Same as process crash — the container's filesystem is (for any correctly configured deployment) a bind-mount or named volume backed by the host's real disk; killing the container does not touch already-fsynced bytes. |
| **OS crash / kernel panic** | Safe, with the standard caveat of any fsync-based system: `fsync()` only guarantees the data has been handed to the storage device's write path per the OS/filesystem's own durability contract. A write acknowledged by `fsync()` is as durable as the underlying block device's own write-barrier/cache-flush behavior — Valori does not (and cannot, from user space) add guarantees beyond what the OS and disk provide. |
| **Host power failure** | Same caveat as above — this is the scenario `fsync()` exists for, and is the one this Phase 1 fix specifically addresses (previously, up to 63 buffered writes per crash could be lost; now, by default, a successful response is never sent before the fsync completes). |
| **Local disk loss** (drive failure, filesystem corruption) | **Not protected.** fsync durability only protects against process/OS/power-loss scenarios on an otherwise-intact disk. If the disk holding `events.log`/`snapshot.bin` is physically destroyed or its filesystem is corrupted beyond recovery, every write — acknowledged or not — is gone unless object storage was separately configured (`VALORI_OBJECT_STORE_URL`) and an upload had already completed for that data. Local fsync is not a backup. |
| **Complete VM loss** (instance terminated, volume deleted) | **Not protected**, for the same reason as local disk loss — this is explicitly a disaster-recovery concern, not a durability-ack concern. See `docs/DR.md` for the snapshot/WAL-to-object-storage story, and note its own documented limitation: restore today is snapshot-granularity only (no automatic WAL-tail replay on restore), so writes since the last scheduled backup are lost even with object storage configured. |

### Opt-in batching (`VALORI_WAL_FLUSH_EVERY`) — weaker guarantee, by design, never for Cloud

Setting this env var to N > 1 buffers up to N single-event commits before fsyncing, trading durability
for throughput. **This is explicitly a weaker durability mode than the default — never describe a
batched acknowledgement as "durably committed."** `CommitResult::Committed`'s own doc comment states
this precisely: under the default it's only ever returned after the covering fsync, but under this
opt-in it can be returned for an event still sitting in the write buffer. Concretely, under this mode:
- A write can be acknowledged `Ok(Committed)` before it is durably on disk — the exact gap WP1's default
  closes. An operator who sets this explicitly understands they are making this trade.
- A **1-second background flush backstop** (`main.rs`) bounds how long a buffered write can remain
  unflushed: even under a sustained batching window, no acknowledged write is exposed for longer than
  ~1 second before this backstop forces a flush. The backstop task is only spawned at all when this env
  var is actually set above 1 — under the default it would be a pure no-op write-lock acquisition every
  tick, so it isn't started.
- This is **not** the same guarantee as group commit (ack-waits-for-flush) — see
  `docs/phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md` §1.2 for why that was not built in this work package.
- The node logs a loud `tracing::warn!` at startup if this is set above 1, specifically because it's the
  kind of setting that's easy to copy into a deployment without re-reading why it exists.

**Valori Cloud must never set this.** This repository has no SaaS control plane (that's the separate
`valori-ui` repo), so nothing here can enforce that at the infrastructure level — but structurally, every
deployment path this repo *does* control is already safe regardless of this env var:
- Shared-worker ("free tier") hosting ignores it entirely — see below.
- A dedicated/Docker-provisioned customer project is just a standalone node with whatever env vars the
  provisioner injects; as long as `valori-ui`'s provisioner never sets `VALORI_WAL_FLUSH_EVERY`, the node
  defaults to synchronous. This is a cross-repo operational requirement, not something this repo's code
  can check — if a future provisioner change in `valori-ui` ever sets this for a customer-facing
  deployment, the startup warning above is the only guardrail this repo can offer.

### Shared-worker hosting (`VALORI_SHARED_ROOT`) — structurally immune, not just configured safely

Shared-worker projects **cannot inherit a weaker durability setting from `VALORI_WAL_FLUSH_EVERY` even if
it's set in the process environment** — `shared.rs::open_project` builds each project's `EngineConfig`
directly from the project manifest, never from `NodeConfig`/the process environment, and then explicitly
calls `.with_flush_every(1)` on the resulting `EventCommitter` regardless. It also flushes+fsyncs after
every dispatched HTTP request (`shared.rs::dispatch`). This was already true before WP1 and remains the
strictest mode in the system. `shared_hosting_durability.rs`'s
`shared_worker_projects_ignore_wal_flush_every_and_stay_synchronous` test proves this end-to-end: it sets
`VALORI_WAL_FLUSH_EVERY=1000` in the process environment and confirms a handful of single-event writes
are still durable on disk with no explicit flush.

### Snapshots

`save_snapshot` publishes atomically: it writes to a uniquely-named sibling temp file (process id + a
per-process counter, not a fixed `.tmp` suffix), fsyncs it, then renames it over the target path. A crash
or error partway through a snapshot write can never destroy the previously published, valid snapshot —
only the temp file is left corrupt, and it's discarded.

A bare atomic rename only prevents *corruption*, not *regression*: two calls racing on the same target
could still legitimately finish in a different order than they started (the call that captured an OLDER
state might simply be slower to write/fsync). `Engine::snapshot_publish_version` — a per-process watermark
of the highest `KernelState::version()` (a monotonic counter bumped on every applied event, independent
of persistence mode) ever published to a given engine's snapshot path — is checked immediately before
every rename; a call whose captured version is older than the watermark skips its rename entirely (not an
error — the live state itself is unaffected, only this particular stale file write is discarded) rather
than regressing the already-published snapshot. This is per-process only, not cross-process/cross-restart
— sufficient here because every deployment mode this repo supports has at most one writer process per
snapshot path.

Every production call site that calls `save_snapshot` first calls `flush_pending_events()` under the
*same* lock acquisition (not a separate one taken and released first) — the periodic auto-snapshot task,
the manual `POST /v1/snapshot` handler (`capabilities.rs`), and the graceful-shutdown handler all do this
now. This keeps the WAL on disk always at least as complete as any snapshot taken from the same live
state, which removes the possibility of `try_recover`'s event-log-first priority silently regressing past
mutations a snapshot had already captured. The embedded/FFI path (`valori-ffi`) already did this before
WP1 and was unaffected by this fix.

The best-effort parent-directory `fsync` after the rename (belt-and-suspenders for the directory-entry
update's own durability on power loss, the standard WAL/durable-rename pattern) logs a `tracing::warn!`
on failure rather than failing the whole snapshot save — the snapshot's actual content is already fsynced
and renamed by that point, so failing the call over this best-effort step would be a worse regression
than just logging it.

**Remaining limitation, not addressed in this work package** (named, not silently dropped): binding a
snapshot to the specific WAL chain-head it was taken at, so that compacting WAL segments older than a
snapshot remains provably chain-of-custody-verifiable from genesis. This is a snapshot *format* change
(new field, version bump, `tests/format.rs` update) and is out of scope for a durability-ack fix. In its
absence, the system still fails safely: WAL compaction isn't implemented at all (a separate, named gap —
see `docs/phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md`'s Follow-ups), so there is no code path today that could produce
an unsupported snapshot/WAL-tail combination from a compacted log; `try_recover` either replays a
complete event log from genesis, loads a snapshot with no event log present, or starts fresh — a
corrupted or truncated WAL (per the existing, unmodified-by-this-work-package WAL-corruption detection in
`event_log.rs`/`valori-verify`) is rejected, not silently accepted as if it were complete.

## Cluster (Raft) mode

**Unaffected by this work package — confirmed already durable by a different, independent mechanism.**
The Raft log store (`valori-consensus::log_store_redb`) fsyncs before a leader responds to a client
write, and the per-shard audit log write in `ValoriStateMachine::apply()` fsyncs per event (unlike the
standalone `EventCommitter`, which is what this work package changed). A write acknowledged by the
cluster path was already durably committed to the Raft log — and replicated to a quorum of peers — before
the client saw a response, both before and after WP1.

Cluster-mode caveats that are **not** changed by this document and remain real, separately-tracked gaps
(see `VALORI_STRATEGIC_DISCOVERY_PHASE_2.md` §3): API keys and the crypto-shred vault are not
Raft-replicated, and `NamespaceConfig` is excluded from the hashed state. Neither is a Work-Package-1
concern.

## What this work package did not change

- WAL/event-log compaction (unbounded local disk growth) — out of WP1's stated scope.
- Group commit with deferred acknowledgement — deferred, see `docs/phases/production-readiness/PHASE_1_IMPLEMENTATION_TRACKER.md` §1.2.
- Snapshot-to-chain-head binding — deferred, see above.
- Anything on the cluster/Raft write path — already durable, confirmed unaffected.
