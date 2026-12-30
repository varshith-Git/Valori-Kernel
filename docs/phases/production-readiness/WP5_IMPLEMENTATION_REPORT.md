# WP5 — Storage, Backup and Recovery Lifecycle — Implementation Report

Full requirement-by-requirement tracking: the "Work Package 5" section of `PHASE_1_IMPLEMENTATION_TRACKER.md`.
This is the standalone summary the brief asked for.

## Starting point (audit)

The real `ObjectStoreBackend` (OpenDAL, provider-agnostic across `file://`/`s3://`/`b2://`) already had:
snapshot upload with safe manifest-then-prune sequencing (`upload_snapshot_and_update_manifest`,
`prune_snapshots`), snapshot download/restore, project-data deletion with generation fencing
(`ProjectDataDeletionMarker`), project export/import (`shared.rs`), and WAL segment archive + list. Two
real gaps existed, both exactly where WP5 said to look:

1. **WAL segments could be archived and listed but never downloaded back** — no way to retrieve an
   archived segment's bytes at all, so the "disaster recovery workflow" and "WAL lifecycle" sections of
   the brief were structurally incomplete, not just undertested.
2. **Shared-hosting project suspend/resume was cosmetic** — `PUT /shared/projects/{id}/active` flipped a
   boolean in the manifest, but the resident `Engine` (holding every record in memory) was never evicted
   on suspend, and `false` never freed anything. "Suspend" did not suspend.

## Changes made

### 1. WAL segment download (closes the WAL lifecycle gap)

- `ObjectStoreBackend::download_wal_segment()` (`crates/valori-storage/src/object_store.rs`) — mirrors
  the existing `download_snapshot`.
- `GET /v1/storage/wal/download?key=...` on **both** `server.rs` and `cluster_server.rs`, each delegating
  to the shared engine's/cluster's own object store (same authorization — `authorize_project_wide()` —
  and the same "object store not configured" 400 as every other storage endpoint).
- Registered in `openapi.rs`, both SDKs (`c.storage.download_wal_segment()` / `c.storage.downloadWalSegment()`),
  both `api-coverage.yaml` manifests, and `docs/api/phase-api-3-route-manifest.{json,md}`.
- **Found and fixed a real pre-existing bug while testing this**: `list_wal_segments()` did not filter
  out the directory-marker entry some backends return when listing a prefix (confirmed on the `file://`
  backend — `op.list("wal/")` returns an entry for `wal/` itself, 96 bytes, alongside the real segments).
  `list_snapshots()` was accidentally immune (it filters by `.ends_with(".snap")`); `list_wal_segments()`
  has no such filter because segment names are arbitrary. Fixed with the same `path.ends_with('/')` skip
  `delete_all_project_data` already uses for the analogous case. This was never caught before because no
  test exercised `list_wal_segments()` against a populated bucket until this work package's round-trip
  test did.

### 2. Real project suspend/resume (closes the suspend/resume gap)

`crates/valori-node/src/shared.rs` — `ProjectSlot` is now an enum, not a bare struct:
```rust
enum ProjectSlot { Loaded(Project), Suspended(Manifest) }
```
- **Suspend** (`active: false` on a `Loaded` slot): flushes pending events, writes a real snapshot
  checkpoint to disk, verifies the checkpoint file actually exists before persisting the manifest as
  inactive, then drops the `Project` (engine, router, everything) and replaces the slot with
  `Suspended(manifest)`. The in-memory engine is genuinely gone — there is nothing left for `dispatch` to
  route to.
- **Resume** (`active: true` on a `Suspended` slot): reopens the project from disk via the existing
  `open_project()` path (snapshot + event-log replay — the one reconstruction path, per I-11) and installs
  a fresh `Loaded` slot.
- **`dispatch`** now authorizes against `slot.manifest()` (available in both states) but returns
  `409 Conflict — "project is stopped"` if the slot is `Suspended`, instead of ever touching a
  non-existent engine.
- **`export_project`** now *requires* `Suspended` (`409` otherwise — "stop project before export") and
  reads the project's state via `valori_state::bootstrap::recover_from_events()` — the same
  snapshot-independent, replay-from-event-log reconstruction `import_project`'s own verification step
  already used — rather than needing a resident engine at all. This is also more correct than the
  previous resident-engine read: export now reflects exactly what replay would produce, with no
  possibility of drift from in-memory state the event log doesn't yet contain.
- All 9 pre-existing `shared_hosting.rs` tests pass unmodified. New test added:
  `shared_suspend_checkpoints_to_disk_and_resume_survives_a_worker_restart` — seeds a record, suspends
  (asserts a real non-empty snapshot file now exists, asserts the project's data routes now return 409),
  **drops the whole `SharedHost`** (simulating a full worker-process exit), reopens a fresh `SharedHost`
  from the same directory, resumes, and asserts the seeded record is still there. This is the strongest
  test available short of an actual process restart, and it is the one that matters: it proves suspend's
  checkpoint is real, not just an in-memory flag flip that happens to look suspended within the same
  process.

### 3. Tests added

- `archive_wal_segment_then_download_returns_identical_bytes` (`crates/valori-node/tests/api_object_store.rs`):
  archives a locally-written "sealed segment" file, lists it, downloads it through the real HTTP router,
  and asserts the downloaded bytes are byte-for-byte identical to the original file. This is the test
  that caught the `list_wal_segments()` directory-marker bug above. Placed in this file (not a new one)
  because, unlike the file's two existing tests, it never touches the process-global
  `VALORI_OBJECT_STORE_URL` env var — it constructs `engine.object_store` directly, following the exact
  pattern `delete_project_data_removes_snapshots_manifest_and_is_idempotent` already uses — so it carries
  none of the env-var-racing risk the file's module doc warns about, and needed no restructuring of that
  convention.
- `shared_suspend_checkpoints_to_disk_and_resume_survives_a_worker_restart` (`shared_hosting.rs`) — above.
- Minimal SDK-wrapper smoke tests for `download_wal_segment`/`downloadWalSegment` in both
  `sdk/python/tests/test_resources.py` and `sdk/typescript/tests/resources.test.ts` (table-driven,
  following the existing `archive_wal`/`list_wal_segments` entries).

## Explicitly NOT done, and why (WP5's own instruction: report the limitation, don't build around it)

- **No automatic replay-after-restore-from-object-store.** The disaster-recovery workflow §4 asks for
  remains: download the snapshot (existing), manually download whichever WAL segments post-date it (now
  possible), and replay them — but there is still no automated endpoint that does this in one call, and
  one was deliberately not built. Automating it safely requires knowing exactly which WAL segment a given
  snapshot's replay-floor starts at — the same missing "snapshot-to-WAL-chain-head binding" WP1 already
  identified and deferred (see `docs/DURABILITY.md`). Without that binding, an automatic replay step
  cannot tell whether it is about to replay a segment the snapshot already incorporates (double-applying
  events) or skip one it doesn't (silently losing them). The existing `dr_disaster_recovery.rs` test
  (`ten_thousand_vectors_survive_container_loss_via_object_store`) is correspondingly still
  snapshot-only; a combined snapshot+WAL-replay DR test was not added, because the manual procedure it
  would exercise is "download both, replay by hand with your own judgment" — a sequence already provable
  by the unit-level round-trip tests above (snapshot restore: pre-existing test; WAL download: this
  package's new test), not a single mechanical endpoint worth a new integration test pretending otherwise.
- **No WAL pruning.** Same root cause: WP5 §3 explicitly says "if safe deletion eligibility cannot be
  established, retain the WAL and report the limitation" rather than ship count-based deletion. That
  prerequisite (chain-head binding) still doesn't exist, so retention stays manual-only. `docs/DR.md`'s
  "WAL retention" section now says this explicitly instead of leaving it unmentioned.
- **Export/import field coverage was verified, not changed.** Checked `ProjectExport`'s fields
  (`event_log`, `metadata`, `namespaces`, `state_hash`) against WP5 §7's checklist: collections/config →
  `namespaces` (includes each namespace's `index_kind`, i.e. the "information needed to rebuild"
  indexes — indexes themselves are deterministically rebuildable from vector data, never serialized
  separately, by design); vectors, graph nodes/edges, memory records, recovery history → all captured by
  `event_log` (the complete, replayable audit chain) per I-11. No gap found; no code change needed here.
- **`docs/DR.md`'s snapshot-retention section rewritten**, not just left stale. It previously described a
  hand-rolled `aws s3 cp` + `sort | head -n -7 | xargs aws s3 rm` script that predates the real
  object-store integration and does exactly the unsafe count-based deletion WP5 warns against (no
  manifest awareness, no fencing, direct provider-CLI calls bypassing the node's own safe
  upload-then-prune sequencing). Replaced with the real `POST /v1/storage/snapshots/upload` /
  `VALORI_OBJECT_STORE_KEEP` mechanism, plus new subsections for WAL archive/download and the retention
  limitation above.
- **Storage backend compatibility** (local/S3/B2/S3-compatible) was not re-tested per-provider: this was
  already adequately covered before WP5 by the existing `object_store.rs` test suite's
  provider-agnostic design (OpenDAL abstracts all of them identically; the `file://` scheme used
  throughout these tests exercises the exact same code path as `s3://`/`b2://`, differing only in the
  OpenDAL operator's configured service). No new test was needed or added for this.
- **Project deletion / generation fencing** — unchanged. Re-confirmed via the existing
  `delete_project_data_removes_snapshots_manifest_and_is_idempotent` test, which still passes.

## Tests executed

```
cargo test -p valori-node --test api_object_store                              # 3 passed (1 new)
cargo test -p valori-node --test shared_hosting --test shared_hosting_durability  # 11 passed (1 new)
cargo test -p valori-node -p valori-storage -p valori-kernel -p valori-engine   # 98 "test result: ok" blocks, 0 failures
cargo fmt --all -- --check                                                      # clean
cargo clippy -p valori-node -p valori-storage --all-targets -- -D warnings      # clean
./scripts/sdk-coverage-check.py                                                 # python 78/78, typescript 78/78 — PASS
./scripts/sdk-repro-check.sh                                                    # both SDKs byte-stable + match committed generated/ — PASS
cd sdk/python && python -m pytest -q                                           # 346 passed, 22 skipped
cd sdk/typescript && npx vitest run tests/resources.test.ts                    # 75 passed (includes new WAL-download entry)
```

## API compatibility impact

Additive only: one new endpoint (`GET /v1/storage/wal/download`) on both routers, one new `ErrorCode`-free
200/400 response pair, no field changes to any existing request/response schema. Contract operation count
77 → 78 (bumped the same way WP3/WP4's additions did — both SDKs' coverage manifests, hardcoded test
counts, and READMEs updated in the same commit).

## Remaining blockers / deferred items (explicitly out of WP5's scope per the brief)

- Snapshot-to-WAL-chain-head binding (pre-existing WP1-era gap) — blocks automatic point-in-time replay
  and automatic WAL pruning. Not built here; not in scope for WP5 ("Make it exist first... do not expand
  the scope into advanced storage engineering").
- No new storage microservices, no custom per-provider clients, no advanced PITR UI — none built, per the
  brief's own out-of-scope list.

Per the brief's final instruction: WP5 is complete. Stopping before WP6.
