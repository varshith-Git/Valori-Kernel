# Phase 1 — Final Report: Valori Production Verification and Release Readiness

Covers Work Packages 1 through 7 (Phase 1's full scope as actually executed — WP6 was never run as its
own package; see below). See the [tracker](PHASE_1_IMPLEMENTATION_TRACKER.md) for WP1 and
the [report index](../README.md#production-readiness) for WP2–WP5 and WP7. This file is the one-page answer: what
shipped, what's real, what's missing, and whether to deploy.

## What Phase 1 actually covered

| WP | Scope | Status |
|---|---|---|
| 1 | Acknowledged-write durability | Done — synchronous fsync by default, atomic snapshot publish |
| 2 | Collection/project authorization | Done — enforced on both routers, 2 escalation bugs found and fixed |
| 3 | API contract convergence | Done — 2 silent-field-drop bugs found and fixed on the cluster path |
| 4 | SDK completion (Python async, examples) | Done |
| 5 | Storage, backup, recovery lifecycle | Done — WAL download added, suspend/resume made real |
| 6 | Multi-tenancy and deployment | **Never executed as its own package** — see below |
| 7 | Production verification and release readiness | Done — this report |

**WP6 did not happen.** No report, no tracker section, no commit under that name exists. WP7's own audit
(its §1) found this and treated it as a real finding, not a clerical gap to wave past: the *capability*
WP6 would have covered substantially exists (shared-hosting from WP5, cluster/Raft mode predating this
phase), but it was never independently verified as a unit — and WP7's audit of it surfaced two real,
previously-undocumented limitations (no fine-grained API keys and no offsite backup in shared-hosting
mode — see "What's missing" below). Those are now known and documented; a proper WP6 pass, if the product
decides shared-hosting needs either capability, remains future work.

## What WP7 found and fixed (not just verified)

Running the verification matrix surfaced five real, confirmed defects — three already known and
deliberately deferred by earlier phases, two newly found by this pass's own end-to-end test and CI audit.
All five are fixed, re-tested, and in this commit:

1. **A cross-collection authorization bypass on the cluster path** (`crypto/status`, `index/rebuild`,
   `shard/routing` had no authorization check at all, where standalone requires project-wide scope). A
   key scoped to one collection could enumerate every other collection's name. Fixed; new regression test.
2. **`metadata_filter` returned zero results for the documented, primary way to attach metadata** (insert
   time) — already found and characterized by a prior phase, deliberately left open pending a product
   decision. That decision is made here (committed metadata primary, sidecar overlay) and implemented
   across both routers and the memory-search path. Verified against a real running node, not a mock.
3. **`cargo deny check` — this repo's license/security gate — had been failing on its scheduled CI run for
   roughly three weeks** before this pass. Not a vulnerability introduced by anyone's code: the RustSec
   advisory database accumulated 21 new advisories against the pinned dependency tree. 13 resolved by a
   semver-compatible `cargo update`; the remaining 8 were each individually verified unreachable in this
   codebase's actual usage (not blanket-suppressed) and given dated, reasoned `deny.toml` entries. The gate
   passes clean again.
4. **`terraform/aws/main.tf` could not pass `terraform validate`** — a module argument that doesn't exist
   in the pinned module version. Anyone attempting the documented AWS deployment path would have hit this
   immediately. Fixed.
5. **A regression from this pass's own dependency update** (rustls deprecating a function
   `valori-consensus`'s mTLS test calls, which `-D warnings` turns into a build failure) — found and fixed
   in the same pass it was introduced, not left for CI to discover.

## What's missing — named, not hidden

- **Shared-hosting (the deployment mode closest to multi-tenant SaaS usage) has no fine-grained API keys
  and no offsite backup path.** Both confirmed by reading the code (`dispatch()` blocks `v1/keys` outright;
  `open_project()` hardcodes `object_store: None`), not inferred. Workaround: use standalone or cluster
  deployment for any customer needing either. This is the most significant finding to weigh before
  recommending shared-hosting specifically for production multi-tenant use.
- **Collection name reuse after drop+recreate reattaches the old key's access** — a known, already-tested
  WP2 limitation (name-based, not stable-ID, scoping), re-confirmed real. Workaround: revoke keys before
  dropping a collection whose name will be reused for something logically different.
- **No automatic WAL pruning and no automatic replay-after-restore** — blocked on the same
  snapshot-to-WAL-chain-head-binding gap WP1 deferred, re-confirmed still absent by WP5 and again by this
  pass. The manual primitives (archive, list, download) exist; the automation does not, deliberately, per
  every affected phase's own stated reasoning (the alternative risks double-applying or silently losing
  events).
- **Concurrent read throughput under this debug build degrades sharply** (20 workers → ~65x p50 latency
  vs. single-threaded) — flagged as needing a release-build re-measurement before concluding whether this
  is a real lock-contention problem or a debug-build artifact. Not diagnosed further this pass.
- A consolidated operator troubleshooting/known-limitations document does not exist — everything above is
  real and documented, but scattered across per-phase reports rather than one operator-facing page.

## Verification evidence (not claims)

Every item below was actually run this pass, on this machine, against real code — not asserted:
`cargo fmt`/`clippy` clean workspace-wide; ~80-binary `valori-node` test suite plus `valori-kernel`/
`valori-storage`/`valori-engine`/`valori-consensus`/`valori-metadata`/`valori-ingest`, zero failures, run
twice (before and after this pass's own dependency update); the no_std/wasm kernel boundary still builds
clean; both SDKs' full test suites and coverage checks pass (78/78 contract operations); the UI typechecks
and builds; both cloud Terraform configs validate; all four Docker Compose files validate; a real,
end-to-end customer-journey test against the actual compiled binary, in both Python and TypeScript, covers
provisioning, collections, vectors, metadata-filtered search, graph, GraphRAG, memory, proofs, suspend,
resume, post-resume integrity, deletion, and cleanup; `cargo deny check` passes clean; current CI
confirms miri (kernel UB) and multi-arch determinism are green on `main`.

What was **not** independently re-verified this pass, named rather than assumed: miri locally (no nightly
toolchain available in this environment — substituted with current CI evidence); `helm lint`/`template`
(no helm CLI installed — chart's static YAML files confirmed parseable, templates not rendered); a
release-build performance re-measurement; multi-project concurrent load on one shared worker; object-store
unavailability under live failure injection; cross-architecture execution beyond what CI's own runners
already cover.

## Recommendation: **GO, with scope conditions**

The platform can be deployed from documented instructions for **standalone and cluster (Raft) deployment
modes**: durability, authorization, the API contract, both SDKs, determinism, and disaster recovery are
all verified real, with every limitation in that verification stated above, not implied away. The security
audit found one genuinely exploitable, cross-collection authorization bug — it is fixed and
regression-tested, not merely noted. No other confirmed-exploitable security issue, and no confirmed data
corruption or broken recovery guarantee, remains open.

**NO-GO specifically for shared-hosting as a production multi-tenant offering**, until the product
decides how to handle the two gaps named above (no scoped keys, no offsite backup) — not because
shared-hosting is broken (the E2E test proves its core data-plane and suspend/resume lifecycle work
correctly), but because "multiple customers can independently use the database" is this report's own
Definition of Done, and shared-hosting's customers today share a materially weaker security/durability
posture than standalone or cluster customers get, without any indication to them that this is the case.

Everything else named in "What's missing" is a real, bounded limitation with a stated workaround, not a
blocker — appropriate for a technical-debt register (`WP7_IMPLEMENTATION_REPORT.md` §13), not for holding
up this release.

Stopping after WP7, per the brief. No new feature development or production deployment undertaken without
further approval.
