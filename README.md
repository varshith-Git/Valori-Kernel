<div align="center">

# [![Valori](assets/readme/valori.png)](https://valori.systems)

**An open-source vector and graph database for reproducible retrieval.**

[![CI](https://github.com/varshith-Git/Valori-Kernel/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/varshith-Git/Valori-Kernel/actions/workflows/ci.yml)
[![Rust kernel](https://img.shields.io/badge/Rust-193D5E?logo=rust&logoColor=white)](crates/valori-kernel/README.md)
[![Python SDK](https://img.shields.io/badge/Python-285681?logo=python&logoColor=white)](sdk/python/README.md)
[![TypeScript SDK](https://img.shields.io/badge/TypeScript-2867A8?logo=typescript&logoColor=white)](sdk/typescript/README.md)
[![Docker](https://img.shields.io/badge/Docker-125A8C?logo=docker&logoColor=white)](docker-compose.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-236960)](#license)
[![arXiv](https://img.shields.io/badge/arXiv-2512.22280-b31b1b)](https://arxiv.org/abs/2512.22280)

[Quickstart](#quickstart) · [Clients](#clients) · [Documentation](docs/README.md) · [Benchmarks](#benchmarks) · [Community](#community) · [Valori Cloud](https://valori.systems/docs/quickstart)

</div>

Valori stores vectors and their relationships in a single Rust database. Find a passage by similarity, follow a link to its source, or replay the query against an earlier database state.

## Quickstart

Run a local node and search two help articles. You need **Docker** and **curl 7.82+**. The vectors are small enough to check by hand, so you can run the example without an embedding model or an account.

### 1. Start a local node

```bash
docker run -d --rm --name valori-demo -p 127.0.0.1:3000:3000 \
  ghcr.io/varshith-git/valori-kernel/valori-node:main

url=http://127.0.0.1:3000
curl -fsS --retry 10 --retry-all-errors --retry-delay 1 "$url/health"
```

This [rolling build](.github/workflows/docker-publish.yml) runs on localhost without authentication. Stopping the container discards the demo data. See [deployment settings](docs/DEPLOYMENT.md) to keep data between runs.

### 2. Create a collection and insert two articles

Run these commands in the same shell. Each insert returns a record ID and a receipt.

```bash
curl -fsS -w '\n' "$url/v1/namespaces" \
  --json '{"name":"help","dimension":3,"metric":"squared_l2"}'

curl -fsS -w '\n' "$url/v1/records" \
  --json '{"collection":"help","values":[1,0,0],"text":"Reset your password"}'

curl -fsS -w '\n' "$url/v1/records" \
  --json '{"collection":"help","values":[0,1,0],"text":"Verify account ownership"}'
```

### 3. Find the closest article

```bash
curl -fsS "$url/v1/search" \
  --json '{"collection":"help","query":[0.75,0.25,0],"k":2}'
```

On a fresh node, the first match is the password reset article (ID `0`).

```json
{
  "results": [
    {"id": 0, "score": 0.125},
    {"id": 1, "score": 1.125}
  ]
}
```

With `squared_l2`, smaller scores mean closer matches. For the first article, the squared distance is `0.25² + 0.25² = 0.125`. In your application, use the same embedding model for the articles and the query.

### 4. Check the database state

```bash
curl -fsS "$url/v1/proof/state"
```

Compare `final_state_hash` with `receipt.new_root` from the second insert. They should match if no other writes occurred. A search reads the state without changing it.

This BLAKE3 hash covers the whole project. To verify a saved event log offline, replay it with [`valori-verify`](crates/valori-verify/README.md) and compare the result with a hash saved at the same point in time.

## GraphRAG

Suppose the password reset guide refers to the identity verification policy. With `k=1`, vector search finds only the guide. Link the two articles and a support agent can use `POST /v1/graphrag` to retrieve the guide and its policy in one request.

![Vector search finds the password reset guide. One RefersTo edge leads to the account verification policy.](assets/readme/graphrag.svg)

<details>
<summary><strong>Try it in Python with the two articles above</strong></summary>

Run `python -m pip install valori-client`, then run this example once against the demo node.

```python
from valori import ValoriClient

DOCUMENT = 5   # NodeKind.Document
REFERS_TO = 5  # EdgeKind.RefersTo
query = [0.75, 0.25, 0]

with ValoriClient(endpoint="http://127.0.0.1:3000") as client:
    articles = client.collection("help")
    guide, policy = articles.search(query, k=2).results

    source = articles.graph.create_node(DOCUMENT, record_id=guide.id)
    target = articles.graph.create_node(DOCUMENT, record_id=policy.id)
    articles.graph.create_edge(source.node_id, target.node_id, REFERS_TO)

    context = articles.graphrag(query, retrieval_k=1, depth=1, final_k=2)
    print(context.subgraph.edges)
```

The query starts from one vector match and follows one graph hop. The returned edge should point from the guide to the policy. The [node and edge types](crates/valori-core/src/enums.rs) are separate enums.

</details>

When you're finished, run `docker stop valori-demo`. Docker removes the demo container and its temporary data.

## Clients

| Use case | Install or run | Example |
| --- | --- | --- |
| [Python](sdk/python/README.md) · sync and [async](sdk/python/examples/async_quickstart.py) | `pip install valori-client` | [Search, graphs and memory](sdk/python/examples/quickstart.py) |
| [TypeScript and JavaScript](sdk/typescript/README.md) | `npm install @valori/client-sdk` | [Connect to a node](sdk/typescript/examples/quickstart.ts) |
| Python embedded in your process | `pip install valoricore` | [Run without a server](docs/embedded-quickstart.md) |
| [Agent memory over MCP](crates/valori-mcp/README.md) | `cargo build --release -p valori-mcp` | [Client configuration](examples/claude_desktop_config.json) |
| HTTP from any language | Use your HTTP client | [OpenAPI 3.1 specification](api/openapi/valori-v1.yaml) |

## Working with your data

- **Search a document collection.** Send your own vectors or configure `VALORI_EMBED_PROVIDER` and use `POST /v1/ingest` to split, embed and store documents. For larger collections, compare exact search with [HNSW or IVF](sdk/typescript/README.md#async-index-builds).
- **Keep agent memory current.** When a user corrects a preference, use `POST /v1/memory/consolidate` to replace the old record and link the correction to it. See the [TypeScript memory example](sdk/typescript/examples/memory.ts).
- **Cite a section in a manual.** Use `POST /v1/tree/build` and `POST /v1/tree/query` to navigate the table of contents and return a section path with the answer.

## How replay works

The [Rust kernel](crates/valori-kernel/README.md) applies a sequence of events to a starting state. It uses fixed-point arithmetic (Q16.16 by default) for vector distances. Replaying the same ordered events from the same snapshot with the same arithmetic format produces the same kernel state.

On a standalone node with the event log enabled, `POST /v1/search` accepts `as_of` (a UTC timestamp) or `as_of_log_index`. Use this to inspect earlier results after you update a collection. Save the original query vector as well. An external embedding model can change independently of the database.

[Architecture](docs/architecture/layers.md) · [Write durability](docs/DURABILITY.md) · [Replay guarantees](docs/wal-replay-guarantees.md)

## Benchmarks

In a [SciFact experiment](benchmarks/LIVE_LOCAL_RESULTS_B1_2.json) with 300 documents and 100 queries, linking documents by shared entities brought more relevant results into the top ten. Ranking quality (nDCG) dipped slightly.

| Retrieval method | Recall@10 | nDCG@10 |
| --- | ---: | ---: |
| Vector search | 0.9250 | 0.8767 |
| Vector search with automatically extracted links | 0.9400 | 0.8759 |

Both runs used the same 384-dimensional embeddings. The graph search followed one hop. [Read the methodology](docs/phases/phase-B1.2-auto-kg-benchmark.md) or [run the benchmarks](benchmarks/README.md).

## Run and operate Valori

| Task | Guide |
| --- | --- |
| Build from source | [Prerequisites and local setup](CONTRIBUTING.md) · `cargo build --release -p valori-node` |
| Run the node and dashboard | [Docker Compose](docker-compose.yml) · Run `docker compose up -d` from the repository root and open `http://localhost:3001` |
| Manage access | [Authentication](docs/authentication.md) · [Project and collection permissions](docs/AUTHORIZATION.md) · [Shared hosting](docs/shared-hosting.md) |
| Deploy a cluster | [Raft cluster guide](docs/CLUSTER.md) · [Three-node Compose file](docker-compose.cluster.yml) |
| Monitor a deployment | [Prometheus metrics, Grafana dashboards and alerts](docs/MONITORING.md) |
| Recover data | [Backups and restore procedures](docs/DR.md) |

## Community

### Contributors

<a href="https://github.com/varshith-Git/Valori-Kernel/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=varshith-Git/Valori-Kernel" height="40" alt="Valori contributors on GitHub" />
</a>

Thanks to everyone who contributes code, documentation and bug reports. Read the [contributor guide](CONTRIBUTING.md) to set up a development environment and run the tests. [Open an issue](https://github.com/varshith-Git/Valori-Kernel/issues) for bugs or feature requests. Report vulnerabilities through the [security policy](SECURITY.md).

### Project activity

<p align="center">
  <a href="https://www.star-history.com/#varshith-Git/Valori-Kernel&amp;Date"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=varshith-Git/Valori-Kernel&amp;type=Date&amp;theme=dark" />
    <img src="https://api.star-history.com/svg?repos=varshith-Git/Valori-Kernel&amp;type=Date" width="368" alt="GitHub star history for Valori-Kernel" />
  </picture></a>
  <a href="https://github.com/varshith-Git/Valori-Kernel/pulls?q=is%3Apr"><img src="assets/readme/pull-requests.svg" width="368" alt="Pull requests opened from June through December 29, 2026. Monthly counts were 4, 1, 2, 1, 0, 0 and 12." /></a>
</p>

<p align="center">
  <a href="https://github.com/varshith-Git/Valori-Kernel/stargazers">Stargazers</a> ·
  <a href="https://github.com/varshith-Git/Valori-Kernel/pulls?q=is%3Apr">All pull requests</a> ·
  <a href="https://github.com/varshith-Git/Valori-Kernel/pulse">Recent activity</a>
</p>

## Research

[Valori: A Deterministic Memory Substrate for AI Systems](https://arxiv.org/abs/2512.22280) · Varshith Gudur, 2025

<details>
<summary>Cite Valori</summary>

```bibtex
@article{gudur2025valori,
  title   = {Valori: A Deterministic Memory Substrate for AI Systems},
  author  = {Gudur, Varshith},
  journal = {arXiv preprint arXiv:2512.22280},
  year    = {2025}
}
```

</details>

## License

Valori is available under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
