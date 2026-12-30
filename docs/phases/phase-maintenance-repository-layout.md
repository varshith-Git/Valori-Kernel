# Repository layout and path changes

## Goal

Make it easier to find the files needed to build Valori and keep historical reports together.

## Delivered

The root now contains 23 files and 22 directories, down from 45 files and 23 directories.
Use these paths in local scripts and bookmarks.

| Previous location | Current location |
| --- | --- |
| `PHASE_1_*.md` and `WP*.md` | [Production readiness reports](README.md#production-readiness) |
| `ARCHITECTURE_AUDIT.md` and `knowledge/` | [Architecture audit](../reviews/ARCHITECTURE_AUDIT.md) and [historical module reviews](../reviews/legacy-modules/) |
| `architecture.md` and `INVARIANTS.md` | [Overview](../architecture/overview.md) and [invariants](../architecture/invariants.md) |
| Root `COMPATIBILITY.md` | [Platform policy](../architecture/platform-compatibility.md). [Cluster upgrade rules](../COMPATIBILITY.md) stayed in place. |
| `PERFORMANCE.md` | [Performance guide](../performance.md) |
| `dev-setup.sh` and `start-local-cluster.sh` | [Setup](../../scripts/dev-setup.sh) and [cluster launcher](../../scripts/start-local-cluster.sh) |
| `docker-compose.test.yml` and `docker-compose.shard-test.yml` | [Integration tests](../../deploy/compose/docker-compose.test.yml) and [shard tests](../../deploy/compose/docker-compose.shard-test.yml) |

## Findings

The web app, desktop and TypeScript SDK install their own packages. The root npm files declared only an unused dependency. The SDK generators read [their own version lock](../../sdk/generator.lock.json). The cleanup removed the unused root configuration, a profiler capture, an empty marker and a local namespace map. Six S11 results had identical copies. The [results directory](../../benchmarks/capacity/results/) retains each distinct result.

## Validation

At `6e3b3ee5`, [GitHub Actions](https://github.com/varshith-Git/Valori-Kernel/actions/runs/52803386100/job/163446363404) ran `cargo test -p valori-kernel -p valori-node -p valori-engine`. Across the three crates, 730 tests passed, 0 failed and 2 were ignored.

Both test configurations passed Compose schema validation. Their six service definitions matched the originals after resolving build contexts. Both launchers passed Bash syntax and working-directory checks. Offline npm dry runs passed in all three package directories. A dry run checks dependency resolution without installing packages.

To verify Compose locally, run these commands from the repository root.

```sh
docker compose -f deploy/compose/docker-compose.test.yml config --quiet
docker compose -f deploy/compose/docker-compose.shard-test.yml config --quiet
```

## Follow-ups

Update external bookmarks and scripts that use the previous paths. The published SciFact graph, data and test fixtures remain in place.
