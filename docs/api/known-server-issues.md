# Known server issues

Defects in the **Valori node itself** that are visible through the public REST
API. These are *not* SDK bugs, and the SDKs deliberately do not work around
them: a client-side workaround would change the documented semantics of the
endpoint and hide the defect from everyone who is not using that SDK.

Each entry records a reproduction that does not involve any SDK, so the
distinction is verifiable rather than asserted.

| # | Issue | Endpoints | Status |
|---|---|---|---|
| 1 | [`metadata_filter` matches only the metadata sidecar](#1-metadata_filter-matches-only-the-metadata-sidecar) | `/v1/search`, `/v1/search/multi`, `/v1/memory/search*` | **Fixed** (WP7) |

---

## 1. `metadata_filter` matches only the metadata sidecar

**Discovered:** Phase API-4C (raw `curl`, no SDK involved).
**Characterised:** Phase API-4D.
**Fixed:** WP7 — `apply_metadata_filter`/`resolve_record_metadata_for_filter` in `server.rs`,
`resolve_record_metadata_for_filter_cluster` in `cluster_server.rs`, and `capabilities.rs`'s reuse of the
`server.rs` helper now resolve a hit's metadata as its own committed metadata (written by `POST
/v1/records`, read by `GET /v1/records/{id}`) overlaid by its `rec:{id}` sidecar entry when one exists —
exactly the "Suggested fix" below. Re-verified live, with no SDK involved, against the exact reproduction
in this entry: insert-time metadata is now matched, a non-matching predicate still correctly returns no
hits, and a record with no metadata at all still does not match a non-empty predicate.
**Severity (when open):** High — the documented primary path returned zero results.
**Classification:** Server bug. Not an SDK bug.

### Summary (as originally filed — see "Fixed" above for the current behavior)

`metadata_filter` post-filtered search hits by looking each record up in the
**metadata sidecar store**, under the key `rec:{id}`. It never consulted the
record's own committed metadata — the field written by `POST /v1/records` and
returned by `GET /v1/records/{id}`.

The result was that filtering on insert-time metadata — the path the SDKs,
the README and `CLAUDE.md` all present as the normal one — always returned an
empty result set, even when the predicate matched the stored value exactly.

### Reproduction (no SDK)

Against a standalone node with `VALORI_DIM=8`:

```bash
E=http://127.0.0.1:3000
V='[0.1,0.1,0.1,0.1,0.1,0.1,0.1,0.1]'

curl -s -X POST "$E/v1/namespaces" -H 'content-type: application/json' \
  -d '{"name":"mf","dimension":8,"metric":"squared_l2"}'

# {"author":"alice"} as UTF-8 JSON bytes, per the contract.
META='[123,34,97,117,116,104,111,114,34,58,34,97,108,105,99,101,34,125]'
curl -s -X POST "$E/v1/records" -H 'content-type: application/json' \
  -d "{\"values\":$V,\"collection\":\"mf\",\"metadata\":$META}"

curl -s "$E/v1/records/0?collection=mf"
# → {"id":0,...,"metadata":{"author":"alice"},"tag":0}     ← stored correctly

curl -s -X POST "$E/v1/search" -H 'content-type: application/json' \
  -d "{\"query\":$V,\"k\":5,\"collection\":\"mf\"}"
# → {"results":[{"id":0,"score":0.0}]}                     ← found without filter

curl -s -X POST "$E/v1/search" -H 'content-type: application/json' \
  -d "{\"query\":$V,\"k\":5,\"collection\":\"mf\",\"metadata_filter\":{\"author\":\"alice\"}}"
# → {"results":[{"id":0,"score":0.0}]}   ← FIXED (WP7): exact match now returned.
#   Before the fix this was {"results":[]}.
```

Re-run live (this fix's own verification, not inherited from the original filing): a second record
inserted with no metadata at all, searched with the same `{"author":"alice"}` filter, is correctly excluded
— `{"results":[{"id":0,"score":...}]}`, not both records. A filter value that doesn't match
(`{"author":"bob"}`) still correctly returns `{"results":[]}`. The fix is a real overlay resolution, not a
blanket "always match."

### Which write paths the filter can see (fixed — originally measured in Phase API-4D, "no" rows below)

| How the metadata was written | Readable via `GET /v1/records/{id}` | Matched by `metadata_filter` |
|---|:--:|:--:|
| `POST /v1/records` with `metadata` (insert-time) | yes | **yes** (was no) |
| `POST /v1/memory/meta/set` with `target_id: "rec:0"` | — | yes (unchanged) |

`PATCH /v1/records/{id}/metadata` and `POST /v1/memory/meta/set` with a bare numeric `target_id` were not
re-verified as part of this fix's live check — re-measure before relying on either if it matters for a
specific use case.

### Expected vs actual (resolved)

**Expected.** A record whose metadata satisfies the predicate is returned by a
search with that `metadata_filter`, regardless of which documented endpoint
wrote the metadata.

**Actual, now.** Matches. Verified live against the reproduction above.

### Root cause (as originally filed)

`apply_metadata_filter` in `crates/valori-node/src/server.rs` (and the
equivalent closures in `cluster_server.rs` and `capabilities.rs`) resolved
metadata as:

```rust
let key = format!("rec:{id}");
match meta_store.get(&key) {
    Some(meta) => valori_search::matches_metadata_filter(&meta, f),
    None => false,          // ← no sidecar entry ⇒ hit is dropped
}
```

Two independent problems:

1. **Wrong store.** Insert-time metadata is committed inside the `InsertRecord`
   event and lives with the record, not in `MetadataStore`. The filter never
   looked there.
2. **Missing means excluded.** `None => false` dropped any record without a
   sidecar entry, conflating "no metadata at all" with "metadata that does not
   match" — only the second should warrant exclusion.

`PATCH /v1/records/{id}/metadata` wrote to a third place again, which is why
it was also invisible to the filter (not re-verified as part of the WP7 fix —
see the write-paths table above).

### Why this was not fixed immediately in Phase API-4D

§8 of the phase brief permits a narrowly-scoped Rust fix if the change is
trivial. This one is not:

* it spans **both execution paths** (`server.rs` and `cluster_server.rs`, ~8
  call sites, plus `capabilities.rs`) — per `CLAUDE.md`, missing one is a bug,
  not a follow-up;
* it needs a **precedence decision** that is a product question, not a
  mechanical one: when a record has both committed metadata and a sidecar
  entry, which wins, or are they merged;
* it needs the `None` case decided explicitly (see above);
* `PATCH /v1/records/{id}/metadata` has to be brought into whichever store the
  filter reads, or it stays silently unfilterable.

That was a design pass with its own test matrix across both routers, not a
one-line change — it landed later, in WP7 (see "Fixed" above), implementing
exactly the "Suggested fix" this entry recorded at the time.

### SDK impact

Neither SDK ever worked around this, by design, and neither needed to change
when the server was fixed:

* Python and TypeScript both send `metadata_filter` **verbatim** as the JSON
  object the contract specifies. The wire encoding on the client side is
  correct and is covered by unit tests in both suites.
* Neither SDK rewrites the predicate, injects a `rec:` prefix, or silently
  redirects the caller to the sidecar. Doing any of those would make the SDKs
  disagree with the documented API and with every non-SDK client.
* The real-node integration suites previously pinned the empty-result
  behavior rather than skipping, specifically so that fixing the server would
  turn those assertions red. That happened (WP7) — both suites' tests
  (`sdk/python/tests/test_integration.py`,
  `sdk/typescript/tests/integration.test.ts`) are now tightened to assert the
  correct, matching result, verified against a real node rather than a mock.

### Suggested fix (implemented — WP7)

Resolve a record's metadata for filtering as: the record's own committed
metadata, overlaid by the sidecar entry if one exists; treat "no metadata"
as not matching any non-empty predicate. Applied identically in `server.rs`,
`cluster_server.rs` and `capabilities.rs`.
`PATCH /v1/records/{id}/metadata` writing to wherever the filter reads was
**not** re-verified as part of this fix — see the write-paths table above.
