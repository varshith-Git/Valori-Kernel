// Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
//
// Connecting to Valori Cloud SaaS vs. a local/self-hosted node.
//
// Illustrative, not runnable end-to-end as-is — no live Cloud credentials are
// committed anywhere in this repo. The endpoint-resolution behavior shown
// (apiKey alone implies the Cloud URL) is exactly what ValoriClient actually
// does; only the dummy key below is fake. See quickstart.ts for a fully
// executable example against a local node.

import { ValoriClient, ValoriConfigError } from "../src/index.js";

// ── Local / self-hosted: explicit endpoint, no apiKey needed ───────────────────
const local = new ValoriClient({ endpoint: "http://localhost:3000" });
console.log(String(local)); // ValoriClient(endpoint=http://localhost:3000, apiKey=null, ...)

// ── Valori Cloud SaaS: apiKey alone resolves to https://app.valori.systems ─────
// A collection-scoped or project-scoped key both work identically here — the
// server enforces what the key is restricted to (WP2); the client doesn't
// need to know or declare the scope up front.
const cloud = new ValoriClient({ apiKey: "vlk_your_project_api_key" });
console.log(String(cloud)); // endpoint resolved to the Cloud default; apiKey renders as ***

// ── Explicit Cloud endpoint + key (e.g. a dedicated Cloud deployment) ───────────
const dedicated = new ValoriClient({
  endpoint: "https://your-project.app.valori.systems",
  apiKey: "vlk_your_project_api_key",
});
void dedicated;

// ── Configuration from the environment (VALORI_ENDPOINT / VALORI_API_KEY, Node only) ──
// Equivalent to `new ValoriClient()` with no options, once either is exported:
//   export VALORI_ENDPOINT=http://localhost:3000
//   export VALORI_API_KEY=vlk_your_project_api_key
try {
  const fromEnv = new ValoriClient();
  console.log(`resolved from environment: ${fromEnv.endpoint}`);
} catch (err) {
  if (!(err instanceof ValoriConfigError)) throw err;
  // Expected when running this file standalone with neither variable set.
  console.log(`(skipped — ${err.message})`);
}
