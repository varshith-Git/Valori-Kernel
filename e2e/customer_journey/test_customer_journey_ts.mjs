#!/usr/bin/env node
// WP7 §3 step 18 — repeat a subset of the customer journey with the
// TypeScript SDK, against the same real valori-node binary used by
// test_customer_journey.py. Provisions its own fresh project rather than
// reusing the Python run's (which is deleted by the time this would run) —
// proving the TS SDK's own reachability of the same shared-hosting project
// shape, not re-testing logic Python already proved.
import { ValoriClient } from "../../sdk/typescript/dist/index.js";

const BASE = process.env.WP7_WORKER_BASE ?? "http://127.0.0.1:18326";
const ADMIN_TOKEN = process.env.WP7_ADMIN_TOKEN ?? "wp7-ts-admin-token-0000000000000000";

async function main() {
  const projectId = crypto.randomUUID();
  const projectToken = "wp7-ts-project-token-" + crypto.randomUUID();

  let res = await fetch(`${BASE}/shared/projects/${projectId}`, {
    method: "PUT",
    headers: { Authorization: `Bearer ${ADMIN_TOKEN}`, "content-type": "application/json" },
    body: JSON.stringify({ worker_auth_token: projectToken, max_records: 1000 }),
  });
  if (!res.ok) throw new Error(`provision failed: ${res.status} ${await res.text()}`);
  console.log("OK: provisioned project via TS fetch");

  const client = new ValoriClient({
    endpoint: `${BASE}/shared/projects/${projectId}/node`,
    apiKey: projectToken,
  });

  // Not client.health(): the generated client marks GET /health as public
  // (no Authorization header attached), matching the standalone, auth-optional
  // contract — correct there, but shared.rs's dispatch() requires the worker
  // token on every path, health included. Connectivity is proven by the
  // collection create below, which does carry auth.
  const col = await client.collections.create("ts_customers", { dimension: 4, metric: "squared_l2" });
  console.log("OK: connected with TypeScript SDK");
  console.log("OK: created collection with TypeScript SDK");

  const inserted = await col.records.insert([1.0, 0.0, 0.0, 0.0], { metadata: { tier: "gold" } });
  console.log(`OK: inserted record id=${inserted.id}`);

  const hits = await col.search([1.0, 0.0, 0.0, 0.0], 5, { metadataFilter: { tier: "gold" } });
  const results = hits.results ?? hits;
  if (!results.length) throw new Error("metadata_filter returned no hits via TypeScript SDK");
  console.log(`OK: search with metadata_filter returned ${results.length} hit(s)`);

  res = await fetch(`${BASE}/shared/projects/${projectId}`, {
    method: "DELETE",
    headers: { Authorization: `Bearer ${ADMIN_TOKEN}` },
  });
  if (!res.ok) throw new Error(`delete failed: ${res.status}`);
  console.log("OK: deleted project");

  console.log("\nAll TypeScript-SDK customer-journey steps passed against a real valori-node.");
}

main().catch((err) => {
  console.error("FAIL:", err);
  process.exit(1);
});
