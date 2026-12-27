# monitoring/

Config for the optional Prometheus + Grafana OSS profile (Phase 4) wired into the root `docker-compose.yml`.
Off by default — see [`docs/MONITORING.md`](../docs/MONITORING.md) for the quickstart, dashboard inventory,
and operational notes. This file is just a map of what lives where.

```
monitoring/
├── prometheus/
│   ├── prometheus.yml          # scrape config — targets valori's public /metrics
│   ├── alerts.yml               # alert rules (promtool check rules)
│   └── alert_rules_test.yml     # alert rule unit tests (promtool test rules)
└── grafana/
    ├── provisioning/
    │   ├── datasources/          # auto-provisions the Prometheus datasource
    │   └── dashboards/           # tells Grafana where to load dashboard JSON from
    └── dashboards/                # the six dashboard JSON files themselves
        ├── overview.json
        ├── vector-engine.json
        ├── graph-engine.json
        ├── durability.json
        ├── cluster.json
        └── resources.json
```

Every PromQL query in every dashboard and alert rule queries only a metric name confirmed real in
[`docs/METRICS_INVENTORY.md`](../docs/METRICS_INVENTORY.md) — nothing here was invented. Dashboards are
provisioned read-only; edit the JSON files directly, not through the Grafana UI (UI edits don't persist
across a restart). Validate changes with `./scripts/monitoring-smoke-test.sh` before committing.
