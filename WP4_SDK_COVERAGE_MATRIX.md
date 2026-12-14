# WP4 — API-to-SDK Coverage Matrix

Generated from `sdk/python/api-coverage.yaml` and `sdk/typescript/api-coverage.yaml`
(both mechanically verified against `api/openapi/valori-v1.yaml` by
`scripts/sdk-coverage-check.py` — not hand-maintained prose). Produced before
the async-client implementation work in this work package, per §1's
"coverage matrix before implementation" instruction, and re-verified after.

## Summary

| | Python (`sdk/python`) | TypeScript (`sdk/typescript`) |
|---|---|---|
| Public contract operations | 77 | 77 |
| Wrapped (hand-written, tested) | 77 | 77 |
| Generated-only (no ergonomic wrapper) | 0 | 0 |
| Sync client | ✅ `ValoriClient` | n/a (JS has no sync/async split) |
| Async client | ✅ `AsyncValoriClient` (new in this work package — see report) | ✅ always Promise-based |

Both SDKs wrap every one of the 77 public operations with a real,
human-written, tested method — not just a generated-client passthrough. Zero
gap on either side, in either direction.

## By domain (the brief's own list)

| Domain | Operations | Python | TypeScript |
|---|---|---|---|
| Collections | create, list, delete, search_multi | `client.collections.*` | `client.collections.*` |
| Vector insert/update/delete/retrieve | insert_record, get_record, delete_record, soft_delete_record, update_record_metadata, insert_encrypted_record | `collection.records.*` | `collection.records.*` |
| Batch operations | insert_records_batch | `collection.records.insert_batch` | `collection.records.insertBatch` |
| Vector search / multi-search | search, search_multi | `collection.search`, `client.collections.search_multi` | `collection.search`, `client.collections.searchMulti` |
| Metadata and filtering | (carried as a parameter on search/memory/sidecar ops, not a separate operation) | `metadata_filter=`, `collection.memory.get_metadata`/`set_metadata` | `metadataFilter:`, `collection.memory.getMetadata`/`setMetadata` |
| Graph nodes/edges/queries/traversal | create_graph_node, create_graph_edge, get_graph_node, delete_graph_node, list_graph_nodes, list_node_edges, get_subgraph, graph_query | `collection.graph.*` | `collection.graph.*` |
| Memory upsert/search/consolidate/contradict | memory_upsert(_vector), memory_search(_vector), memory_consolidate, memory_contradict, get/set_metadata_sidecar | `collection.memory.*` | `collection.memory.*` |
| GraphRAG | graphrag | `collection.graphrag` | `collection.graphrag` |
| Snapshots and restoration | save_snapshot, restore_snapshot, download_snapshot, upload_snapshot | `client.snapshots.*` | `client.snapshots.*` |
| WAL and object storage | archive_wal_segment, list_archived_wal_segments, list_object_store_snapshots, upload/restore_snapshot_(from/to)_object_store, get_storage_manifest, delete_project_data | `client.storage.*` | `client.storage.*` |
| Proofs and provenance | get_event_log_proof, get_state_proof, get_receipt, get_latest_receipt | `client.proof.*` | `client.proof.*` |
| Timeline and time travel | get_timeline | `client.proof.timeline` | `client.proof.timeline` |
| **API-key management** | create_key, list_keys, revoke_key | **not in the public contract — see "Deliberately not wrapped" below** | same |
| Index management | get_collection_index, set_collection_index, get_index_config, rebuild_indexes | `collection.index.*`, `client.index.*` | `collection.index.*`, `client.index.*` |
| Health, version, capabilities | get_health, get_version, get_usage, get_models_health, get_shard_routing | `client.meta.*` | `client.meta.*` |
| Supported cluster operations | get_cluster_status, get_cluster_health, get_cluster_role, get_cluster_proof | `client.cluster.*` | `client.cluster.*` |
| (ingest pipeline, tree-RAG, community detection, assertions, operations/polling, crypto-shred status — covered, not in the brief's own list but part of the 77) | chunk_document, ingest_document, update_ingested_document, get_ingest_status, extract_entities, tree_build/query/hybrid/verify/chain_verify, community_detect/search/overview, verify_assertion, get_assertion_verification, list/get_operations, get_operation_execution, get_key_status | `client.ingest.*`, `client.tree.*`, `client.community.*`, `client.operations.*`, `client.crypto.*` | same, camelCase |

## Deliberately not wrapped: API-key management

`POST /v1/keys`, `GET /v1/keys`, `DELETE /v1/keys/{id}` exist as real, working
routes (`crates/valori-node/src/server.rs:373-374`) but are classified
`ADMIN` with `public_sdk_export: false` in
`docs/api/phase-api-3-route-manifest.json` — deliberately excluded from the
public OpenAPI contract, alongside cluster membership management
(`add-node`/`remove-node`), the cluster-wide snapshot trigger, and
crypto-shred (7 `ADMIN`-classified routes total, out of 27 non-public routes;
the rest are `DEPRECATED` aliases or `OPERATOR_INTERNAL`).

Neither SDK wraps these, and this work package did not add wrappers for
them: the generated client itself has no knowledge of them at all
(`utoipa_registered: false` — they were never annotated, so there is nothing
even `client.raw` could call with a typed method). Building an SDK wrapper
for a non-public, non-contract-registered endpoint would mean either (a)
unilaterally promoting an admin endpoint to public-contract status — a real
API/security-policy decision outside WP4's scope, since WP4's own brief says
to treat the OpenAPI contract as the validated source of truth, not to
expand it — or (b) having the "ergonomic" layer bypass the generated-client
architecture and speak raw HTTP to an unregistered path, which is exactly
the kind of client-side-simulates-unsupported-functionality thing WP4 §3
explicitly prohibits ("Do not implement client-side simulations for
unsupported server functionality"). This is named here as an intentional,
architecturally-consistent gap, not a silently-dropped one.

## Verification

```
python3 scripts/sdk-coverage-check.py     # python 77/77, typescript 77/77, PASS
./scripts/sdk-repro-check.sh              # both SDKs' generated/ byte-reproducible, PASS
```
