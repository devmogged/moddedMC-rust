#!/usr/bin/env python3
"""Batched stock-qualification backlog sweep planner and open draft PR auditor."""

from __future__ import annotations

import argparse
from collections import defaultdict
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import subprocess
import sys
from typing import Any

import importer_cohort as cohort
import port_context as context
import port_lanes
import port_preflight

CLIENT_LINK_RE = re.compile(r"tests/client/([a-z0-9_/-]+)\.txt")
NATIVE_LINK_RE = re.compile(r"tests/scenarios/([a-z0-9_-]+)\.txt")
IMPORTER_PR_RE = re.compile(r"^(?:feat|fix|perf|refactor|test|chore)\((?:importer|port-import|queue)\):", re.IGNORECASE)


def _passing_native_cases(root: Path) -> set[str]:
    passed: set[str] = set()
    batches = root / "run" / "native-batches"
    if not batches.is_dir():
        return passed
    for folder in batches.iterdir():
        if not folder.is_dir():
            continue
        for rcpt in folder.glob("*.result.json"):
            if rcpt.name == "result.json":
                continue
            try:
                data = json.loads(rcpt.read_text(encoding="utf-8"))
                if data.get("status") == "passed":
                    passed.add(rcpt.name.removesuffix(".result.json"))
            except (OSError, ValueError):
                continue
    return passed


def scan_qualification_backlog(root: Path, *, max_batch_size: int = 6) -> dict[str, Any]:
    """Find unchecked mechanics with linked stock fixtures and group them into warm-eligible sweep batches."""
    root = Path(root).resolve()
    mechanics_md = root / "docs" / "MECHANICS.md"
    if not mechanics_md.is_file():
        return {"error": "docs/MECHANICS.md not found", "batches": [], "blocked": []}

    native_passed = _passing_native_cases(root)
    candidates: list[dict[str, Any]] = []
    heading = ""
    for lineno, raw in enumerate(mechanics_md.read_text(encoding="utf-8-sig").splitlines(), 1):
        if raw.startswith("## "):
            heading = raw[3:].strip()
            continue
        if not re.match(r"^\s*-\s+\[\s\]\s+", raw):
            continue
        stocks = sorted(set(CLIENT_LINK_RE.findall(raw)))
        if not stocks:
            continue
        natives = sorted(set(NATIVE_LINK_RE.findall(raw)))
        candidates.append({
            "heading": heading,
            "line": lineno,
            "native_fixtures": natives,
            "native_locally_passed": [n for n in natives if n in native_passed],
            "stock_fixtures": stocks,
        })

    grouped: dict[tuple[str, ...], list[str]] = defaultdict(list)
    seen_stock: set[str] = set()
    blocked: list[dict[str, Any]] = []
    warm_modes: dict[str, str] = {}

    for row in candidates:
        for name in row["stock_fixtures"]:
            if name in seen_stock:
                continue
            seen_stock.add(name)
            path = root / "tests" / "client" / f"{name}.txt"
            if not path.is_file():
                blocked.append({"scenario": name, "reason": "missing fixture file"})
                continue
            lines = path.read_text(encoding="utf-8-sig").splitlines()
            issues = port_preflight.preflight_stock_scenario(path, root=root)
            if issues:
                blocked.append({"scenario": name, "reason": issues[0]["error"]})
                continue
            try:
                declared, _ = cohort.stock_fixture_sources(root, path, lines=lines)
            except ValueError as exc:
                blocked.append({"scenario": name, "reason": str(exc)})
                continue
            kit_key = tuple(sorted(declared)) if declared else ("<undeclared-kit>",)
            warm_modes[name] = cohort.stock_warm_admission(path, lines=lines)
            grouped[kit_key].append(name)

    batches: list[dict[str, Any]] = []
    for kit_key, names in sorted(grouped.items()):
        # Split warm-reusable fixtures into warm batches of <= max_batch_size; keep singletons separate.
        warm_pool: list[str] = []
        for name in sorted(names):
            mode = warm_modes.get(name, "single")
            if mode == "single":
                batches.append({
                    "packages": list(kit_key),
                    "mode": "cold-single",
                    "scenarios": [name],
                })
            else:
                if warm_pool and (mode == "fresh" or len(warm_pool) >= max_batch_size):
                    batches.append({
                        "packages": list(kit_key),
                        "mode": "warm-batch" if len(warm_pool) > 1 else "warm-single",
                        "scenarios": warm_pool,
                    })
                    warm_pool = []
                warm_pool.append(name)
        if warm_pool:
            batches.append({
                "packages": list(kit_key),
                "mode": "warm-batch" if len(warm_pool) > 1 else "warm-single",
                "scenarios": warm_pool,
            })

    return {
        "unchecked_mechanics_with_stock_links": len(candidates),
        "unique_stock_fixtures_ready": len(seen_stock) - len(blocked),
        "blocked_fixtures": len(blocked),
        "batches_planned": len(batches),
        "native_locally_passed_count": len(native_passed),
        "batches": batches,
        "blocked": blocked[:32],
    }


def _check_summary(rollup: list[dict[str, Any]] | None) -> tuple[str, int, int, int]:
    if not rollup:
        return "none", 0, 0, 0
    passed = failed = pending = 0
    for item in rollup:
        state = (item.get("conclusion") or item.get("state") or "").upper()
        if state in ("SUCCESS", "NEUTRAL", "SKIPPED"):
            passed += 1
        elif state in ("FAILURE", "ERROR", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"):
            failed += 1
        else:
            pending += 1
    if failed:
        return "failing", passed, failed, pending
    if pending:
        return "pending", passed, failed, pending
    return "passing", passed, failed, pending


def audit_open_prs(
    root: Path,
    *,
    pr_data: list[dict[str, Any]] | None = None,
    stale_days: int = 7,
    now_ts: float | None = None,
) -> dict[str, Any]:
    """Audit open PRs (especially drafts) into merge-ready, needs-work, and stale buckets."""
    if pr_data is None:
        cmd = [
            "gh", "pr", "list", "--state", "open", "--limit", "60", "--json",
            "number,title,isDraft,headRefName,author,createdAt,updatedAt,mergeable,statusCheckRollup,reviewDecision",
        ]
        res = subprocess.run(cmd, cwd=str(root), capture_output=True, text=True, check=True, timeout=30)
        pr_data = json.loads(res.stdout)

    now = now_ts if now_ts is not None else datetime.now(timezone.utc).timestamp()
    stale_cutoff = now - stale_days * 86400

    buckets: dict[str, list[dict[str, Any]]] = {
        "ready_to_merge": [],
        "draft_ci_passing": [],
        "draft_ci_failing_or_conflict": [],
        "draft_stale": [],
        "open_needs_attention": [],
    }
    importer_prs = 0
    porting_prs = 0

    for pr in pr_data:
        title = pr.get("title", "")
        is_importer = bool(IMPORTER_PR_RE.match(title))
        if is_importer:
            importer_prs += 1
        else:
            porting_prs += 1

        check_state, c_pass, c_fail, c_pend = _check_summary(pr.get("statusCheckRollup"))
        mergeable = (pr.get("mergeable") or "UNKNOWN").upper()
        review = (pr.get("reviewDecision") or "").upper()
        updated_str = pr.get("updatedAt") or ""
        try:
            updated_ts = datetime.fromisoformat(updated_str.replace("Z", "+00:00")).timestamp() if updated_str else now
        except ValueError:
            updated_ts = now
        age_days = round(max(0.0, (now - updated_ts) / 86400.0), 1)

        summary = {
            "number": pr["number"],
            "title": title,
            "draft": bool(pr.get("isDraft")),
            "branch": pr.get("headRefName", ""),
            "author": (pr.get("author") or {}).get("login", ""),
            "scope": "importer" if is_importer else "porting",
            "checks": check_state,
            "checks_detail": f"{c_pass}p/{c_fail}f/{c_pend}q",
            "mergeable": mergeable,
            "review": review or "NONE",
            "age_days": age_days,
        }

        if not summary["draft"]:
            if check_state == "passing" and mergeable == "MERGEABLE" and review != "CHANGES_REQUESTED":
                buckets["ready_to_merge"].append(summary)
            else:
                buckets["open_needs_attention"].append(summary)
        else:
            if check_state == "failing" or mergeable == "CONFLICTING":
                buckets["draft_ci_failing_or_conflict"].append(summary)
            elif updated_ts < stale_cutoff:
                buckets["draft_stale"].append(summary)
            elif check_state == "passing" and mergeable != "CONFLICTING":
                buckets["draft_ci_passing"].append(summary)
            else:
                buckets["draft_stale" if age_days >= stale_days else "draft_ci_failing_or_conflict"].append(summary)

    total = len(pr_data)
    return {
        "total_open_prs": total,
        "draft_count": sum(1 for pr in pr_data if pr.get("isDraft")),
        "ready_count": sum(1 for pr in pr_data if not pr.get("isDraft")),
        "importer_pr_count": importer_prs,
        "porting_pr_count": porting_prs,
        "importer_pr_share_pct": round(100.0 * importer_prs / total, 1) if total else 0.0,
        "counts": {k: len(v) for k, v in buckets.items()},
        "buckets": buckets,
        "git_importer_share": port_lanes.audit_git_importer_share(root, limit=100),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=context.ROOT)
    parser.add_argument("--backlog", action="store_true", help="Plan batched stock qualification sweep over unchecked mechanics")
    parser.add_argument("--prs", action="store_true", help="Audit open draft/ready PRs via GitHub CLI")
    parser.add_argument("--max-batch-size", type=int, default=6)
    parser.add_argument("--stale-days", type=int, default=7)
    args = parser.parse_args(argv)
    if not (args.backlog or args.prs):
        args.backlog = args.prs = True
    out: dict[str, Any] = {}
    if args.backlog:
        out["backlog"] = scan_qualification_backlog(args.root, max_batch_size=args.max_batch_size)
    if args.prs:
        out["prs"] = audit_open_prs(args.root, stale_days=args.stale_days)
    print(json.dumps(out, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
