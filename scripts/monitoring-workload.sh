#!/usr/bin/env bash
# =============================================================================
# Valori — representative workload generator for dashboard verification
# =============================================================================
#
# Drives real traffic (vector + graph + GraphRAG) against a running node so
# Prometheus has enough scraped samples to render meaningful rate()/
# histogram_quantile() panels. Does NOT touch any existing collection — it
# creates its own, uniquely named, isolated collection and leaves it behind
# for inspection (delete it yourself with the printed command when done).
#
# Usage:
#   ./scripts/monitoring-workload.sh [BASE_URL] [DURATION_SECS]
#   BASE_URL       default http://localhost:3000
#   DURATION_SECS  default 180 (3 minutes — several 15s scrape intervals
#                  and enough samples for a 5m rate() window)
#
# Requirements: curl, python3
# =============================================================================

set -uo pipefail

BASE="${1:-http://localhost:3000}"
DURATION="${2:-180}"
COLLECTION="monitoring-workload-$(date +%s)"
DIM=8

echo "Target:     $BASE"
echo "Collection: $COLLECTION (dim=$DIM, isolated — not an existing collection)"
echo "Duration:   ${DURATION}s"
echo ""

vec() {  # vec seed -> deterministic unit vector, dim=$DIM
  python3 -c "
import math, random
random.seed($1)
v=[random.gauss(0,1) for _ in range($DIM)]
n=math.sqrt(sum(x*x for x in v)) or 1
print('['+','.join(f'{x/n:.6f}' for x in v)+']')
"
}

curl -s -X POST "$BASE/v1/namespaces" -H 'Content-Type: application/json' \
  -d "{\"name\":\"$COLLECTION\",\"dimension\":$DIM,\"metric\":\"squared_l2\"}" >/dev/null

END=$(( $(date +%s) + DURATION ))
i=0
record_ids=()
node_ids=()

while [ "$(date +%s)" -lt "$END" ]; do
  i=$((i + 1))

  # Vector insert
  v=$(vec "$i")
  INSERT_RESP=$(curl -s -X POST "$BASE/v1/records" -H 'Content-Type: application/json' \
    -d "{\"values\":${v},\"collection\":\"${COLLECTION}\"}")
  rid=$(echo "$INSERT_RESP" | python3 -c "import json,sys; print(json.load(sys.stdin).get('id',''))" 2>/dev/null)
  [ -n "$rid" ] && record_ids+=("$rid")

  # Batch insert every 5th iteration
  if (( i % 5 == 0 )); then
    batch=$(python3 -c "
import math, random
rows=[]
for s in range(5):
    random.seed(s + $i*100)
    vv=[random.gauss(0,1) for _ in range($DIM)]
    n=math.sqrt(sum(x*x for x in vv)) or 1
    rows.append('['+','.join(f'{x/n:.6f}' for x in vv)+']')
print('['+','.join(rows)+']')
")
    curl -s -X POST "$BASE/v1/vectors/batch-insert" -H 'Content-Type: application/json' \
      -d "{\"batch\":${batch},\"collection\":\"${COLLECTION}\"}" >/dev/null
  fi

  # Search
  curl -s -X POST "$BASE/v1/search" -H 'Content-Type: application/json' \
    -d "{\"query\":${v},\"k\":3,\"collection\":\"${COLLECTION}\"}" >/dev/null

  # Graph: a document node + a chunk node + an edge between them every iteration
  DOC_RESP=$(curl -s -X POST "$BASE/v1/graph/node" -H 'Content-Type: application/json' \
    -d "{\"kind\":0,\"collection\":\"${COLLECTION}\"}")
  doc_id=$(echo "$DOC_RESP" | python3 -c "import json,sys; print(json.load(sys.stdin).get('node_id',''))" 2>/dev/null)
  CHUNK_RESP=$(curl -s -X POST "$BASE/v1/graph/node" -H 'Content-Type: application/json' \
    -d "{\"kind\":1,\"collection\":\"${COLLECTION}\"}")
  chunk_id=$(echo "$CHUNK_RESP" | python3 -c "import json,sys; print(json.load(sys.stdin).get('node_id',''))" 2>/dev/null)

  if [ -n "$doc_id" ] && [ -n "$chunk_id" ]; then
    node_ids+=("$doc_id")
    curl -s -X POST "$BASE/v1/graph/edge" -H 'Content-Type: application/json' \
      -d "{\"from\":${doc_id},\"to\":${chunk_id},\"kind\":0,\"collection\":\"${COLLECTION}\"}" >/dev/null

    # Traversal from the document node
    curl -s -G "$BASE/v1/graph/query" \
      --data-urlencode "start=${doc_id}" \
      --data-urlencode "collection=${COLLECTION}" >/dev/null
  fi

  # GraphRAG every 3rd iteration (vector + graph expansion in one call)
  if (( i % 3 == 0 )); then
    curl -s -X POST "$BASE/v1/graphrag" -H 'Content-Type: application/json' \
      -d "{\"query_vector\":${v},\"k\":3,\"depth\":2,\"collection\":\"${COLLECTION}\"}" >/dev/null
  fi

  # Occasional delete to exercise the delete counter (every 7th, once we have records)
  if (( i % 7 == 0 )) && [ "${#record_ids[@]}" -gt 0 ]; then
    del_id="${record_ids[0]}"
    record_ids=("${record_ids[@]:1}")
    curl -s -X POST "$BASE/v1/delete" -H 'Content-Type: application/json' \
      -d "{\"id\":${del_id},\"collection\":\"${COLLECTION}\"}" >/dev/null
  fi

  sleep 1
done

echo "Generated ~$i iterations of traffic over ${DURATION}s against collection '${COLLECTION}'."
echo "Delete it when done inspecting dashboards:"
echo "  curl -s -X DELETE '${BASE}/v1/namespaces/${COLLECTION}'"
