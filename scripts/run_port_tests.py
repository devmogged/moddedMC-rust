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
SHARD_THRESHOLD_BYTES = 100_000
METHOD_SHARD_MIN_METHODS = 24


def _test_case_specs(path: Path) -> list[tuple[str, int, list[str]]]:
    """Return [(class_name, line_span, [test_method_names])] via AST (no import overhead)."""
    try:
        tree = ast.parse(path.read_text(encoding="utf-8-sig"), filename=str(path))
    except (OSError, SyntaxError):
        return []
    specs: list[tuple[str, int, list[str]]] = []
    for node in tree.body:
        if not isinstance(node, ast.ClassDef) or not node.bases:
            continue
        methods = [
            item.name for item in node.body
            if isinstance(item, ast.FunctionDef) and item.name.startswith("test_")
        ]
        if methods:
            span = max(1, (getattr(node, "end_lineno", node.lineno) or node.lineno) - node.lineno + 1)
            specs.append((node.name, span, methods))
    return specs


def _test_case_classes(path: Path) -> list[str]:
    return [name for name, _, _ in _test_case_specs(path)]


def _lpt_binpack(items: list[tuple[str, int]], bucket_count: int) -> list[list[str]]:
    """Longest-Processing-Time-First greedy bin-packing of weighted targets into `bucket_count` batches."""
    k = max(1, min(bucket_count, len(items)))
    buckets: list[list[str]] = [[] for _ in range(k)]
    loads = [0] * k
    for name, weight in sorted(items, key=lambda x: (-x[1], x[0])):
        idx = min(range(k), key=lambda i: loads[i])
        buckets[idx].append(name)
        loads[idx] += weight
    return [b for b in buckets if b]


def discover_batches(
    scripts_dir: Path = SCRIPTS_DIR,
    pattern: str = "test_port_*.py",
    *,
    shard_large: bool = True,
    max_shards_per_module: int = 8,
) -> list[tuple[str, list[str]]]:
    """Discover unittest execution batches: `[(label, [unittest_targets...])]`."""
    seen: dict[str, Path] = {}
    for pat in (p.strip() for p in pattern.split(",") if p.strip()):
        for p in scripts_dir.glob(pat):
            if p.is_file():
                seen.setdefault(p.stem, p)
    files = sorted(seen.values(), key=lambda p: (-p.stat().st_size, p.stem))
    batches: list[tuple[str, list[str]]] = []
    for p in files:
        size = p.stat().st_size
        if shard_large and size >= SHARD_THRESHOLD_BYTES:
            specs = _test_case_specs(p)
            if len(specs) > 1:
                weighted = [(f"{p.stem}.{cls}", span) for cls, span, _ in specs]
                # Group classes into balanced batches so each process shares ONE warm javac daemon!
                k = max(2, min(max_shards_per_module, len(weighted)))
                for idx, chunk in enumerate(_lpt_binpack(weighted, k), start=1):
                    label = chunk[0] if len(chunk) == 1 else f"{p.stem}#shard{idx}({len(chunk)}cls)"
                    batches.append((label, chunk))
                continue
            if len(specs) == 1 and len(specs[0][2]) >= METHOD_SHARD_MIN_METHODS:
                cls, _, methods = specs[0]
                k = max(2, min(4, len(methods) // 12))
                chunks: list[list[str]] = [[] for _ in range(k)]
                for i, meth in enumerate(methods):
                    chunks[i % k].append(f"{p.stem}.{cls}.{meth}")
                for idx, chunk in enumerate(chunks, start=1):
                    batches.append((f"{p.stem}.{cls}#part{idx}({len(chunk)}t)", chunk))
                continue
        batches.append((p.stem, [p.stem]))
    return batches


def discover_targets(scripts_dir: Path = SCRIPTS_DIR, pattern: str = "test_port_*.py", *, shard_large: bool = True) -> list[str]:
    return [t for _, targets in discover_batches(scripts_dir, pattern, shard_large=shard_large) for t in targets]


def discover_modules(scripts_dir: Path = SCRIPTS_DIR, pattern: str = "test_port_*.py") -> list[str]:
    return [label for label, _ in discover_batches(scripts_dir, pattern, shard_large=False)]


def run_one_batch(label: str, targets: list[str], scripts_dir: Path, root_dir: Path) -> tuple[str, int, float, str]:
    t0 = time.monotonic()
    env = os.environ.copy()
    existing = env.get("PYTHONPATH", "")
    env["PYTHONPATH"] = str(scripts_dir) + (os.pathsep + existing if existing else "")
    proc = subprocess.run(
        [sys.executable, "-B", "-m", "unittest", *targets],
        cwd=root_dir,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    return label, proc.returncode, time.monotonic() - t0, proc.stdout


def run_one_module(target: str, scripts_dir: Path, root_dir: Path) -> tuple[str, int, float, str]:
    return run_one_batch(target, [target], scripts_dir, root_dir)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-j", "--jobs", type=port_capacity.jobs, default="auto", help="Max parallel test processes or auto")
    parser.add_argument("-p", "--pattern", default="test_port_*.py", help="Comma-separated glob pattern(s) under scripts/")
    parser.add_argument("--no-shard", action="store_true", help="Disable per-class/method sharding of large test modules")
    parser.add_argument("--slowest", type=int, default=5, help="Print N slowest batches")
    args = parser.parse_args(argv)

    batches = discover_batches(SCRIPTS_DIR, args.pattern, shard_large=not args.no_shard)
    if not batches:
        print(f"No test modules matching {args.pattern} in {SCRIPTS_DIR}", file=sys.stderr)
        return 1

    t_start = time.monotonic()
    failures: list[tuple[str, int, str]] = []
    timings: list[tuple[float, str]] = []

    # Each batch runs in its own isolated interpreter while sharing a warm javac daemon across its classes.
    automatic = args.jobs == "auto"
    results, jobs = port_capacity.run_jobs(
        batches,
        lambda item: run_one_batch(item[0], item[1], SCRIPTS_DIR, ROOT_DIR),
        len(batches) if automatic else args.jobs,
        "tests",
        automatic=automatic,
    )
    for mod, rc, dt, out in results:
        timings.append((dt, mod))
        if rc != 0:
            failures.append((mod, rc, out))

    wall = time.monotonic() - t_start
    timings.sort(reverse=True)
    if args.slowest > 0:
        top = ", ".join(f"{mod}={dt:.2f}s" for dt, mod in timings[: args.slowest])
        print(f"Ran {len(batches)} batches in {wall:.2f}s (jobs={jobs}); slowest: {top}")
    else:
        print(f"Ran {len(batches)} batches in {wall:.2f}s (jobs={jobs})")

    if failures:
        for mod, rc, out in sorted(failures):
            print(f"\n=== FAIL: {mod} (exit {rc}) ===", file=sys.stderr)
            print(out, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
