#!/usr/bin/env python3
"""Reclaim disk space from disposable importer caches and completed run directories."""

import argparse
import json
import os
import shutil
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BULKY_DIR_NAMES = frozenset({"world", "mods", "game", "x11"})
CLAIM_MARKER = ".mmc-scenario-run-claim"


def _pid_alive(pid):
    if not isinstance(pid, int) or pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except OSError:
        return False
    return True


def _has_active_process(directory):
    if (directory / CLAIM_MARKER).exists():
        return True
    for current, _, files in os.walk(directory, followlinks=False):
        if "process.json" in files:
            try:
                data = json.loads((Path(current) / "process.json").read_bytes())
                if _pid_alive(data.get("pid")):
                    return True
            except (OSError, ValueError):
                return True
    return False


def _tree_size(path):
    total = 0
    if path.is_symlink():
        return 0
    if path.is_file():
        try:
            return path.stat().st_size
        except OSError:
            return 0
    for current, _, files in os.walk(path, followlinks=False):
        for fn in files:
            p = Path(current) / fn
            if not p.is_symlink():
                try:
                    total += p.stat().st_size
                except OSError:
                    pass
    return total


def _prune_bulky_payloads(directory, *, dry_run=False):
    reclaimed = removed = 0
    for current, dirs, files in os.walk(directory, topdown=False, followlinks=False):
        cur = Path(current)
        for name in dirs:
            if name in BULKY_DIR_NAMES:
                target = cur / name
                if target.is_dir() and not target.is_symlink():
                    reclaimed += _tree_size(target)
                    removed += 1
                    if not dry_run:
                        shutil.rmtree(target, ignore_errors=True)
        for name in files:
            if name.lower().endswith(".jar"):
                target = cur / name
                if target.is_file() and not target.is_symlink():
                    try:
                        reclaimed += target.stat().st_size
                    except OSError:
                        pass
                    removed += 1
                    if not dry_run:
                        try:
                            target.unlink()
                        except OSError:
                            pass
    return reclaimed, removed


def _is_completed(entry, min_age_s, now):
    if (entry / "result.json").is_file():
        return True
    try:
        return (now - entry.stat().st_mtime) >= min_age_s
    except OSError:
        return False


def prune_workspace(root=ROOT, *, full=False, keep_recent=20, max_cache_mib=128, min_age_minutes=10, dry_run=False):
    """Prune disposable importer payloads and cap scratch caches safely."""
    root = Path(root).resolve()
    now = time.time()
    min_age_s = max(0, min_age_minutes) * 60
    reclaimed_bytes = removed_items = skipped_active = 0

    for bucket in (root / "cache/importer-cohorts", root / "run/native-batches", root / "run/importer-cohorts"):
        if not bucket.is_dir() or bucket.is_symlink():
            continue
        children = sorted((p for p in bucket.iterdir() if p.is_dir() and not p.is_symlink()),
                          key=lambda p: p.stat().st_mtime, reverse=True)
        for idx, entry in enumerate(children):
            if _has_active_process(entry):
                skipped_active += 1
                continue
            if not _is_completed(entry, min_age_s, now):
                continue
            if full and idx >= keep_recent:
                reclaimed_bytes += _tree_size(entry)
                removed_items += 1
                if not dry_run:
                    shutil.rmtree(entry, ignore_errors=True)
            else:
                rb, rc = _prune_bulky_payloads(entry, dry_run=dry_run)
                reclaimed_bytes += rb
                removed_items += rc

    run_dir = root / "run"
    if run_dir.is_dir() and not run_dir.is_symlink():
        loose = sorted((p for p in run_dir.iterdir()
                        if p.is_dir() and not p.is_symlink() and p.name.startswith("scenario-")),
                       key=lambda p: p.stat().st_mtime, reverse=True)
        for idx, entry in enumerate(loose):
            if _has_active_process(entry):
                skipped_active += 1
                continue
            if not _is_completed(entry, min_age_s, now):
                continue
            if full and idx >= keep_recent:
                reclaimed_bytes += _tree_size(entry)
                removed_items += 1
                if not dry_run:
                    shutil.rmtree(entry, ignore_errors=True)
            else:
                rb, rc = _prune_bulky_payloads(entry, dry_run=dry_run)
                reclaimed_bytes += rb
                removed_items += rc

    sc = root / "cache/scenario-cache"
    if sc.is_dir() and not sc.is_symlink():
        entries = []
        for p in sc.iterdir():
            if p.is_file() and not p.is_symlink():
                try:
                    st = p.stat()
                    entries.append((st.st_mtime, st.st_size, p))
                except OSError:
                    pass
        entries.sort(reverse=True)
        budget, used = max(0, max_cache_mib) << 20, 0
        for _, size, p in entries:
            if used + size <= budget:
                used += size
                continue
            reclaimed_bytes += size
            removed_items += 1
            if not dry_run:
                try:
                    p.unlink()
                except OSError:
                    pass

    return {
        "dry_run": bool(dry_run),
        "full": bool(full),
        "reclaimed_bytes": reclaimed_bytes,
        "reclaimed_mib": round(reclaimed_bytes / (1024 * 1024), 2),
        "removed_items": removed_items,
        "skipped_active": skipped_active,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="workspace root to prune")
    parser.add_argument("--full", action="store_true", help="also delete old completed directories beyond --keep-recent")
    parser.add_argument("--keep-recent", type=int, default=20, help="recent completed runs per bucket to keep in --full")
    parser.add_argument("--max-cache-mib", type=int, default=128, help="max MiB in cache/scenario-cache (LRU)")
    parser.add_argument("--min-age-minutes", type=int, default=10, help="min age for dirs without result.json")
    parser.add_argument("--dry-run", action="store_true", help="report reclaimable bytes without deleting")
    parser.add_argument("--json", action="store_true", help="print JSON summary")
    args = parser.parse_args(argv)
    report = prune_workspace(args.root, full=args.full, keep_recent=args.keep_recent,
                             max_cache_mib=args.max_cache_mib, min_age_minutes=args.min_age_minutes,
                             dry_run=args.dry_run)
    if args.json:
        print(json.dumps(report, sort_keys=True))
    else:
        verb = "Would reclaim" if report["dry_run"] else "Reclaimed"
        print(f"{verb} {report['reclaimed_mib']} MiB ({report['removed_items']} items; skipped {report['skipped_active']} active)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
