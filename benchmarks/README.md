# Valori benchmark suite

Built in direct response to the 2026-06-12 review (Mayur, Rahul). Three asks, three answers:

| Ask from the meeting | Where it's answered |
|---|---|
| "Separate the variables — fixed-point vs float, and vector-only vs vector+graph" (Rahul, Mayur) | Three-arm design below; A vs B isolates the math, B vs C isolates the graph |
| "Prioritize difficult multi-statement questions" (aligned decision) | 6 single-hop controls vs 6 cross-document multi-statement questions, gold-labeled |
| "Show me a concrete example where float error causes a wrong result, not minor variance" (Mayur) | Section 3 of RESULTS.md — a ranking flip caused purely by summation order |

## Benchmark scripts

| Script | What it measures | Run it |
|---|---|---|
| [`local_perf.py`](local_perf.py) | Insert throughput, search latency, index comparison, snapshot — up to 1M records, no server required | `python3 benchmarks/local_perf.py --million` |
| [`live_local_db_comparison.py`](live_local_db_comparison.py) | Public BEIR SciFact retrieval quality with same MiniLM vectors; compares pure vector retrieval to Valori HTTP GraphRAG relation expansion | `python benchmarks/live_local_db_comparison.py --dbs faiss valori-http --queries 100 --docs 300 --k 3 --valori-url http://127.0.0.1:3307` |
| [`run_benchmark.py`](run_benchmark.py) | Three-arm RAG quality (float32 vs Q16.16 vs Q16.16+graph) | `python3 benchmarks/run_benchmark.py` |
| [`multi_arch_hash.py`](multi_arch_hash.py) | Identical BLAKE3 state hash across CPU architectures | `python3 benchmarks/multi_arch_hash.py --url http://localhost:3000` |
| [`q16_precision.py`](q16_precision.py) | Recall@10 of Q16.16 vs float32 ground truth at 384/768/1536/3072 dims | `python3 benchmarks/q16_precision.py --dim 384 [--st] [--openai]` |
| [`http_ab_bench.sh`](http_ab_bench.sh) | Concurrent HTTP throughput/latency for one compiled `valori-node` binary (search/insert, concurrency 1/8/32, plus concurrent `/metrics` scraping) — uses `ab` (Apache Bench), no Python FFI extension needed | `./benchmarks/http_ab_bench.sh target/release/valori-node 3301 mybuild /tmp/bench_out` — see the script's own header for a before/after-branch comparison recipe |

### live_local_db_comparison.py — public retrieval quality

This script downloads the public BEIR SciFact dataset, embeds papers and claims
once with `sentence-transformers/all-MiniLM-L6-v2`, and caches the vectors under
`benchmarks/public-data/scifact/`. Hosted/API-only systems are deliberately
excluded from local runs.

The recorded live run in `LIVE_LOCAL_RESULTS.json` used 300 evidence-preserving
documents, 100 claims, 72 public claim-to-evidence edges, and `k=3`:

- FAISS vector-only: Recall `0.7857`, NDCG `0.7745`, complete context `0.76`.
- Valori HTTP vector-only: identical retrieval quality to FAISS.
- Valori HTTP vector+graph: Recall `0.9035`, NDCG `0.8735`, complete context
  `0.89`, with event-log state hash
  `9a21caf3162921ee998a225714c9f0bf96a6e0b60c2be1a2efd51834175c9a7a`.

**Phase B1.1** added a `--out` flag (so a run never overwrites another run's
JSON), `Recall@3/5/10` and `nDCG@3/5/10` computed together from one ranked
list per query, `mrr_at_10`, latency `mean`/`p50`/`p95`/`p99` (previously
mean-only), an `ingestion` block (documents/vectors/edges inserted, duration),
and a `meta` block (git commit, node version, timestamp, dataset/embedding/
index/GraphRAG config, `graph_source`). `validate_ab()` asserts data/math
invariants only (recall monotonicity, `[0,1]` ranges, latency percentile
ordering, matching query-id sets across arms) — it deliberately does not
assert nDCG monotonicity (nDCG's ideal-DCG denominator changes with the
cutoff, so it isn't guaranteed monotonic in `k`) or that the graph arm beats
the vector arm (a regression is a valid result, not a benchmark failure). The
frozen run is recorded in `LIVE_LOCAL_RESULTS_B1_1.json` (the original
`LIVE_LOCAL_RESULTS.json` above is untouched) — see
[phase-B1.1-multi-k-metrics-baseline.md](../docs/phases/phase-B1.1-multi-k-metrics-baseline.md)
for the full A/B table.

**Phase B1.2** added a third arm, `--dbs valori-http-autokg` (run alongside
`valori-http` in the same invocation -- recovery math needs A and B present).
It automatically constructs a graph from the same raw SciFact text using a
non-LLM `SpacyEntityRelationExtractor` (`benchmarks/autokg_extract.py`,
subclasses `neo4j_graphrag`'s `EntityRelationExtractor` interface -- no LLM
credential, no API cost, fully offline) and `benchmarks/autokg_adapter.py`
(collapses the extracted graph's shared-entity mentions into direct
claim<->document edges, matching the oracle graph's shape so GraphRAG's fixed
`depth=1` stays comparable). Reports the same metrics as B1.1 for arm C, plus
`Recovery = (C-A)/(B-A)` per metric (`"N/A"` when the oracle itself didn't
improve on vector-only) and a graph-quality precision/recall/F1 against
SciFact's hidden evidence edges. Frozen result: `LIVE_LOCAL_RESULTS_B1_2.json`
+ `public-data/scifact/auto_kg_graph_b1_2.json` (the full extracted graph) --
see [phase-B1.2-auto-kg-benchmark.md](../docs/phases/phase-B1.2-auto-kg-benchmark.md).

### local_perf.py — usage

```bash
# Standard run (up to 50K records, ~2 min):
python3 benchmarks/local_perf.py

# Quick run (10K max, ~30 sec):
python3 benchmarks/local_perf.py --quick

# Full 1 million record run (~10–15 min):
python3 benchmarks/local_perf.py --million

# Save results as markdown:
python3 benchmarks/local_perf.py --million --out benchmarks/RESULTS_1M.md
```

**Prerequisites** — install the release wheel first (unoptimized dev build gives 10–30× slower numbers):

```bash
cd crates/valori-ffi
maturin build --release
pip install ../../target/wheels/valoricore_ffi-*.whl --force-reinstall
pip install -e python/   # SDK wrapper
```

```bash
# Quick start — run all three against a local node (dim=384)
docker run --rm -d -p 3000:3000 -e VALORI_DIM=384 -e VALORI_MAX_RECORDS=2000 valori-node:latest
python3 benchmarks/run_benchmark.py
python3 benchmarks/multi_arch_hash.py
python3 benchmarks/q16_precision.py --dim 384
```

No network needed. Model: `all-MiniLM-L6-v2` (same as the meeting demo), 384-dim, local.

## Design

### Three arms — variables isolated

| Arm | Math | Retrieval | What it represents |
|---|---|---|---|
| A | float32 | vector-only, brute-force cosine | the Pinecone/Qdrant class. Brute-force is *deliberate*: it's the exact dot-product math those engines run, with no ANN/index/network noise for anyone to attribute results to |
| B | Q16.16 fixed point (Valori kernel) | vector-only | changes ONE variable vs A: the arithmetic |
| C | Q16.16 fixed point (Valori kernel) | vector + built-in graph | changes ONE variable vs B: the graph |

All three arms receive **bit-identical embeddings** from a shared cache — the only differences are the ones under test.

### Corpus

10 fictional documents from "Meridian Capital" (incident report, trade blotter, risk policy,
compliance memo, engineering postmortem, client onboarding, committee minutes, staffing,
systems inventory, audit findings) — 23 chunks, 10 entities. Facts are deliberately spread
across documents so multi-statement questions cannot be answered from any single chunk.
Gold labels are the set of chunks required for a *complete* answer.

### Metrics

- **Recall@5** — fraction of gold chunks in the top 5.
- **Complete-context rate** — % of questions where *all* gold chunks are in the top 5.
  This is the metric that matters for multi-statement questions: an LLM answering from
  partial context produces a confident half-answer.

### Hybrid retrieval — the exact mechanism (Rahul's question)

How does the system decide which edges matter? One fixed formula, no per-question tuning:

```
score(chunk) = cosine(query, chunk) + 0.08 × min(paths, 3)
```

`paths` counts distinct graph connections from the candidate chunk to the top-3 vector
**entry points**, read from the kernel graph (`get_edges`):

- **+1 per shared Concept node** — the candidate co-mentions an entity with an entry chunk
  (`Chunk —Mentions→ Concept ←Mentions— Chunk`)
- **+1 for same document** — sibling chunk of an entry (`Chunk —RefersTo→ Document`)
- **+1 if the candidate is itself an entry** — its own retrieval is a path

So edge *kinds* are not weighted by guesswork; relevance is decided by **how many
independent routes** connect a candidate to what the vector search already trusts.
One shared entity is weak evidence; three independent connections is strong evidence.

#### Worked example (from the actual run)

Question: *"Which client's orders could have been affected by the March order routing
incident, and why?"* — note it names **no client, no desk, no incident ID**.

- Pure vector search (arms A and B): the answer chunk "position reports for desk EU-7
  were misstated" ranks **#13** — its wording shares almost nothing with the question.
  Result: incomplete context (50% recall).
- Hybrid (arm C): entry points are the failover postmortem, the incident summary, and
  the ACME routing chunk. The "EU-7 misstated" chunk connects by **3 paths** —
  shared Concept `INC-2207`, shared Concept `EU-7` (which the ACME chunk also mentions),
  and same-document sibling of an entry. Bonus +0.24 lifts it from #13 into the top 5.
  Result: complete context (100%), assembled across three documents.

The graph contributed exactly what vectors cannot: *relationship* evidence
("ACME routes through EU-7; EU-7 was misreported") when *similarity* evidence is absent.

## Honest limitations (say these before they're asked)

- The corpus is small and synthetic. The claim demonstrated is *mechanistic* (graph
  paths recover cross-document context that cosine similarity misses by construction),
  not a leaderboard claim. Scaling to a public benchmark (e.g. MultiHop-RAG) is the
  natural next step.
- The ranking-flip example in section 3 is a constructed near-tie (true gap ~1e-9,
  below float32 reduction noise at 384 dims). On a 23-chunk corpus natural near-ties
  are rare; at 10M+ vectors they are a statistical certainty. The measured fact that
  **100% of query-document scores differ at the bit level across summation orders** is
  from the real corpus, unconstructed.
- Arm A uses brute-force cosine rather than a live Pinecone index. This is a *stronger*
  baseline than Pinecone for quality (exact search beats ANN) and removes every
  confounder Pinecone's infra would introduce. A live-Pinecone arm can be added with an
  API key; it can only do worse than arm A on recall.
- Arm C's formula (0.08 × ≤3 paths) was fixed once, globally — but it was chosen while
  looking at this corpus. Validation on held-out questions is required before quoting
  the numbers outside the team.
