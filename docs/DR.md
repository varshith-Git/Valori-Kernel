# Disaster Recovery & Multi-Region Runbook

---

## Recovery objectives

| Scenario | Target RTO | Target RPO |
|---|---|---|
| Single node failure (3-node cluster) | 0 (automatic failover) | 0 |
| Full cluster loss, snapshot on S3 | < 15 min | Last snapshot interval |
| Full cluster loss, no snapshot | N/A — manual WAL replay | Last WAL entry |
| Region failure, cross-region replica | < 5 min | ~1 replication lag |

---

## 1. Single node failure (cluster auto-recovery)

No operator action required for a minority failure in a 3-node cluster.

```
Timeline:
  T+0s    Node 2 crashes.
  T+0–5s  Remaining nodes detect heartbeat timeout (raft election timeout).
  T+5s    New leader elected; cluster resumes writes.
  T+Xs    Node 2 restarts, rejoins as learner, catches up via snapshot or log tail.
  T+Ys    Node 2 promoted back to voter automatically.
```

**Verify recovery:**
```bash
curl http://node1:3000/v1/cluster/status
# → leader: node1, members: [1, 3], learners: [2]   (while node2 catches up)
# → leader: node1, members: [1, 2, 3]               (after promotion)
```

---

## 2. Snapshot to object storage (backup)

**WP5 update:** the hand-rolled `aws s3 cp` + `sort | head -n -7 | xargs rm` script
this section used to show is gone. It bypassed `manifest.json` entirely — it
deleted `.snap`/`.hash` objects directly, with no way to know whether the
object it was about to delete was the one `manifest.json` currently names as
current, and no generation/fencing awareness at all. That is exactly the
"count-based deletion that can break recovery chains" WP5 §2/§3 warn against,
it predates the real object-store integration below, and it never actually
exercised the configured backend's real client library — favor the
node's own `VALORI_OBJECT_STORE_URL` integration instead, which:

* uploads the snapshot, rewrites `manifest.json` to name it current, **then**
  prunes — so the manifest can never be left pointing at a snapshot that is
  about to be deleted, and the snapshot just uploaded is mathematically never
  among the ones pruning removes (it is always the newest);
* works identically against local filesystem, AWS S3, Backblaze B2, and any
  other S3-compatible backend OpenDAL supports — nothing below is specific to
  one provider.

### Automated snapshot + upload

```bash
#!/usr/bin/env bash
# snapshot_to_object_store.sh — runs on the leader (or the one standalone node).
set -euo pipefail

VALORI_URL="${VALORI_URL:-http://localhost:3000}"
# The node itself must already have VALORI_OBJECT_STORE_URL configured
# (s3://, b2://, or file:// — see AGENTS.md's env var table) — this script
# only triggers the upload, it never touches object-store credentials.
curl -sf -X POST "$VALORI_URL/v1/storage/snapshots/upload" | tee /dev/stderr \
  | python3 -c "import sys,json; r=json.load(sys.stdin); print(f\"uploaded {r['key']} hash={r['state_hash']} pruned={r['pruned']}\")"
```

**Kubernetes CronJob:**
```yaml
apiVersion: batch/v1
kind: CronJob
metadata:
  name: valori-snapshot
spec:
  schedule: "0 */6 * * *"    # every 6 hours
  jobTemplate:
    spec:
      template:
        spec:
          containers:
          - name: snap
            image: curlimages/curl
            command: ["/bin/sh", "-c", "curl -sf -X POST http://valori-leader:3000/v1/storage/snapshots/upload"]
          restartPolicy: OnFailure
```

`VALORI_OBJECT_STORE_KEEP` (default 7) controls how many snapshots the upload
call retains — see `AGENTS.md`'s env var table. There is deliberately no
equivalent for WAL segments: see "WAL retention" below.

### Archiving WAL segments for point-in-time recovery

A snapshot alone only recovers state as of the last upload. To recover
exactly up to the moment of failure, sealed (rotated) WAL segments also need
to be archived — WP5 closed the one missing half of this (download; archive
and listing already existed):

```bash
# Archive a sealed segment (the node reads it from local disk and uploads it
# itself — never pass raw bytes over the wire):
curl -sf -X POST "$VALORI_URL/v1/storage/wal/archive" \
  -H 'content-type: application/json' \
  -d '{"path": "/data/events.log.000001"}'

# List what is archived:
curl -sf "$VALORI_URL/v1/storage/wal"

# Pull one back down (for the manual replay procedure in §3 below):
curl -sf "$VALORI_URL/v1/storage/wal/download?key=wal/events.log.000001" -o segment.000001
```

### WAL retention — deliberately not automated

There is no WAL-pruning endpoint, and this is not an oversight: safely
deleting an archived WAL segment requires knowing the earliest segment any
*retained* snapshot would need to replay forward from, and that binding
(a snapshot's chain-head position) is not yet recorded anywhere a pruner
could check it — `docs/DURABILITY.md`'s "Snapshots" section names this as a
real, deferred gap (snapshot-to-WAL-chain-head binding). Per WP5 §3's own
instruction — "if safe deletion eligibility cannot be established, retain
the WAL and report the limitation" — that is exactly what this repo does
today: WAL segments accumulate in object storage until an operator prunes
them by hand, with the judgment a human and not a count-based script
provides. Building automatic pruning before that binding exists would risk
deleting a segment a retained snapshot still needs, which is a worse
failure than unbounded storage growth.

---

## 3. Restore from S3 snapshot

### Step-by-step full cluster restore

```bash
# 1. Download the most recent snapshot
LATEST=$(aws s3 ls s3://your-valori-backups/snapshots/ \
  | grep '\.snap$' | sort | tail -1 | awk '{print $4}')
aws s3 cp "s3://your-valori-backups/snapshots/${LATEST}" /tmp/restore.snap
aws s3 cp "s3://your-valori-backups/snapshots/${LATEST%.snap}.hash" /tmp/restore.hash

EXPECTED_HASH=$(cat /tmp/restore.hash)
echo "Restoring from: ${LATEST}"
echo "Expected hash:  ${EXPECTED_HASH}"

# 2. Start a single fresh node (no cluster, no WAL)
docker run --rm -d \
  --name valori-restore \
  -p 3000:3000 \
  -e VALORI_DIM=384 \
  -e VALORI_MAX_RECORDS=2000000 \
  valori-node:latest

sleep 3

# 3. Upload the snapshot
curl -sf -X POST http://localhost:3000/v1/snapshot/upload \
  -H "Content-Type: application/octet-stream" \
  --data-binary @/tmp/restore.snap

# 4. Verify the hash matches
ACTUAL_HASH=$(curl -sf http://localhost:3000/v1/proof/state \
  | python3 -c "import sys,json; print(json.load(sys.stdin)['final_state_hash'])")

if [ "$ACTUAL_HASH" = "$EXPECTED_HASH" ]; then
  echo "✓  Hash verified — restore is bit-exact"
else
  echo "✗  HASH MISMATCH — do not proceed"
  echo "   Expected: $EXPECTED_HASH"
  echo "   Got:      $ACTUAL_HASH"
  exit 1
fi

# 5. Bootstrap remaining cluster nodes from this node's snapshot
# (openraft's InstallSnapshot RPC handles distribution automatically)
```

---

## 4. Cross-region active-passive

### Architecture

```
Region A (primary)          Region B (DR)
┌─────────────────────┐     ┌─────────────────────┐
│  node-1 (leader)    │     │  node-4 (learner)   │
│  node-2 (follower)  │────►│  node-5 (learner)   │
│  node-3 (follower)  │     └─────────────────────┘
└─────────────────────┘     (read-only DR replica)
```

Nodes in Region B are added as **learners** (non-voting members). They receive
all log entries via the standard Raft AppendEntries flow but do not participate
in leader elections, so a Region B network partition cannot cause a split-brain.

### Adding DR learners

```bash
# On the Region A leader
curl -X POST http://node1-region-a:3000/v1/cluster/add-node \
  -H "Content-Type: application/json" \
  -d '{
    "node_id": 4,
    "raft_addr": "node4.region-b.internal:3100",
    "api_addr":  "node4.region-b.internal:3000",
    "learner_only": true
  }'
```

Learners consume the full replication stream. Their state hash should converge
to the leader's within one replication round-trip (typically < 100 ms over a
cross-region link with low write volume).

**Monitor convergence:**
```bash
# Region B node should report same state hash as Region A leader
HASH_A=$(curl -sf http://node1-region-a:3000/v1/proof/state | jq -r .final_state_hash)
HASH_B=$(curl -sf http://node4-region-b:3000/v1/proof/state | jq -r .final_state_hash)
[ "$HASH_A" = "$HASH_B" ] && echo "✓ regions in sync" || echo "✗ lagging"
```

### Region A failure — promoting Region B to primary

```bash
# 1. Confirm Region A is truly down (avoid split-brain before promoting)
curl http://node1-region-a:3000/v1/cluster/health   # should timeout

# 2. Promote Region B learners to voters on node4
curl -X POST http://node4-region-b:3000/v1/cluster/add-node \
  -H "Content-Type: application/json" \
  -d '{"node_id": 4, "raft_addr": "node4.region-b.internal:3100", "api_addr": "node4.region-b.internal:3000"}'

curl -X POST http://node4-region-b:3000/v1/cluster/add-node \
  -H "Content-Type: application/json" \
  -d '{"node_id": 5, "raft_addr": "node5.region-b.internal:3100", "api_addr": "node5.region-b.internal:3000"}'

# 3. Update DNS / load-balancer to route traffic to Region B
# 4. When Region A recovers, add its nodes back as learners first,
#    verify hash convergence, then promote.
```

---

## 5. Verification checklist after any restore

```bash
# 1. State hash matches the recorded pre-failure hash
curl http://localhost:3000/v1/proof/state

# 2. Record count is plausible
curl http://localhost:3000/health | jq .record_count

# 3. A known vector returns the expected top-1 hit
curl -X POST http://localhost:3000/search \
  -H "Content-Type: application/json" \
  -d '{"query": [<known_vector>], "k": 1}'

# 4. Collections are intact
curl http://localhost:3000/v1/namespaces

# 5. Cluster health (if multi-node)
curl http://localhost:3000/v1/cluster/status
```

---

## 6. Snapshot retention policy

The built-in mechanism (`VALORI_OBJECT_STORE_KEEP`, applied by `POST
/v1/storage/snapshots/upload` — see §2) is a flat "keep the N most recent"
count, safely sequenced after the manifest update as described above. It
does **not** implement day/week tiering on its own. An operator who wants
the tiered policy below needs their own external job calling
`GET /v1/storage/snapshots` and deleting specific keys by calling the node
(never the object store directly — see §2's rationale); this repo does not
ship that job.

| Snapshot age | Action |
|---|---|
| < 7 days | Keep all daily snapshots |
| 7–28 days | Keep one per week |
| > 28 days | Delete (or archive to S3 Glacier) |

Store the `.hash` file alongside every snapshot (`upload_snapshot_and_update_manifest`
already does this automatically). Never restore a snapshot without
verifying its hash — a truncated upload or S3 multipart error will produce
a snapshot whose hash check fails immediately, before any data is loaded.
