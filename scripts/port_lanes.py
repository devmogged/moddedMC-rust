#!/usr/bin/env python3
"""High-ROI lane policy: at most 1 dedicated importer lane while 5 lanes port and qualify mechanics."""

from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import sys
from typing import Any

DEFAULT_MAX_IMPORTER_LANES = 1
DEFAULT_FLEET_LANES = 6
IMPORTER_LANE_NAMES = frozenset({"importer", "port-importer", "generalizer"})
IMPORTER_COMMIT_RE = re.compile(r"^[a-f0-9]+\s+(?:feat|fix|perf|refactor|test|chore)\((?:importer|port-import|queue)\):", re.IGNORECASE)


def classify_lane_role(lane: str, explicit_role: str | None = None) -> str:
    if explicit_role in ("importer", "porting"):
        return explicit_role
    norm = (lane or "").strip().lower()
    if norm in IMPORTER_LANE_NAMES or norm.startswith("importer-") or norm.endswith("-importer"):
        return "importer"
    return "porting"


def evaluate_lane_policy(
    in_flight_by_lane: dict[str, dict[str, int]],
    recent_submissions_by_lane: dict[str, int] | None = None,
    *,
    max_importer_lanes: int = DEFAULT_MAX_IMPORTER_LANES,
    fleet_size: int = DEFAULT_FLEET_LANES,
) -> dict[str, Any]:
    """Audit active and recent lane distribution against the 1-importer / 5-porting policy."""
    active_importer = sorted(
        lane for lane, counts in in_flight_by_lane.items()
        if counts.get("total", 0) > 0 and classify_lane_role(lane) == "importer"
    )
    active_porting = sorted(
        lane for lane, counts in in_flight_by_lane.items()
        if counts.get("total", 0) > 0 and classify_lane_role(lane) == "porting"
    )

    recent = recent_submissions_by_lane or {}
    importer_subs = sum(cnt for lane, cnt in recent.items() if classify_lane_role(lane) == "importer")
    porting_subs = sum(cnt for lane, cnt in recent.items() if classify_lane_role(lane) == "porting")
    total_subs = importer_subs + porting_subs
    importer_share_pct = round(100.0 * importer_subs / total_subs, 1) if total_subs else 0.0
    target_max_share_pct = round(100.0 * max_importer_lanes / max(1, fleet_size), 1)

    violations: list[str] = []
    if len(active_importer) > max_importer_lanes:
        violations.append(
            f"{len(active_importer)} active importer lanes ({', '.join(active_importer)}) "
            f"exceed cap of {max_importer_lanes}; redirect extra lanes to porting/qualification"
        )
    if total_subs >= 10 and importer_share_pct > target_max_share_pct + 5.0:
        violations.append(
            f"importer submission share {importer_share_pct}% exceeds target {target_max_share_pct}% "
            f"({importer_subs}/{total_subs} recent jobs)"
        )

    return dict(
        policy=dict(
            max_importer_lanes=max_importer_lanes,
            porting_lanes=max(1, fleet_size - max_importer_lanes),
            target_max_importer_share_pct=target_max_share_pct,
        ),
        active_importer_lanes=active_importer,
        active_porting_lanes=active_porting,
        recent_importer_submissions=importer_subs,
        recent_porting_submissions=porting_subs,
        importer_share_pct=importer_share_pct,
        compliant=not violations,
        violations=violations,
    )


def audit_git_importer_share(root: Path, *, limit: int = 100, ref: str = "HEAD") -> dict[str, Any]:
    """Measure importer-scoped commit share over the last `limit` commits."""
    res = subprocess.run(
        ["git", "-C", str(root), "log", f"-n{limit}", "--oneline", ref],
        capture_output=True, text=True, check=True, timeout=15,
    )
    lines = [l.strip() for l in res.stdout.splitlines() if l.strip()]
    importer = [l for l in lines if IMPORTER_COMMIT_RE.match(l)]
    scopes: Counter[str] = Counter()
    for l in lines:
        m = re.match(r"^[a-f0-9]+\s+\w+\(([^)]+)\):", l)
        scopes[m.group(1) if m else "other"] += 1
    total = len(lines)
    share = round(100.0 * len(importer) / total, 1) if total else 0.0
    return dict(
        ref=ref,
        commits_sampled=total,
        importer_commits=len(importer),
        porting_and_other_commits=total - len(importer),
        importer_share_pct=share,
        target_max_share_pct=round(100.0 * DEFAULT_MAX_IMPORTER_LANES / DEFAULT_FLEET_LANES, 1),
        top_scopes=dict(scopes.most_common(10)),
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--commits", type=int, default=100)
    parser.add_argument("--ref", default="HEAD")
    args = parser.parse_args(argv)
    print(json.dumps(audit_git_importer_share(args.root, limit=args.commits, ref=args.ref), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
