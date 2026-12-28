#!/usr/bin/env python3
"""Validate every Grafana dashboard JSON file Phase 4's monitoring profile ships.

Checked, not just parsed: each file must be valid JSON and carry the fields
Grafana's file provisioner (monitoring/grafana/provisioning/dashboards/) requires
to load it — title, panels, uid. Used by CI (monitoring-validation.yml) and
locally before committing a dashboard change.
"""
import glob
import json
import sys


def main() -> int:
    paths = sorted(glob.glob("monitoring/grafana/dashboards/*.json"))
    if not paths:
        print("no dashboard JSON files found under monitoring/grafana/dashboards/")
        return 1

    failed = False
    for path in paths:
        try:
            with open(path) as fh:
                dashboard = json.load(fh)
        except json.JSONDecodeError as exc:
            print(f"  FAIL: {path}: invalid JSON ({exc})")
            failed = True
            continue

        missing = [key for key in ("title", "panels", "uid") if key not in dashboard]
        if missing:
            print(f"  FAIL: {path}: missing required field(s): {', '.join(missing)}")
            failed = True
            continue

        print(f"  OK: {dashboard['uid']} ({len(dashboard['panels'])} panels)")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
