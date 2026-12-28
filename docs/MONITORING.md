# Monitoring (Phase 4)

Operator-facing guide to the optional Prometheus + Grafana OSS stack in `docker-compose.monitoring.yml`
(a separate file from `docker-compose.yml` — see that file's own top comment for why: Compose interpolates
every `-f` file's environment regardless of `--profile` filtering, so keeping Grafana's required
`GRAFANA_ADMIN_PASSWORD` out of `docker-compose.yml` itself is what makes the database-only workflow
genuinely require zero monitoring-related setup). This is the
"how to run it and what it shows" doc; `docs/OBSERVABILITY.md`'s "Metric catalog" is the prose narrative
for what each metric means and why it exists, and `docs/METRICS_INVENTORY.md` is the flat, verified
reference table (exact name/type/unit/labels/condition) every dashboard panel in this phase queries from —
nothing here was invented or added beyond what that table confirms is real.

No Grafana Cloud account, no external telemetry, no `remote_write` — everything stays on the host running
Docker Compose.

## Quickstart

```bash
cp -n .env.example .env            # -n: won't overwrite an .env you already have
# edit .env: set GRAFANA_ADMIN_PASSWORD to a real generated value
# (openssl rand -base64 24) — never commit .env, it's gitignored.

docker compose -f docker-compose.yml -f docker-compose.monitoring.yml --profile monitoring up -d valori prometheus grafana
open http://localhost:3002   # Grafana — admin / $GRAFANA_ADMIN_PASSWORD
```

If you already have an `.env` (e.g. from a previous setup), `cp -n` leaves it untouched — just make sure
`GRAFANA_ADMIN_PASSWORD` is set in it before enabling the monitoring profile.

The monitoring profile is off by default — a plain `docker compose up -d` (just `docker-compose.yml`, no
`-f docker-compose.monitoring.yml` and no `--profile monitoring`) starts only the database and never even
reads `GRAFANA_ADMIN_PASSWORD`, so it's unaffected whether or not it's set. `valori-ui` is a separate,
unrelated default service in `docker-compose.yml` (the Cloud control-plane image); it is not part of the
monitoring profile and is not required to be running for any of this — name the three services explicitly
as above if you don't also want it pulled.

Prometheus is reachable at `127.0.0.1:9090` (loopback-only — comment out its `ports:` entry in
`docker-compose.monitoring.yml` for zero host exposure; Grafana reaches it over the internal Docker network
either way). Grafana is at `127.0.0.1:3002`.

## Dashboard inventory

All six live in the "Valori" folder, provisioned read-only from
`monitoring/grafana/dashboards/*.json` (edits in the Grafana UI don't persist — change the JSON file and
`docker compose restart grafana` instead):

| Dashboard | Covers | Metrics source |
|---|---|---|
| **Overview** | Scrape status, in-flight requests, capacity gauges, WAL failures, request rate/latency/error-rate, process memory/CPU, last snapshot size | HTTP, capacity, process families |
| **Vector Engine** | Search/insert/delete ops per sec, records actually inserted vs. attempted, per-operation latency (HTTP-handler scope — see the dashboard's own top note) | `valori_vector_*` |
| **Graph Engine** | Node/edge create rate, traversal rate + latency, GraphRAG request rate and seed/expansion counts | `valori_graph_*`, `valori_graphrag_*` |
| **Durability** | Logical commit rate vs. physical WAL fsync rate/latency, WAL/replay failure counters, snapshot duration/size, cross-replica state-hash agreement | `valori_events_committed_total`, `valori_wal_*`, `valori_replay_*`, `valori_snapshot_*`, `valori_raft_state_hash_match` |
| **Cluster** | Raft term/leader/log indices, state-hash divergence, cluster ANN build lifecycle | `valori_raft_*`, `valori_cluster_ann_*` — every panel reads "not applicable in standalone mode" on a non-cluster deployment, by design |
| **Resources** | This process's own RSS/virtual memory and CPU%, capacity-gauge fill ratios, event-log height | `valori_process_*`, capacity gauges |

Every panel's own in-dashboard description text explains what it measures and its scope — read that first
before reading a value as something it isn't (e.g. the Vector Engine dashboard's latency panels are
HTTP-handler duration, not internal kernel-only timing).

## "No data" vs. zero

`metrics-exporter-prometheus` only renders a series once the underlying `counter!`/`gauge!`/`histogram!`
macro has actually fired at least once in this process's lifetime. A panel showing **"No data"** means the
condition that would produce that series hasn't happened yet (no event log configured, no cluster mode, no
5xx response ever returned) — it is not the same as a confirmed, measured **zero**, and no dashboard in
this phase substitutes one for the other. See `docs/METRICS_INVENTORY.md`'s "Appears when" column for the
exact firing condition of every metric.

## Scrape availability is not database readiness

A green "Scrape target up" panel (Prometheus's own `up{job="valori"}`) means the container answered
`GET /metrics` — it says nothing about whether the database is ready to serve customer requests. Readiness
is `GET /ready`, a separate unauthenticated JSON endpoint with no Prometheus metric behind it today; poll
it directly, or watch its status via `valori_http_requests_total{route="/ready"}`'s own status-class
breakdown if your load balancer calls it. Don't treat `up == 1` as a liveness/readiness substitute.

## Why the public port, not the private listener

Prometheus's `scrape_configs` in `monitoring/prometheus/prometheus.yml` targets `valori:3000` — the main
data-plane port — not the private metrics listener (`VALORI_METRICS_ENABLED`/`VALORI_METRICS_BIND`,
`docs/OBSERVABILITY.md`'s "Private metrics listener" section). Compose profiles gate which *services*
start; they do not change an already-defined service's environment variables — turning on the monitoring
profile cannot silently flip `VALORI_METRICS_ENABLED` for the `valori` service. Scraping the public port
keeps the default, zero-env-var-required quickstart working unchanged.

If you want `/metrics` off the public router entirely (the private-listener's whole point), set
`VALORI_METRICS_ENABLED: "1"` on the `valori` service yourself and change
`monitoring/prometheus/prometheus.yml`'s target to `valori:9091` — this is an explicit operator choice,
not the default this profile ships.

## Resources dashboard — adding container/host metrics

The Resources dashboard's metrics come from `valori-node`'s own `sysinfo`-sampled process stats
(`valori_process_*`) — this process only, not the container's cgroup limits, the Docker Desktop VM, or the
physical host, and no privileged container or Docker-socket mount is required for it to work. If you want
container- or host-level metrics (cgroup memory/CPU limits vs. actual usage, disk I/O, network), add
[cAdvisor](https://github.com/google/cadvisor) and/or
[Node Exporter](https://github.com/prometheus/node_exporter) as additional Compose services with their own
Prometheus scrape jobs — that is a separate, optional addition this phase does not ship, since both
require their own trust-boundary decision (cAdvisor needs read access to the Docker socket or `/var/run`;
Node Exporter needs host-level mounts) that shouldn't be made silently as a side effect of enabling the
`monitoring` profile.

## Alerts

`monitoring/prometheus/alerts.yml` ships conservative rules (`ValoriScrapeTargetDown`,
`ValoriWalWriteFailures`, `ValoriWalFsyncFailures`, `ValoriReplayFailures`, `ValoriRecordCapacityHigh`,
`ValoriElevatedServerErrorRate`, `ValoriElevatedRequestLatency`, `ValoriClusterNoLeader`,
`ValoriClusterStateHashDivergence`), visible in Prometheus's own Alerts UI (`http://localhost:9090/alerts`)
and queryable via its API. No Alertmanager, Slack, PagerDuty, or email receiver is configured anywhere in
this repository — wiring a notification channel is a separate, explicit operator choice. Validate the
rules file directly with `promtool check rules monitoring/prometheus/alerts.yml` and the unit tests with
`promtool test rules monitoring/prometheus/alert_rules_test.yml`.

## Retention configuration

Prometheus retention is bounded by two flags set in `docker-compose.monitoring.yml`'s `prometheus` service command,
both overridable via `.env` (see `.env.example`):

```bash
PROMETHEUS_RETENTION=15d        # wall-clock retention (default shown)
PROMETHEUS_RETENTION_SIZE=2GB   # disk-size retention (default shown) — whichever limit hits first wins
```

Verify what a running instance actually applied (don't trust the compose file alone — confirms the
container read the flags correctly):

```bash
curl -s http://localhost:9090/api/v1/status/flags | jq '.data["storage.tsdb.retention.time"], .data["storage.tsdb.retention.size"]'
```

Grafana has no retention of its own to configure here — it stores only dashboards/datasources/users in
`grafana-data` (a few MB), not time-series data; all time-series retention is Prometheus's.

## Safe monitoring shutdown

Stop monitoring without touching the database (`valori` has no `depends_on` relationship pointing at
`prometheus`/`grafana`, so stopping or removing either never affects it):

```bash
docker compose stop prometheus grafana
```

## Connecting an existing Prometheus/Grafana deployment

If you already run Prometheus/Grafana elsewhere (not this compose profile) and just want them to see
Valori:

- **Prometheus**: add a scrape job pointing at the node's `/metrics` — see
  `monitoring/prometheus/prometheus.yml` for the exact `scrape_configs` shape to copy (job name, scrape
  interval, target). If `VALORI_METRICS_ENABLED=1` is set on that node, point at
  `VALORI_METRICS_BIND`'s port instead of the main API port (see "Why the public port, not the private
  listener" above).
- **Alert rules**: copy `monitoring/prometheus/alerts.yml` into your own Prometheus's `rule_files` — it has
  no dependency on anything else in this repo's compose stack.
- **Grafana**: add a Prometheus datasource pointing at your Prometheus (see
  `monitoring/grafana/provisioning/datasources/prometheus.yml` for the exact JSON shape, adjusted for your
  URL), then import the dashboard JSON files from `monitoring/grafana/dashboards/*.json` directly via
  Grafana's "Import dashboard" UI (paste the JSON or upload the file) — they have no provisioning-specific
  fields that only work in this repo's compose setup.

## Troubleshooting

| Symptom | Likely cause / fix |
|---|---|
| `docker compose -f docker-compose.yml -f docker-compose.monitoring.yml --profile monitoring up` fails immediately with a message about `GRAFANA_ADMIN_PASSWORD` | You haven't created `.env` from `.env.example`, or it's unset there. This is intentional — see the Quickstart. |
| Grafana shows "Datasource not found" or panels say "Bad Gateway" | Prometheus isn't healthy yet, or isn't reachable on the internal Docker network — check `docker compose ps prometheus` and its logs. |
| Every panel shows "No data" even after inserting records | Check Prometheus actually scraped: `curl -s http://localhost:9090/api/v1/targets \| jq '.data.activeTargets'` — target `health` should be `"up"`. If not, check `valori`'s container is healthy and reachable at `valori:3000` from inside the `prometheus` container. |
| A dashboard edit in the Grafana UI disappears after a restart | Expected — dashboards are provisioned read-only from `monitoring/grafana/dashboards/*.json` (see "Dashboard inventory" above). Edit the JSON file, then restart the `grafana` service. |
| `promtool check rules` or `test rules` fails after editing `alerts.yml` | Run both locally before committing: `docker run --rm -v "$PWD/monitoring/prometheus:/etc/prometheus:ro" --entrypoint promtool prom/prometheus:v2.54.1 check rules /etc/prometheus/alerts.yml` (and `test rules` similarly against `alert_rules_test.yml`). |
| Want to validate the whole stack end-to-end without touching a real deployment | `./scripts/monitoring-smoke-test.sh` — runs in an isolated Compose project (distinct container names, ports, volumes), never touches a real/manually-started stack. |

## What this phase does not do

No new metric was added to `valori-node` to populate a dashboard — see
`docs/METRICS_INVENTORY.md`'s "What this phase does NOT add" for the full list of candidate measurements
that were dropped because no corresponding real metric exists (e.g. database-wide record counts in cluster
mode, a node/edge count beyond what's exported, a "last successful snapshot" timestamp, uptime). No
OpenTelemetry collector, no Alertmanager, no remote-write destination.
