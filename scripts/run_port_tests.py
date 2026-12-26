#!/usr/bin/env python3
"""Run scripts/test_port_*.py unittest modules in parallel across CPU cores."""

import argparse
import concurrent.futures
import os
import subprocess
import sys
import time
from pathlib import Path

import port_capacity

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT_DIR = SCRIPTS_DIR.parent


def discover_modules(scripts_dir: Path = SCRIPTS_DIR, pattern: str = "test_port_*.py") -> list[str]:
    return sorted(p.stem for p in scripts_dir.glob(pattern) if p.is_file())


def run_one_module(module: str, scripts_dir: Path, root_dir: Path) -> tuple[str, int, float, str]:
    t0 = time.monotonic()
    env = os.environ.copy()
    existing = env.get("PYTHONPATH", "")
    env["PYTHONPATH"] = str(scripts_dir) + (os.pathsep + existing if existing else "")
    proc = subprocess.run(
        [sys.executable, "-m", "unittest", module],
        cwd=root_dir,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    return module, proc.returncode, time.monotonic() - t0, proc.stdout


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-j", "--jobs", type=port_capacity.jobs, default="auto", help="Max parallel test processes or auto")
    parser.add_argument("-p", "--pattern", default="test_port_*.py", help="Glob pattern under scripts/")
    parser.add_argument("--slowest", type=int, default=5, help="Print N slowest modules")
    args = parser.parse_args(argv)

    modules = discover_modules(SCRIPTS_DIR, args.pattern)
    if not modules:
        print(f"No test modules matching {args.pattern} in {SCRIPTS_DIR}", file=sys.stderr)
        return 1

    t_start = time.monotonic()
    failures: list[tuple[str, int, str]] = []
    timings: list[tuple[float, str]] = []

    # Each module already runs in its own interpreter. Only its supervisor waits here.
    with (port_capacity.workers(args.jobs, len(modules), "tests") as jobs,
          concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool):
        futures = {pool.submit(run_one_module, mod, SCRIPTS_DIR, ROOT_DIR): mod for mod in modules}
        for fut in concurrent.futures.as_completed(futures):
            mod, rc, dt, out = fut.result()
            timings.append((dt, mod))
            if rc != 0:
                failures.append((mod, rc, out))

    wall = time.monotonic() - t_start
    timings.sort(reverse=True)
    if args.slowest > 0:
        top = ", ".join(f"{mod}={dt:.2f}s" for dt, mod in timings[: args.slowest])
        print(f"Ran {len(modules)} modules in {wall:.2f}s (jobs={jobs}); slowest: {top}")
    else:
        print(f"Ran {len(modules)} modules in {wall:.2f}s (jobs={jobs})")

    if failures:
        for mod, rc, out in sorted(failures):
            print(f"\n=== FAIL: {mod} (exit {rc}) ===", file=sys.stderr)
            print(out, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
