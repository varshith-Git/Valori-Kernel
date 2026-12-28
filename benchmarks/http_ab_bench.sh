#!/bin/bash
# Phase 2 WP2.9 — concurrent HTTP benchmark harness for a single valori-node
# binary (search / single-insert, concurrency 1/8/32, plus one run with
# concurrent /metrics scraping). Uses `ab` (Apache Bench) — no Python FFI
# extension required. See docs/OBSERVABILITY.md's "Concurrent benchmark
# results" section for the methodology and results this script produced.
#
# Usage: http_ab_bench.sh <binary_path> <port> <label> <out_dir>
#
# To compare against a baseline (e.g. main):
#   git worktree add /tmp/valori-main-baseline main
#   cargo build --release -p valori-node
#   (cd /tmp/valori-main-baseline && cargo build --release -p valori-node)
#   ./benchmarks/http_ab_bench.sh target/release/valori-node 3301 after /tmp/bench_out
#   ./benchmarks/http_ab_bench.sh /tmp/valori-main-baseline/target/release/valori-node \
#       3302 before /tmp/bench_out
set -euo pipefail
BIN="$1"
PORT="$2"
LABEL="$3"
OUT="$4"
mkdir -p "$OUT"
HERE="$(cd "$(dirname "$0")" && pwd)"

export VALORI_BIND="127.0.0.1:${PORT}"
export VALORI_MAX_RECORDS=2000000
export VALORI_MAX_NODES=1000
export VALORI_MAX_EDGES=1000
unset VALORI_EVENT_LOG_PATH VALORI_SNAPSHOT_PATH VALORI_AUTH_TOKEN VALORI_METRICS_ENABLED || true

"$BIN" > "$OUT/${LABEL}.server.log" 2>&1 &
SERVER_PID=$!
echo "started $LABEL pid=$SERVER_PID on port $PORT"

for i in $(seq 1 50); do
  if curl -s "http://127.0.0.1:${PORT}/health" > /dev/null 2>&1; then break; fi
  sleep 0.2
done

curl -s -X POST "http://127.0.0.1:${PORT}/v1/namespaces" \
  -H 'content-type: application/json' \
  -d '{"name":"bench","dimension":8,"metric":"squared_l2"}' > /dev/null

for i in $(seq 1 20); do
  curl -s -X POST "http://127.0.0.1:${PORT}/v1/records" \
    -H 'content-type: application/json' \
    -d '{"values":[0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8],"collection":"bench"}' > /dev/null
done

echo "=== $LABEL: GET /v1/namespaces (baseline, concurrency 8) ==="
ab -q -n 2000 -c 8 "http://127.0.0.1:${PORT}/v1/namespaces" 2>&1 \
  | grep -E "Requests per second|Time per request|Failed requests|50%|95%|99%" \
  | tee "$OUT/${LABEL}_baseline_c8.txt"

for C in 1 8 32; do
  echo "=== $LABEL: POST /search, concurrency $C ==="
  ab -q -n 2000 -c "$C" -p "$HERE/search.json" -T application/json \
    "http://127.0.0.1:${PORT}/search" 2>&1 \
    | grep -E "Requests per second|Time per request|Failed requests|50%|95%|99%" \
    | tee "$OUT/${LABEL}_search_c${C}.txt"
done

for C in 1 8 32; do
  echo "=== $LABEL: POST /v1/records (insert), concurrency $C ==="
  ab -q -n 2000 -c "$C" -p "$HERE/insert.json" -T application/json \
    "http://127.0.0.1:${PORT}/v1/records" 2>&1 \
    | grep -E "Requests per second|Time per request|Failed requests|50%|95%|99%" \
    | tee "$OUT/${LABEL}_insert_c${C}.txt"
done

echo "=== $LABEL: POST /search, concurrency 8, WITH concurrent /metrics scraping ==="
( while true; do curl -s "http://127.0.0.1:${PORT}/metrics" > /dev/null 2>&1; sleep 0.1; done ) &
SCRAPE_PID=$!
ab -q -n 2000 -c 8 -p "$HERE/search.json" -T application/json \
  "http://127.0.0.1:${PORT}/search" 2>&1 \
  | grep -E "Requests per second|Time per request|Failed requests|50%|95%|99%" \
  | tee "$OUT/${LABEL}_search_c8_with_scraping.txt"
kill "$SCRAPE_PID" 2>/dev/null || true

METRICS_SIZE=$(curl -s "http://127.0.0.1:${PORT}/metrics" | wc -c)
SERIES_COUNT=$(curl -s "http://127.0.0.1:${PORT}/metrics" | grep -cv '^#')
echo "metrics payload bytes: $METRICS_SIZE, series count: $SERIES_COUNT" | tee "$OUT/${LABEL}_metrics_size.txt"

RSS_KB=$(ps -o rss= -p "$SERVER_PID" | tr -d ' ')
echo "RSS KB: $RSS_KB" | tee "$OUT/${LABEL}_rss.txt"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
echo "$LABEL done"
