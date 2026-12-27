#!/usr/bin/env python3
"""Run scripts/test_port_*.py unittest modules in parallel across CPU cores, sharding large modules by TestCase class."""

import argparse
import ast
import os
import subprocess
import sys
import time
from pathlib import Path

import port_capacity

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT_DIR = SCRIPTS_DIR.parent
SHARD_THRESHOLD_BYTES = 120_000


def _test_case_classes(path: Path) -> list[str]:
    """Return top-level unittest TestCase subclass names via AST (no import overhead)."""
    try:
        tree = ast.parse(path.read_text(encoding="utf-8-sig"), filename=str(path))
    except (OSError, SyntaxError):
        return []
    classes: list[str] = []
    for node in tree.body:
        if not isinstance(node, ast.ClassDef):
            continue
        has_test_method = any(
            isinstance(item, ast.FunctionDef) and item.name.startswith("test_")
            for item in node.body
        )
        if has_test_method and node.bases:
            classes.append(node.name)
    return classes


def discover_targets(scripts_dir: Path = SCRIPTS_DIR, pattern: str = "test_port_*.py", *, shard_large: bool = True) -> list[str]:
    seen: dict[str, Path] = {}
    for pat in (p.strip() for p in pattern.split(",") if p.strip()):
        for p in scripts_dir.glob(pat):
            if p.is_file():
                seen.setdefault(p.stem, p)
    files = sorted(seen.values(), key=lambda p: (-p.stat().st_size, p.stem))
    targets: list[str] = []
    for p in files:
        if shard_large and p.stat().st_size >= SHARD_THRESHOLD_BYTES:
            classes = _test_case_classes(p)
            if len(classes) > 1:
                for cls in classes:
                    targets.append(f"{p.stem}.{cls}")
                continue
        targets.append(p.stem)
    return targets


def discover_modules(scripts_dir: Path = SCRIPTS_DIR, pattern: str = "test_port_*.py") -> list[str]:
    return discover_targets(scripts_dir, pattern, shard_large=False)


def run_one_module(target: str, scripts_dir: Path, root_dir: Path) -> tuple[str, int, float, str]:
    t0 = time.monotonic()
    env = os.environ.copy()
    existing = env.get("PYTHONPATH", "")
    env["PYTHONPATH"] = str(scripts_dir) + (os.pathsep + existing if existing else "")
    proc = subprocess.run(
        [sys.executable, "-B", "-m", "unittest", target],
        cwd=root_dir,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    return target, proc.returncode, time.monotonic() - t0, proc.stdout


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-j", "--jobs", type=port_capacity.jobs, default="auto", help="Max parallel test processes or auto")
    parser.add_argument("-p", "--pattern", default="test_port_*.py", help="Comma-separated glob pattern(s) under scripts/")
    parser.add_argument("--no-shard", action="store_true", help="Disable per-class sharding of large test modules")
    parser.add_argument("--slowest", type=int, default=5, help="Print N slowest targets")
    args = parser.parse_args(argv)

    targets = discover_targets(SCRIPTS_DIR, args.pattern, shard_large=not args.no_shard)
    if not targets:
        print(f"No test modules matching {args.pattern} in {SCRIPTS_DIR}", file=sys.stderr)
        return 1

    t_start = time.monotonic()
    failures: list[tuple[str, int, str]] = []
    timings: list[tuple[float, str]] = []

    # Each target runs in its own interpreter. Only its supervisor waits here.
    automatic = args.jobs == "auto"
    results, jobs = port_capacity.run_jobs(targets, lambda target: run_one_module(target, SCRIPTS_DIR, ROOT_DIR),
                                           len(targets) if automatic else args.jobs, "tests", automatic=automatic)
    for mod, rc, dt, out in results:
        timings.append((dt, mod))
        if rc != 0:
            failures.append((mod, rc, out))

    wall = time.monotonic() - t_start
    timings.sort(reverse=True)
    if args.slowest > 0:
        top = ", ".join(f"{mod}={dt:.2f}s" for dt, mod in timings[: args.slowest])
        print(f"Ran {len(targets)} targets in {wall:.2f}s (jobs={jobs}); slowest: {top}")
    else:
        print(f"Ran {len(targets)} targets in {wall:.2f}s (jobs={jobs})")

    if failures:
        for mod, rc, out in sorted(failures):
            print(f"\n=== FAIL: {mod} (exit {rc}) ===", file=sys.stderr)
            print(out, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
