"""Check a single disposable territory fixture's actual durable queue record."""

import argparse
import json
from pathlib import Path
from uuid import UUID


def check(run: Path, phase: str) -> None:
    root = run.resolve(strict=True)
    job_id = UUID(bytes=b"mmc-territory-01")
    files = list(root.glob(f"**/pumpkin_blasts/{job_id}.json"))
    if len(files) != 1:
        raise ValueError(f"expected one queued marker, found {len(files)}")
    entry = files[0]
    if entry.is_symlink() or not entry.resolve(strict=True).is_relative_to(root):
        raise ValueError("marker must belong to this isolated world")
    if not entry.is_file() or entry.stat().st_size > 4096:
        raise ValueError("expected a small terminal or unstarted marker")
    record = json.loads(entry.read_text(encoding="utf-8"))
    req = record["request"]
    if (
        record["phase"] != phase
        or req["center"] != [1032.5, 201.1, 1032.5]
        or req["power"] != 65.0
        or req["fire"] is not False
        or UUID(req["source"]).int == 0
    ):
        raise ValueError(f"incorrect queued marker for {phase}")
    print(f"Verified {phase} of the fixed {job_id} job; original damage credit retained.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("phase", choices=("Start", "Finished"))
    args = parser.parse_args()
    check(args.run, args.phase)
