// Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
//
// Agent-memory primitives: upsert, search, consolidate (supersede), and
// contradict (flag two memories that disagree).
//
//   cargo build -p valori-node --release
//   VALORI_DIM=8 ./target/release/valori-node &
//   npx tsx examples/memory.ts

import { NotFoundError, ValoriClient } from "../src/index.js";

const DIM = Number(process.env.VALORI_TEST_DIM ?? 8);
const COLLECTION = "memory-demo";

const vec = (seed: number): number[] =>
  Array.from({ length: DIM }, (_, i) => ((seed + i) % 10) / 10);

async function main(): Promise<void> {
  const client = new ValoriClient({
    endpoint: process.env.VALORI_ENDPOINT ?? "http://127.0.0.1:3000",
    apiKey: process.env.VALORI_API_KEY,
  });

  try {
    await client.collections.delete(COLLECTION);
  } catch (err) {
    if (!(err instanceof NotFoundError)) throw err;
  }
  const docs = await client.collections.create(COLLECTION, { dimension: DIM, metric: "squared_l2" });

  // ── upsert ───────────────────────────────────────────────────────────────
  const memA = await docs.memory.upsert(vec(1), { metadata: { role: "observation" }, tags: ["session-1"] });
  console.log(`upserted memory ${memA.memory_id} (record #${memA.record_id})`);

  const memB = await docs.memory.upsert(vec(2), { metadata: { role: "observation" }, tags: ["session-1"] });

  // ── search ───────────────────────────────────────────────────────────────
  const recalled = await docs.memory.search(vec(1), 5);
  console.log(`recalled ${recalled.results?.length ?? 0} memories`);

  // decay favors recently-written memories over older ones with the same score.
  const recent = await docs.memory.search(vec(1), 5, { decayHalfLifeSecs: 3600 });
  console.log(`recency-aware recall: ${recent.results?.length ?? 0} hit(s)`);

  // ── consolidate: supersede memA with a corrected vector ─────────────────────
  const consolidated = await docs.memory.consolidate(memA.record_id, vec(3), { role: "corrected" });
  console.log(
    `consolidated record #${consolidated.old_record_id} -> #${consolidated.new_record_id} ` +
      `via Supersedes edge #${consolidated.supersedes_edge_id}`,
  );

  // ── contradict: flag memB as disagreeing with the new consolidated record ──
  const contradiction = await docs.memory.contradict(consolidated.new_record_id, memB.record_id, 0.0);
  console.log(`contradiction check: similarity=${contradiction.similarity}, flagged=${contradiction.contradicts}`);

  await client.collections.delete(COLLECTION);
  console.log("done");
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
