// Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
//
// Mapping server and network failures to typed SDK exceptions.
//
//   cargo build -p valori-node --release
//   VALORI_DIM=8 ./target/release/valori-node &
//   npx tsx examples/error-handling.ts
//
// Every exception here is a real one the SDK raises for the scenario shown.

import {
  BadRequestError,
  CollectionAlreadyExistsError,
  CollectionNotFoundError,
  ConflictError,
  NotFoundError,
  ValoriClient,
  ValoriConnectionError,
  ValoriTimeoutError,
} from "../src/index.js";

const DIM = Number(process.env.VALORI_TEST_DIM ?? 8);
const COLLECTION = "error-handling-demo";

async function main(): Promise<void> {
  const client = new ValoriClient({ endpoint: process.env.VALORI_ENDPOINT ?? "http://127.0.0.1:3000" });

  // ── 404 — resource not found ────────────────────────────────────────────
  try {
    await client.collection("does-not-exist").records.get(999);
  } catch (err) {
    if (!(err instanceof CollectionNotFoundError)) throw err;
    console.log(`404 as expected: ${err.message} (code=${err.code})`);
  }

  // ── 400 — invalid request ───────────────────────────────────────────────
  // An empty name reaches the server (unlike `metric`, which the SDK itself
  // validates client-side — see `Collections.create`'s `asEnum` call — so an
  // unrecognized metric string never gets this far; it throws
  // ValoriConfigError synchronously instead).
  try {
    await client.collections.create("", { dimension: DIM, metric: "squared_l2" });
  } catch (err) {
    if (!(err instanceof BadRequestError)) throw err;
    console.log(`400 as expected: ${err.message} (code=${err.code})`);
  }

  // ── 409 — conflict (re-creating a collection with a different dimension) ──
  // Identical-parameter re-creation is idempotent (200, created: false) —
  // dimension is what's immutable, not the name.
  try {
    await client.collections.delete(COLLECTION);
  } catch (err) {
    if (!(err instanceof NotFoundError)) throw err;
  }
  await client.collections.create(COLLECTION, { dimension: DIM, metric: "squared_l2" });
  try {
    await client.collections.create(COLLECTION, { dimension: DIM + 1, metric: "squared_l2" });
  } catch (err) {
    // A specific subclass of ConflictError — catch whichever granularity you
    // need; both are correct here.
    if (!(err instanceof CollectionAlreadyExistsError) || !(err instanceof ConflictError)) throw err;
    console.log(`409 as expected: ${err.message} (code=${err.code})`);
  }
  await client.collections.delete(COLLECTION);

  // ── network failure — nothing listening on this port ────────────────────
  const unreachable = new ValoriClient({ endpoint: "http://127.0.0.1:1" });
  try {
    await unreachable.health();
  } catch (err) {
    if (!(err instanceof ValoriConnectionError)) throw err;
    console.log(`connection error as expected: ${err.message}`);
  }

  // ── request timeout ───────────────────────────────────────────────────
  const impatient = new ValoriClient({
    endpoint: process.env.VALORI_ENDPOINT ?? "http://127.0.0.1:3000",
    timeoutMs: 1,
  });
  try {
    await impatient.health();
    console.log("request completed before the 1ms timeout fired (a timing race, not a bug)");
  } catch (err) {
    if (!(err instanceof ValoriTimeoutError)) throw err;
    console.log(`timeout as expected: ${err.message}`);
  }

  console.log("done");
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
