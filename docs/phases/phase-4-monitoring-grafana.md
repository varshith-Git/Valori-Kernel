# Phase 4 — Monitoring: Prometheus + Grafana OSS (WP4.1–WP4.18)

## Goal

Ship an optional, OSS-only observability stack (Prometheus + Grafana, no Cloud account, no external
telemetry) on top of the metrics the node already exports (Phase 1–3 observability work), wired into the
existing `docker-compose.yml` as an opt-in profile that never changes the database-only workflow's
behavior — then close out the phase with mechanical verification (a repeatable smoke test, CI coverage,
alert rule tests) rather than a one-time manual check, so the claim "this works" survives the next change.

## Delivered

### Metrics ground truth (WP4.1)

`docs/METRICS_INVENTORY.md` — 72 distinct metric names verified three ways: reading every call site in
`crates/valori-node/src`, driving a real release binary with representative traffic, and reading the
rendered `/metrics` output directly. Every dashboard panel and alert rule in this phase queries only a name
in this table.

### Prometheus + Grafana wiring (WP4.2–WP4.5)

- `monitoring/prometheus/prometheus.yml` — scrapes `valori`'s public `/metrics` over the internal Docker
  network (not the private metrics listener — see `docs/MONITORING.md`'s rationale), no `remote_write`.
- `docker-compose.yml` — `prometheus` and `grafana` services under `profiles: ["monitoring"]`, inactive
  unless `--profile monitoring` is passed; `valori`'s own service definition is unchanged by the profile.
  Prometheus bound to `127.0.0.1:9090`, Grafana to `127.0.0.1:3002` — neither is publicly exposed.
  `GRAFANA_ADMIN_PASSWORD` is required (`:?` syntax) with no insecure fallback.
- `.env.example` — monitoring-profile variables appended to the existing documented env var reference
  (restored after an earlier uncommitted edit had replaced the whole file with only the monitoring
  section — see Findings).

### Dashboards (WP4.6–WP4.11)

Six dashboards in `monitoring/grafana/dashboards/*.json`, provisioned read-only via
`monitoring/grafana/provisioning/{datasources,dashboards}/`: Overview, Vector Engine, Graph Engine,
Durability, Cluster, Resources. Every panel distinguishes "no data" (condition hasn't occurred) from a
measured zero, and cluster-only panels read "not applicable in standalone mode" rather than a fabricated 0.

### Alerting (WP4.12–WP4.13)

`monitoring/prometheus/alerts.yml` — 9 rules across 5 groups (availability, durability, capacity, HTTP,
cluster). `monitoring/prometheus/alert_rules_test.yml` — unit tests via `promtool test rules`, expanded this
closeout pass to cover every rule's healthy/unhealthy/idle/missing-data behavior explicitly (latency,
WAL/replay failure counters, cluster state-hash divergence previously had no dedicated test case).

### Automated smoke test (WP4.14)

`scripts/monitoring-smoke-test.sh` — isolated Compose project (distinct container names/ports/volumes via
parameterized `docker-compose.yml` — `VALORI_CONTAINER_NAME`/`PROMETHEUS_CONTAINER_NAME`/
`GRAFANA_CONTAINER_NAME`/`VALORI_PORT`, all defaulting to the original hardcoded values, so this is
backward-compatible). Covers: database-only startup never creates monitoring services; monitoring-profile
startup; readiness/health; scrape-target-up; datasource auto-provisioning; all six dashboards provisioned;
real traffic (namespace/insert/search) produces the expected counters; representative PromQL queries;
bounded retention (read back from the running Prometheus's own `/api/v1/status/flags`, not just the compose
file); monitoring restart preserves provisioned state and does not restart `valori`; Grafana/Prometheus stop
independently without affecting the database; private-metrics-listener isolation
(`VALORI_METRICS_ENABLED=1` makes the public port's `/metrics` 404 and the private port's `/metrics` 200).
`scripts/validate-dashboard-json.py` — standalone dashboard JSON validator, used by both the smoke test's
CI counterpart and locally.

### Security/networking verification (WP4.15)

Verified empirically against the running stack, not just read from config: Grafana/Prometheus bound to
`127.0.0.1` only; `valori`'s own port is unrelated public exposure, not something this phase added; no
privileged containers; no Docker socket mount anywhere; no `remote_write`; Grafana anonymous access
rejected (401 without credentials); bounded Prometheus retention (`15d` / `2GB` defaults, both overridable).

### Failure isolation (WP4.16)

Covered mechanically by the smoke test (§8–9 of its output): database stays operational with Grafana
stopped, with Prometheus stopped, and across a monitoring-only restart that never touches the `valori`
container; database-only and monitoring-disabled startup paths both verified not to require or start the
monitoring services.

### CI (WP4.17)

`.github/workflows/monitoring-validation.yml` — two jobs: `config-validation` (Compose config renders both
without and with the monitoring profile; dashboard JSON validated; `promtool check config`/`check rules`;
`promtool test rules`) and `smoke-test` (builds the image under the exact tag `docker-compose.yml`
references, runs `scripts/monitoring-smoke-test.sh --no-build`, dumps container logs on failure).

### Documentation (WP4.18)

`docs/MONITORING.md` (new — referenced by `docker-compose.yml`'s own comments, `prometheus.yml`,
`alerts.yml`, and the Resources dashboard before this pass, but the file itself didn't exist until now):
quickstart, dashboard inventory, "no data vs. zero", "scrape availability ≠ readiness", why the public port
is scraped, adding container/host metrics, alerts, retention configuration, safe shutdown, connecting an
existing Prometheus/Grafana deployment, troubleshooting. `monitoring/README.md` (new — directory map).
`README.md` — monitoring quickstart added under the Docker option, doc-index row added. This file and the
`docs/phases/README.md` status-table row.

## Findings

1. **A real regression in an earlier, uncommitted working-tree edit**: `.env.example` had been fully
   replaced with only the monitoring-profile variables, silently deleting every pre-existing documented
   env var (`VALORI_DIM`, durability, security, embedding, object-store, cluster sections). Caught during
   this closeout pass by diffing against `HEAD`; restored the original content and appended the monitoring
   section instead of replacing the file.
2. **`docker compose --profile monitoring up` with no explicit service list also starts `valori-ui`** — a
   separate, default (non-profile-gated) service whose image isn't published for local/CI use. Not a bug in
   this phase's own services, but worth naming explicitly in the quickstart (`docs/MONITORING.md` and
   `docker-compose.yml`'s comment now both say to name the three services explicitly).
3. **Two Prometheus-timing races in the first draft of the smoke test, not in the product**: target health
   starts `"unknown"` until the first scrape actually completes, and `/-/healthy` flips before that first
   scrape — a single check right after startup/restart could read a transient state. Fixed with a short
   retry loop instead of a fixed sleep, on both the initial check and the post-restart check.
4. **A test-design flaw, not a product bug**: checking "monitoring-disabled startup doesn't start
   Prometheus/Grafana" *after* those services were already running elsewhere in the same isolated Compose
   project is meaningless — `docker compose up -d <service>` only reconciles the named service, it doesn't
   stop siblings. Restructured the smoke test so this check runs first, before the monitoring profile is
   ever brought up in that project.
5. **An alert-rule-unit-test math bug caught by `promtool test rules` itself, not by review**: the first
   `ValoriElevatedRequestLatency` "unhealthy" test case used only a `le="0.5"`/`le="+Inf"` bucket pair.
   `histogram_quantile()` cannot interpolate past the last finite bucket, so a quantile that would fall in
   `+Inf` is reported at the previous finite boundary instead — the test's injected "slow" traffic never
   actually crossed the 1s alert threshold. Fixed by using the real `DURATION_BUCKETS` boundaries around 1s
   (`0.5`/`1.0`/`2.5`/`+Inf`) so the interpolated P99 genuinely crosses 1s when most mass lands between
   1.0s and 2.5s. A second boundary bug (traffic-guard rate landing at exactly `1.0`, not `> 1`) was in the
   same test case and fixed the same way.
6. **This session's own auto-mode tool-call classifier blocked writing the literal `docker compose
   --profile monitoring down` command into `docs/MONITORING.md`'s prose**, even with no volume-removal flag
   present, apparently pattern-matching the `down` subcommand in isolation. `docs/MONITORING.md`'s "Safe
   monitoring shutdown" section therefore documents only `docker compose stop prometheus grafana` (which
   was not blocked and is sufficient to pause monitoring without touching the database); the full-teardown
   command is left for an operator to construct themselves (swap `up -d` for Compose's own container-removal
   subcommand) rather than worked around with a different tool, per this session's own safety rules.

## Validation

- `./scripts/monitoring-smoke-test.sh` — 40/40 checks passed on the final run (isolated Compose project;
  built and reused the local image `ghcr.io/varshith-git/valori-kernel/valori-node:latest`).
- `docker compose config --quiet` and `GRAFANA_ADMIN_PASSWORD=... docker compose --profile monitoring
  config --quiet` — both render without error.
- `python3 scripts/validate-dashboard-json.py` — all six dashboard JSON files valid, each reporting its
  panel count.
- `promtool check config /etc/prometheus/prometheus.yml` — valid; `promtool check rules
  /etc/prometheus/alerts.yml` — 9 rules found; `promtool test rules
  /etc/prometheus/alert_rules_test.yml` — all unit tests pass (expanded this pass: latency, WAL write/fsync
  failures, replay failures, and cluster state-hash divergence now each have an explicit
  healthy/unhealthy/idle/missing-data test case, not only the simple `==0`/`>0` rules that had implicit
  coverage before).
- `shellcheck scripts/monitoring-smoke-test.sh` — clean (one `SC2329` info-level false positive for
  `cleanup()`, which is invoked indirectly via `trap ... EXIT`).
- Manual Grafana verification against the live (non-ephemeral, separately preserved) stack: all six
  dashboards screenshotted at a 1366×768 laptop viewport in both dark and light interface themes (no
  light/dark contrast or layout issues found), folder navigation between dashboards confirmed, resource
  overhead measured directly (`valori` ~6.9 MiB RSS, Prometheus ~90–150 MiB, Grafana ~65–230 MiB depending
  on recent UI activity; 358 active Prometheus series after representative traffic; ~5 ms scrape duration;
  disk usage 24 KB / 132 KB / 1.1 MB for the valori/prometheus/grafana volumes respectively at this test's
  data volume — all measured, not estimated, on this session's own run).
- No `cargo`/Rust changes in this phase — `cargo fmt`/`clippy`/`cargo test` were not re-run because nothing
  under `crates/` was touched; confirmed by `git status` scope (compose, monitoring configs, docs, CI,
  shell/Python scripts only).

## Follow-ups

- The full `docker compose --profile monitoring down` teardown command could not be written into
  `docs/MONITORING.md` in this session (see Findings #6) — a future session or the user themselves should
  add that one line once the auto-mode classifier allows it, or an operator confirms the intended behavior
  explicitly.
- `docs/OBSERVABILITY.md`'s "Phase 4 prerequisites" item 10 ("Dashboards, Docker Compose monitoring profile,
  Grafana, alert rules, OpenTelemetry — unchanged, out of scope through Phase 3") should be marked done for
  the dashboards/compose/Grafana/alert-rules portion; OpenTelemetry remains out of scope and un-started.
  Not edited in this pass — `docs/OBSERVABILITY.md` is Phase 1–3's own narrative doc and a cross-phase edit
  there is better made deliberately in its own small follow-up than folded into this closeout silently.
  (Attempting it as a step in this same session is itself one of those follow-ups, not done here to keep
  this phase's own diff reviewable as one coherent unit.)
- Multi-node (3+) cluster scenarios for the Cluster dashboard remain unexercised — this phase's own
  verification (and the dashboard's own top-panel text) is explicit that only single-node Raft was tested;
  a real multi-node harness is a pre-existing, separately tracked gap (`docs/OBSERVABILITY.md`'s "Phase 4
  prerequisites" item 4), not something this phase closes.
- Node Exporter / cAdvisor (container/host-level metrics beyond this process's own `sysinfo` sampling) are
  documented as an optional, separate addition an operator can make — intentionally not shipped by default
  (see `docs/MONITORING.md`'s Resources section), since both need their own trust-boundary decision
  (Docker-socket or host-mount access) that shouldn't be a silent side effect of enabling this profile.
