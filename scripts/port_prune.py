#!/usr/bin/env python3
"""Reclaim disk space from disposable importer caches and completed run directories."""

import argparse
import json
import os
import re
import shutil
import stat
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BULKY_DIR_NAMES = frozenset({"world", "mods", "game", "x11"})
CLAIM_MARKERS = {".mmc-scenario-run-claim", ".fast-scenario-owner"}


def _pid_alive(pid):
    # Treat malformed or inaccessible process records as busy. On Windows
    # os.kill(pid, 0) calls TerminateProcess, even during a dry run.
    if type(pid) is not int or not 0 < pid < 1 << 32:
        return True
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.WaitForSingleObject.argtypes = (wintypes.HANDLE, wintypes.DWORD)
        kernel.WaitForSingleObject.restype = wintypes.DWORD
        kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
        handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
        if not handle:
            return ctypes.get_last_error() != 87  # ERROR_INVALID_PARAMETER
        try:
            return kernel.WaitForSingleObject(handle, 0) != 0  # WAIT_OBJECT_0 means exited.
        finally:
            kernel.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except (OSError, OverflowError):
        return True
    return True


def _plain(path, kind=stat.S_ISDIR):
    try:
        st = path.lstat()
        return kind(st.st_mode) and not (getattr(st, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)
    except OSError:
        return False


def _raise(error):
    raise error


def _walk(path):
    for current, dirs, files in os.walk(path, topdown=True, onerror=_raise, followlinks=False):
        parent = Path(current)
        # On Windows, junctions can look like ordinary directories to os.walk.
        if os.name == "nt":
            dirs[:] = [name for name in dirs if _plain(parent / name)]
        yield parent, dirs, files


def _has_active_process(directory):
    try:
        for current, dirs, files in _walk(directory):
            if (CLAIM_MARKERS.intersection(files) or CLAIM_MARKERS.intersection(dirs)
                    or ".git" in dirs or ".git" in files):
                return True
            if "process.json" in files:
                path = current / "process.json"
                if not _plain(path, stat.S_ISREG) or path.stat().st_size > 4096:
                    return True
                data = json.loads(path.read_bytes())
                if not isinstance(data, dict) or _pid_alive(data.get("pid")):
                    return True
    except (OSError, ValueError, RecursionError):
        return True
    return False


def _remove(target, *, dry_run):
    """Count logical payload bytes once and only credit successful removals."""
    try:
        if _plain(target):
            size = sum((cur / name).lstat().st_size for cur, _, files in _walk(target)
                       for name in files if _plain(cur / name, stat.S_ISREG))
            if not dry_run:
                shutil.rmtree(target)
        elif _plain(target, stat.S_ISREG):
            size = target.stat().st_size
            if not dry_run:
                target.unlink()
        else:
            return 0, 0
    except OSError:
        return 0, 0
    return size, 1


def _retained_stock_game_files(game):
    """Recognize only the harness's current copied, report-listed game evidence."""
    client = game.parent
    run = client.parent
    if (client.name != "client"
            or not re.fullmatch(r"run-[0-9a-f]{16}-[0-9a-f]{32}", run.name)
            or not re.fullmatch(r"[0-9a-f]{32}", run.parent.name)):
        return set()
    try:
        if not all(_plain(path) and path.resolve() == path.absolute()
                   for path in (run.parent, run, client, game)):
            return set()
        report = run / "report.json"
        if not _plain(report, stat.S_ISREG):
            return set()
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        flags |= getattr(os, "O_BINARY", 0)
        with os.fdopen(os.open(report, flags), "rb") as stream:
            info = os.fstat(stream.fileno())
            if (not stat.S_ISREG(info.st_mode) or info.st_size > 16 << 20
                    or (os.name != "nt" and info.st_nlink != 1)):
                return set()
            raw = stream.read((16 << 20) + 1)
        if len(raw) != info.st_size:
            return set()
        from port_jar import unique
        data = json.loads(raw, object_pairs_hook=unique)
        if (not isinstance(data, dict)
                or set(data) != {"scenario", "directory", "status", "error", "steps", "artifacts", "metrics"}
                or not isinstance(data["scenario"], str) or not data["scenario"]
                or not isinstance(data["directory"], str) or Path(data["directory"]) != run.absolute()
                or data["status"] not in ("PASS", "FAIL", "BLOCKED", "NOT_RUN", "MANUAL_REVIEW")
                or not isinstance(data["steps"], list) or not isinstance(data["metrics"], dict)
                or not isinstance(data["artifacts"], list)
                or (data["error"] is not None and not isinstance(data["error"], str))):
            return set()
        retained = set()
        for value in data["artifacts"]:
            if not isinstance(value, str):
                return set()
            raw_parts = (value.replace("\\", "/") if os.name == "nt" else value).split("/")
            path = Path(value)
            if (path.is_absolute() or path.drive or any(part in ("", ".", "..") for part in raw_parts)
                    or tuple(raw_parts) != path.parts or path.parts[:2] != ("client", "game")):
                continue
            tail = path.parts[2:]
            if tail not in (("logs", "latest.log"), ("logs", "debug.log")) and not (
                    len(tail) >= 2 and tail[0] == "crash-reports"
                    and not any(part in BULKY_DIR_NAMES for part in tail[1:-1])
                    and not tail[-1].lower().endswith(".jar")):
                continue
            file = game.joinpath(*tail)
            ancestors = [game.joinpath(*tail[:i]) for i in range(1, len(tail))]
            if (all(_plain(parent) for parent in ancestors) and _plain(file, stat.S_ISREG)
                    and (os.name == "nt" or file.lstat().st_nlink == 1)
                    and file.resolve() == file.absolute()):
                retained.add(file)
        return retained
    except (OSError, ValueError, TypeError, RecursionError, RuntimeError):
        return set()


def _prune_stock_game(game, retained, *, dry_run):
    """Prune everything except the validated copied evidence and its parents."""
    parents = {parent for file in retained for parent in file.parents if parent.is_relative_to(game)}
    reclaimed = removed = 0
    for cur, dirs, files in _walk(game):
        targets = [name for name in dirs if cur / name not in parents]
        dirs[:] = [name for name in dirs if cur / name in parents]
        targets.extend(name for name in files if cur / name not in retained)
        for name in targets:
            size, count = _remove(cur / name, dry_run=dry_run)
            reclaimed += size
            removed += count
    return reclaimed, removed


def prune_payloads(directory, *, dry_run=False, staged_only=False):
    """Remove only runtime payloads. Retain case reports, logs and screenshots."""
    reclaimed = removed = 0
    try:
        if not _plain(directory) or directory.resolve() != directory.absolute():
            return 0, 0
        if staged_only:
            mods = directory / "mods"
            if _plain(mods) and all(p.suffix == ".mmc" and _plain(p, stat.S_ISREG) for p in mods.iterdir()):
                return _remove(mods, dry_run=dry_run)
            return 0, 0
        for cur, dirs, files in _walk(directory):
            targets = [name for name in dirs if name in BULKY_DIR_NAMES]
            dirs[:] = [name for name in dirs if name not in BULKY_DIR_NAMES]
            targets.extend(name for name in files if name.lower().endswith(".jar"))
            for name in targets:
                target = cur / name
                retained = _retained_stock_game_files(target) if name == "game" else set()
                if retained:
                    size, count = _prune_stock_game(target, retained, dry_run=dry_run)
                else:
                    size, count = _remove(target, dry_run=dry_run)
                reclaimed += size
                removed += count
    except (OSError, RuntimeError):
        pass
    return reclaimed, removed


def _trial_payloads(entry):
    """Recognize only completed direct verification runs. Keep the original kit."""
    match = re.fullmatch(r"(actions|client)-[a-z0-9_]{8}", entry.name)
    if not match:
        return []
    path = entry / "results.json"
    try:
        if not _plain(path, stat.S_ISREG) or path.stat().st_size > 16 << 20:
            return []
        from port_jar import unique
        report = json.loads(path.read_bytes(), object_pairs_hook=unique)
        cases = report["cases"]
        if (not isinstance(cases, list) or not cases
                or any(row["status"] not in ("passed", "cached", "blocked", "failed") for row in cases)):
            return []
        if match[1] == "client":
            if (report["kind"] == "client" and report["status"] in ("client checks passed", "failed")
                    and isinstance(report.get("inputs"), dict)):
                return [entry / "runs"]
        elif ("kind" not in report and isinstance(report.get("runtime"), dict)
              and report["status"] in ("server checks passed", "failed", "review", "invalidated")):
            paths = [row["directory"] for row in cases if row["status"] != "blocked"]
            if all(re.fullmatch(r"run-[a-z0-9_]{8}", path) for path in paths):
                return [entry / path for path in dict.fromkeys(paths)]
    except (OSError, ValueError, TypeError, KeyError, RecursionError):
        pass
    return []


def _is_completed(entry, min_age_s, now):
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

    buckets = (("cache/importer-cohorts", ""), ("run/native-batches", ""),
               ("run/importer-cohorts", ""), ("run", "scenario-"), ("cache/port-trials", ""))
    for name, prefix in buckets:
        bucket = root / name
        if not _plain(bucket.parent) or not _plain(bucket):
            continue
        children = sorted((p for p in bucket.iterdir() if p.name.startswith(prefix) and _plain(p)),
                          key=lambda p: p.stat().st_mtime, reverse=True)
        for idx, entry in enumerate(children):
            trials = name == "cache/port-trials"
            if trials and not (payloads := _trial_payloads(entry)):
                continue
            if _has_active_process(entry):
                skipped_active += 1
                continue
            if trials:
                for directory in payloads:
                    rb, rc = prune_payloads(directory, dry_run=dry_run, staged_only=entry.name.startswith("actions-"))
                    reclaimed_bytes += rb
                    removed_items += rc
                continue
            if name == "cache/importer-cohorts":
                # The process record and completion receipt live in run/, outside the stock trial.
                claim = root / "run/importer-cohorts" / entry.name
                if (_plain(root / "run") and _plain(claim.parent) and _plain(claim)
                        and (not _plain(claim / "result.json", stat.S_ISREG) or _has_active_process(claim))):
                    skipped_active += 1
                    continue
            if not _plain(entry / "result.json", stat.S_ISREG):
                if (name in ("run/importer-cohorts", "run/native-batches")
                        or (name == "run" and not _plain(entry / "scenario.log", stat.S_ISREG))
                        or not _is_completed(entry, min_age_s, now)):
                    continue
            if full and idx >= keep_recent:
                rb, rc = _remove(entry, dry_run=dry_run)
            else:
                rb, rc = prune_payloads(entry, dry_run=dry_run)
            reclaimed_bytes += rb
            removed_items += rc

    sc = root / "cache/scenario-cache"
    if _plain(sc.parent) and _plain(sc):
        entries = []
        for p in sc.iterdir():
            if _plain(p, stat.S_ISREG):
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
            rb, rc = _remove(p, dry_run=dry_run)
            reclaimed_bytes += rb
            removed_items += rc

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
