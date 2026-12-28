#!/usr/bin/env bash
# =============================================================================
# Valori — Monitoring stack smoke test (Phase 4)
# =============================================================================
#
# Exercises the optional Prometheus + Grafana OSS monitoring profile
# end-to-end against an ISOLATED Docker Compose project — distinct container
# names, distinct host ports, distinct named volumes — so it never touches a
# real/manually-started stack (default project, default ports 3000/9090/3002)
# and never reads or deletes a real customer database volume.
#
# Covers:
#   1. Isolated Compose startup (valori + prometheus + grafana only)
#   2. Valori readiness, Prometheus health, Grafana health
#   3. Prometheus scrape target up
#   4. Grafana datasource auto-provisioning
#   5. All six dashboards provisioned
#   6. Real database operations (namespace/insert/search) produce metrics
#   7. Representative PromQL queries return valid results
#   8. Monitoring restart (prometheus/grafana) preserves provisioned state
#      and does not restart the valori container
#   9. Private metrics listener (VALORI_METRICS_ENABLED=1) makes /metrics
#      inaccessible on the public port and accessible only on the private one
#  10. Bounded Prometheus retention (reads back the running flags)
#
# Usage:
#   ./scripts/monitoring-smoke-test.sh [--keep] [--no-build]
#     --keep       leave the isolated stack running after the test (for
#                  manual follow-up inspection); default is to tear it down
#     --no-build   skip building the image if missing — fail instead
#
# Requirements: docker, docker compose (v2), curl, jq, python3, openssl
#
# Exit code 0 = all checks passed, 1 = at least one failed.
# =============================================================================

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$SCRIPT_DIR")"
cd "$ROOT" || exit 1

# ── CLI flags ─────────────────────────────────────────────────────────────────
KEEP=0; NO_BUILD=0
for arg in "$@"; do
  case $arg in
    --keep)     KEEP=1 ;;
    --no-build) NO_BUILD=1 ;;
    -h|--help)
      sed -n '2,33p' "${BASH_SOURCE[0]}"; exit 0 ;;
  esac
done

# ── Colours ───────────────────────────────────────────────────────────────────
RED=$'\033[0;31m'; GREEN=$'\033[0;32m'; YELLOW=$'\033[1;33m'
CYAN=$'\033[0;36m'; BOLD=$'\033[1m'; RESET=$'\033[0m'

PASS=0; FAIL=0
declare -a FAILURES=()
_pass() { echo -e "  ${GREEN}✓${RESET} $1"; ((PASS++)); }
_fail() { echo -e "  ${RED}✗${RESET} $1"; FAILURES+=("$1"); ((FAIL++)); }
section() { echo -e "\n${BOLD}${CYAN}== $1 ==${RESET}"; }

# ── Isolated project identity — never collides with a real deployment ───────
PROJECT="valori-monitoring-smoke"
# Must match docker-compose.yml's "valori" service image exactly — the
# pre-flight step below builds and tags locally under this exact name if
# missing, so both this script's `docker run` (private-metrics test) and
# Compose's own pull-or-use-local-cache resolve to the same image. CI builds
# and tags under this same name before invoking this script (see
# .github/workflows/monitoring-validation.yml) rather than overriding it here.
IMAGE="ghcr.io/varshith-git/valori-kernel/valori-node:latest"
VALORI_PORT=13900
PROMETHEUS_PORT=19090
GRAFANA_PORT=13902
VALORI_CONTAINER_NAME="valori-smoke-test"
PROMETHEUS_CONTAINER_NAME="valori-prometheus-smoke-test"
GRAFANA_CONTAINER_NAME="valori-grafana-smoke-test"
GRAFANA_ADMIN_USER="admin"
GRAFANA_ADMIN_PASSWORD="$(openssl rand -hex 16)"

VALORI_URL="http://localhost:${VALORI_PORT}"
PROM_URL="http://localhost:${PROMETHEUS_PORT}"
GRAFANA_URL="http://localhost:${GRAFANA_PORT}"

export VALORI_CONTAINER_NAME PROMETHEUS_CONTAINER_NAME GRAFANA_CONTAINER_NAME
export VALORI_PORT PROMETHEUS_PORT GRAFANA_PORT
export GRAFANA_ADMIN_USER GRAFANA_ADMIN_PASSWORD

# Two separate -f sets, not one: prometheus/grafana live in
# docker-compose.monitoring.yml specifically so that a plain
# `docker compose -f docker-compose.yml ...` never has to interpolate
# GRAFANA_ADMIN_PASSWORD at all. Including docker-compose.monitoring.yml via
# -f makes Compose interpolate it too, regardless of --profile, so section 1
# below deliberately uses COMPOSE_BASE (docker-compose.yml only) to prove the
# database-only path is genuinely independent of it, not merely untested.
COMPOSE_BASE=(docker compose -p "$PROJECT" -f docker-compose.yml)
COMPOSE=(docker compose -p "$PROJECT" -f docker-compose.yml -f docker-compose.monitoring.yml)

cleanup() {
  if [[ $KEEP -eq 1 ]]; then
    echo -e "\n${YELLOW}--keep set: leaving isolated stack '${PROJECT}' running.${RESET}"
    echo "  Valori:     $VALORI_URL"
    echo "  Prometheus: $PROM_URL"
    echo "  Grafana:    $GRAFANA_URL  (admin / ${GRAFANA_ADMIN_PASSWORD})"
    echo "  Tear down manually with: docker compose -p ${PROJECT} down -v"
    return
  fi
  "${COMPOSE[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  docker rm -f valori-private-metrics-smoke-test >/dev/null 2>&1 || true
}
trap cleanup EXIT

wait_http() {  # wait_http URL timeout_secs
  local url="$1" limit="${2:-60}" n=0
  until curl -sf --max-time 2 "$url" >/dev/null 2>&1; do
    ((n++)); (( n > limit )) && return 1
    sleep 1
  done
}

# =============================================================================
section "Pre-flight"
# =============================================================================

for bin in docker curl jq python3 openssl; do
  if ! command -v "$bin" >/dev/null 2>&1; then
    echo "FATAL: required tool '$bin' not found in PATH"; exit 1
  fi
done
_pass "required tools present (docker, curl, jq, python3, openssl)"

if ! docker compose version >/dev/null 2>&1; then
  echo "FATAL: 'docker compose' (v2 plugin) not available"; exit 1
fi
_pass "docker compose v2 available"

if ! docker image inspect "$IMAGE" >/dev/null 2>&1; then
  if [[ $NO_BUILD -eq 1 ]]; then
    _fail "image $IMAGE missing and --no-build was passed"
  else
    echo "  image $IMAGE not found locally — building..."
    if docker build -q -t "$IMAGE" -f Dockerfile . >/dev/null; then
      _pass "built $IMAGE locally"
    else
      _fail "failed to build $IMAGE"
      echo -e "\n${RED}Cannot continue without an image. Aborting.${RESET}"
      exit 1
    fi
  fi
else
  _pass "image $IMAGE present locally"
fi

# =============================================================================
section "1. Database-only startup (monitoring profile untouched)"
# =============================================================================
# Must run BEFORE prometheus/grafana ever start in this project — otherwise
# a later no-profile `up -d valori` legitimately leaves them running (Compose
# `up` only reconciles the services you name; it doesn't stop siblings), which
# would make this check meaningless rather than a real regression signal.

# GRAFANA_ADMIN_PASSWORD is exported above (needed by section 2 onward),
# which would hide a real regression here — so this specific call explicitly
# unsets it, proving docker-compose.yml alone (COMPOSE_BASE, no -f to
# docker-compose.monitoring.yml) genuinely never requires it, not just that
# it happens to be set in this script's own environment.
if env -u GRAFANA_ADMIN_PASSWORD "${COMPOSE_BASE[@]}" up -d valori >/tmp/valori-smoke-dbonly.log 2>&1; then
  _pass "docker compose -f docker-compose.yml up -d valori succeeds with GRAFANA_ADMIN_PASSWORD unset"
else
  _fail "database-only compose up failed with GRAFANA_ADMIN_PASSWORD unset — see /tmp/valori-smoke-dbonly.log"
fi

if wait_http "${VALORI_URL}/health" 60; then
  _pass "valori reachable with no monitoring profile requested"
else
  _fail "valori did not become reachable in database-only mode"
fi

RUNNING_DB_ONLY=$("${COMPOSE_BASE[@]}" ps --services --filter "status=running" 2>/dev/null | sort | tr '\n' ' ')
if [[ "$RUNNING_DB_ONLY" == "valori "* && "$RUNNING_DB_ONLY" != *"prometheus"* && "$RUNNING_DB_ONLY" != *"grafana"* ]]; then
  _pass "monitoring-disabled startup never created prometheus/grafana (running: ${RUNNING_DB_ONLY})"
else
  _fail "unexpected services running in database-only mode: ${RUNNING_DB_ONLY}"
fi

# =============================================================================
section "2. Isolated Compose startup (monitoring profile enabled)"
# =============================================================================

if "${COMPOSE[@]}" --profile monitoring up -d valori prometheus grafana >/tmp/valori-smoke-up.log 2>&1; then
  _pass "docker compose -p ${PROJECT} up -d valori prometheus grafana"
else
  _fail "compose up failed — see /tmp/valori-smoke-up.log"
  cat /tmp/valori-smoke-up.log
  echo -e "\n${RED}Cannot continue. Aborting.${RESET}"
  exit 1
fi

if wait_http "${VALORI_URL}/health" 60; then
  _pass "valori became reachable within 60s"
else
  _fail "valori did not become reachable within 60s"
fi

# =============================================================================
section "3. Readiness / health"
# =============================================================================

HEALTH_RESP=$(curl -s "${VALORI_URL}/health")
if echo "$HEALTH_RESP" | jq -e '.status == "ok"' >/dev/null 2>&1; then
  _pass "GET /health → status=ok"
else
  _fail "GET /health did not report status=ok: $HEALTH_RESP"
fi

if wait_http "${PROM_URL}/-/healthy" 60; then
  _pass "Prometheus /-/healthy reachable"
else
  _fail "Prometheus /-/healthy not reachable within 60s"
fi

if wait_http "${GRAFANA_URL}/api/health" 90; then
  _pass "Grafana /api/health reachable"
else
  _fail "Grafana /api/health not reachable within 90s"
fi
GRAFANA_HEALTH=$(curl -s "${GRAFANA_URL}/api/health")
if echo "$GRAFANA_HEALTH" | jq -e '.database == "ok"' >/dev/null 2>&1; then
  _pass "Grafana reports database=ok"
else
  _fail "Grafana health did not report database=ok: $GRAFANA_HEALTH"
fi

# =============================================================================
section "4. Prometheus scrape target"
# =============================================================================

# Target health starts "unknown" until the first scrape actually completes —
# poll for a few scrape intervals rather than checking once after a fixed sleep.
TARGET_HEALTH="unknown"
for _ in $(seq 1 10); do
  TARGET_HEALTH=$(curl -s "${PROM_URL}/api/v1/targets" | jq -r '.data.activeTargets[] | select(.labels.job=="valori") | .health' 2>/dev/null)
  [[ "$TARGET_HEALTH" == "up" ]] && break
  sleep 2
done
if [[ "$TARGET_HEALTH" == "up" ]]; then
  _pass "Prometheus target job=valori is up"
else
  _fail "Prometheus target job=valori is not up (got: ${TARGET_HEALTH:-none})"
fi

# =============================================================================
section "5. Grafana datasource provisioning"
# =============================================================================

DATASOURCES=$(curl -s -u "${GRAFANA_ADMIN_USER}:${GRAFANA_ADMIN_PASSWORD}" "${GRAFANA_URL}/api/datasources")
DS_COUNT=$(echo "$DATASOURCES" | jq 'length' 2>/dev/null || echo 0)
DS_TYPE=$(echo "$DATASOURCES" | jq -r '.[0].type // empty' 2>/dev/null)
if [[ "$DS_COUNT" -ge 1 && "$DS_TYPE" == "prometheus" ]]; then
  _pass "Prometheus datasource auto-provisioned (count=${DS_COUNT})"
else
  _fail "No Prometheus datasource provisioned: $DATASOURCES"
fi

# =============================================================================
section "6. Dashboard provisioning"
# =============================================================================

EXPECTED_DASHBOARDS=(valori-overview valori-vector-engine valori-graph-engine valori-durability valori-cluster valori-resources)
DASHBOARD_SEARCH=$(curl -s -u "${GRAFANA_ADMIN_USER}:${GRAFANA_ADMIN_PASSWORD}" "${GRAFANA_URL}/api/search?type=dash-db")
for uid in "${EXPECTED_DASHBOARDS[@]}"; do
  if echo "$DASHBOARD_SEARCH" | jq -e --arg uid "$uid" '.[] | select(.uid == $uid)' >/dev/null 2>&1; then
    _pass "dashboard provisioned: $uid"
  else
    _fail "dashboard MISSING: $uid"
  fi
done

# =============================================================================
section "7. Real traffic produces expected metrics"
# =============================================================================

curl -s -X POST "${VALORI_URL}/v1/namespaces" -H 'Content-Type: application/json' \
  -d '{"name":"smoke","dimension":3,"metric":"squared_l2"}' >/dev/null

INSERT_RESP=$(curl -s -X POST "${VALORI_URL}/v1/records" -H 'Content-Type: application/json' \
  -d '{"values":[0.1,0.2,0.3],"collection":"smoke"}')
if echo "$INSERT_RESP" | jq -e '.id != null' >/dev/null 2>&1; then
  _pass "insert succeeded (id=$(echo "$INSERT_RESP" | jq -r '.id'))"
else
  _fail "insert failed: $INSERT_RESP"
fi

curl -s -X POST "${VALORI_URL}/v1/search" -H 'Content-Type: application/json' \
  -d '{"query":[0.1,0.2,0.3],"k":1,"collection":"smoke"}' >/dev/null

METRICS=$(curl -s "${VALORI_URL}/metrics")
if echo "$METRICS" | grep -q 'valori_vector_operations_total{operation="insert",outcome="success"} [1-9]'; then
  _pass "valori_vector_operations_total{operation=\"insert\",outcome=\"success\"} > 0"
else
  _fail "insert success counter did not increment as expected"
fi
if echo "$METRICS" | grep -qE 'valori_records_live [1-9]'; then
  _pass "valori_records_live reflects the inserted record"
else
  _fail "valori_records_live did not reflect the inserted record"
fi
if echo "$METRICS" | grep -q 'valori_node_up 1'; then
  _pass "valori_node_up == 1"
else
  _fail "valori_node_up missing or not 1"
fi

# =============================================================================
section "8. Representative PromQL queries"
# =============================================================================

prom_query() {  # prom_query expr → prints "status resultType"
  local expr="$1"
  curl -s --data-urlencode "query=${expr}" "${PROM_URL}/api/v1/query" \
    | jq -r 'if .status=="success" then (.status + " " + .data.resultType) else .status end'
}

sleep 3  # let the just-generated traffic get scraped at least once

declare -a QUERIES=(
  'up{job="valori"}'
  'valori_node_up'
  'rate(valori_http_requests_total[5m])'
  'sum(rate(valori_vector_operations_total[5m]))'
  'histogram_quantile(0.99, sum by (le) (rate(valori_http_request_duration_seconds_bucket[5m])))'
)
for q in "${QUERIES[@]}"; do
  RESULT=$(prom_query "$q")
  if [[ "$RESULT" == success* ]]; then
    _pass "PromQL OK: ${q:0:60}"
  else
    _fail "PromQL FAILED (${RESULT}): ${q:0:60}"
  fi
done

# Bounded retention — read back the running flags rather than trusting the
# compose file alone (confirms the container actually applied them).
FLAGS=$(curl -s "${PROM_URL}/api/v1/status/flags")
RET_TIME=$(echo "$FLAGS" | jq -r '.data["storage.tsdb.retention.time"] // empty')
RET_SIZE=$(echo "$FLAGS" | jq -r '.data["storage.tsdb.retention.size"] // empty')
if [[ -n "$RET_TIME" && -n "$RET_SIZE" ]]; then
  _pass "Prometheus retention bounded: time=${RET_TIME} size=${RET_SIZE}"
else
  _fail "Prometheus retention flags not reported (time='${RET_TIME}' size='${RET_SIZE}')"
fi

# =============================================================================
section "9. Monitoring restart preserves state, leaves valori alone"
# =============================================================================

VALORI_STARTED_BEFORE=$(docker inspect -f '{{.State.StartedAt}}' "$VALORI_CONTAINER_NAME")

"${COMPOSE[@]}" restart prometheus grafana >/dev/null 2>&1
if wait_http "${PROM_URL}/-/healthy" 60 && wait_http "${GRAFANA_URL}/api/health" 60; then
  _pass "prometheus + grafana came back healthy after restart"
else
  _fail "prometheus/grafana did not come back healthy after restart"
fi

VALORI_STARTED_AFTER=$(docker inspect -f '{{.State.StartedAt}}' "$VALORI_CONTAINER_NAME")
if [[ "$VALORI_STARTED_BEFORE" == "$VALORI_STARTED_AFTER" ]]; then
  _pass "valori container was NOT restarted by the monitoring restart"
else
  _fail "valori container was unexpectedly restarted"
fi

# /-/healthy flips before the first post-restart scrape has actually run —
# poll for a few scrape intervals rather than checking once immediately.
POST_RESTART_HEALTH="none"
for _ in $(seq 1 10); do
  POST_RESTART_HEALTH=$(curl -s "${PROM_URL}/api/v1/targets" | jq -r '.data.activeTargets[] | select(.labels.job=="valori") | .health' 2>/dev/null)
  [[ "$POST_RESTART_HEALTH" == "up" ]] && break
  sleep 2
done
if [[ "$POST_RESTART_HEALTH" == "up" ]]; then
  _pass "scrape target still up after restart"
else
  _fail "scrape target not up after restart (got: ${POST_RESTART_HEALTH:-none})"
fi

POST_RESTART_DS=$(curl -s -u "${GRAFANA_ADMIN_USER}:${GRAFANA_ADMIN_PASSWORD}" "${GRAFANA_URL}/api/datasources" | jq 'length')
if [[ "$POST_RESTART_DS" -ge 1 ]]; then
  _pass "Grafana datasource still provisioned after restart"
else
  _fail "Grafana datasource lost after restart"
fi

POST_RESTART_DASH=$(curl -s -u "${GRAFANA_ADMIN_USER}:${GRAFANA_ADMIN_PASSWORD}" "${GRAFANA_URL}/api/search?type=dash-db" | jq 'length')
if [[ "$POST_RESTART_DASH" -ge 6 ]]; then
  _pass "all dashboards still provisioned after restart (count=${POST_RESTART_DASH})"
else
  _fail "dashboards lost after restart (count=${POST_RESTART_DASH})"
fi

# Grafana stop → database still operational
"${COMPOSE[@]}" stop grafana >/dev/null 2>&1
if curl -sf --max-time 3 "${VALORI_URL}/health" >/dev/null 2>&1; then
  _pass "valori still answers /health with grafana stopped"
else
  _fail "valori stopped answering /health with grafana stopped"
fi
"${COMPOSE[@]}" start grafana >/dev/null 2>&1
wait_http "${GRAFANA_URL}/api/health" 60 || true

# Prometheus stop → database still operational
"${COMPOSE[@]}" stop prometheus >/dev/null 2>&1
if curl -sf --max-time 3 "${VALORI_URL}/health" >/dev/null 2>&1; then
  _pass "valori still answers /health with prometheus stopped"
else
  _fail "valori stopped answering /health with prometheus stopped"
fi
"${COMPOSE[@]}" start prometheus >/dev/null 2>&1
wait_http "${PROM_URL}/-/healthy" 60 || true

# =============================================================================
section "10. Private metrics listener isolation"
# =============================================================================

PRIV_CONTAINER="valori-private-metrics-smoke-test"
docker rm -f "$PRIV_CONTAINER" >/dev/null 2>&1 || true
docker run -d --name "$PRIV_CONTAINER" \
  -p 13910:3000 -p 13911:9091 \
  -e VALORI_DIM=8 \
  -e VALORI_BIND=0.0.0.0:3000 \
  -e VALORI_METRICS_ENABLED=1 \
  -e VALORI_METRICS_BIND=0.0.0.0:9091 \
  "$IMAGE" >/dev/null

if wait_http "http://localhost:13910/health" 30; then
  PUBLIC_METRICS_STATUS=$(curl -s -o /dev/null -w '%{http_code}' "http://localhost:13910/metrics")
  if [[ "$PUBLIC_METRICS_STATUS" == "404" ]]; then
    _pass "public port /metrics returns 404 when VALORI_METRICS_ENABLED=1"
  else
    _fail "public port /metrics returned ${PUBLIC_METRICS_STATUS}, expected 404"
  fi

  if wait_http "http://localhost:13911/metrics" 15; then
    PRIVATE_METRICS_STATUS=$(curl -s -o /dev/null -w '%{http_code}' "http://localhost:13911/metrics")
    if [[ "$PRIVATE_METRICS_STATUS" == "200" ]]; then
      _pass "private listener :9091/metrics returns 200"
    else
      _fail "private listener /metrics returned ${PRIVATE_METRICS_STATUS}, expected 200"
    fi
  else
    _fail "private metrics listener never became reachable"
  fi

  PUBLIC_HEALTH_STATUS=$(curl -s -o /dev/null -w '%{http_code}' "http://localhost:13910/health")
  if [[ "$PUBLIC_HEALTH_STATUS" == "200" ]]; then
    _pass "GET /health unaffected on the public port (still 200)"
  else
    _fail "GET /health broken on the public port (${PUBLIC_HEALTH_STATUS})"
  fi
else
  _fail "private-metrics test container never became reachable"
fi
docker rm -f "$PRIV_CONTAINER" >/dev/null 2>&1 || true

# =============================================================================
section "Resource snapshot (informational)"
# =============================================================================

docker stats --no-stream "$VALORI_CONTAINER_NAME" "$PROMETHEUS_CONTAINER_NAME" "$GRAFANA_CONTAINER_NAME" 2>/dev/null || true

# =============================================================================
section "Summary"
# =============================================================================

echo -e "${GREEN}${PASS} passed${RESET}, ${RED}${FAIL} failed${RESET}"
if [[ $FAIL -gt 0 ]]; then
  echo -e "\n${RED}Failures:${RESET}"
  for f in "${FAILURES[@]}"; do echo "  - $f"; done
  exit 1
fi
exit 0
