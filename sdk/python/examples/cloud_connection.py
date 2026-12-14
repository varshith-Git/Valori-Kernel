#!/usr/bin/env python3
# Copyright (c) 2025 Varshith Gudur. Licensed under MIT OR Apache-2.0.
"""Connecting to Valori Cloud SaaS vs. a local/self-hosted node.

This file is illustrative, not runnable as-is against a real Cloud account —
no live Cloud credentials are committed anywhere in this repo. The endpoint-
resolution behavior shown (api_key alone implies the Cloud URL) is exactly
what ValoriClient/AsyncValoriClient actually do; only the dummy key below is
fake. Run ``quickstart.py``/``async_quickstart.py`` against a local node for a
fully executable example.
"""

from __future__ import annotations

from valori import ValoriClient, ValoriConfigError

# ── Local / self-hosted: explicit endpoint, no api_key needed ──────────────────
local = ValoriClient(endpoint="http://localhost:3000")
print(local)  # ValoriClient(endpoint='http://localhost:3000', api_key=None, ...)
local.close()

# ── Valori Cloud SaaS: api_key alone resolves to https://app.valori.systems ────
# A collection-scoped or project-scoped key both work identically here — the
# server enforces what the key is restricted to (WP2); the client doesn't need
# to know or declare the scope up front.
cloud = ValoriClient(api_key="vlk_your_project_api_key")
print(cloud)  # endpoint resolved to the Cloud default; api_key renders as ***
cloud.close()

# ── Explicit Cloud endpoint + key (e.g. a dedicated Cloud deployment) ───────────
dedicated = ValoriClient(
    endpoint="https://your-project.app.valori.systems",
    api_key="vlk_your_project_api_key",
)
dedicated.close()

# ── Configuration from the environment (VALORI_ENDPOINT / VALORI_API_KEY) ──────
# Equivalent to `ValoriClient()` with no arguments, once either is exported:
#   export VALORI_ENDPOINT=http://localhost:3000
#   export VALORI_API_KEY=vlk_your_project_api_key
try:
    from_env = ValoriClient()
    print(f"resolved from environment: {from_env.endpoint}")
    from_env.close()
except ValoriConfigError as exc:
    # Expected when running this file standalone with neither variable set —
    # this is the one call in this file that genuinely depends on the
    # environment it runs in.
    print(f"(skipped — {exc})")
