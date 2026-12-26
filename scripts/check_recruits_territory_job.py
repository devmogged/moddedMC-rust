"""Check an isolated territory fixture's durable queue record and real actor receipt."""

import argparse
import json
import re
from pathlib import Path
from uuid import UUID


ANSI = re.compile(r"\x1b\[[0-9;]*m")
OWNER = re.compile(r"^\s*ok:\s+.*\bINFO territory queue source=([0-9a-f]{32})$")
UNSTARTED_RAYS = {"next": 0, "resistance": [], "positions": []}


def observed_owner(transcript: str) -> UUID:
    owners = [
        UUID(hex=match[1])
        for raw in transcript.splitlines()
        if (match := OWNER.fullmatch(ANSI.sub("", raw)))
    ]
    if len(owners) != 1 or owners[0].int == 0:
        raise ValueError("expected exactly one acknowledged source from the actual queue callback")
    return owners[0]


def phase_matches(value: object, expected: str) -> bool:
    if expected == "Finished":
        return value == "Finished"
    if expected != "Start":
        return False
    # queue() writes Start when admitted, while graceful shutdown checkpoints
    # an unstarted in-memory job as the canonical, empty Rays phase.
    if value == "Start":
        return True
    if not isinstance(value, dict) or set(value) != {"Rays"}:
        return False
    rays = value["Rays"]
    return (
        isinstance(rays, dict)
        and type(rays.get("next")) is int
        and rays == UNSTARTED_RAYS
    )


def verify_marker(record: dict, phase: str, owner: UUID) -> None:
    request = record["request"]
    if (
        not phase_matches(record["phase"], phase)
        or request["center"] != [1032.5, 201.1, 1032.5]
        or request["power"] != 65.0
        or request["fire"] is not False
        or UUID(request["source"]) != owner
        or owner.int == 0
    ):
        raise ValueError(
            f"incorrect queued marker for {phase}: actual phase={record['phase']!r}, "
            f"original actor matches={UUID(request['source']) == owner}"
        )


def check(run: Path, phase: str, transcript: Path) -> None:
    root = run.resolve(strict=True)
    owner = observed_owner(transcript.read_text(encoding="utf-8-sig"))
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
    verify_marker(record, phase, owner)
    print(
        f"Verified {phase} of fixed job {job_id}; actual phase {record['phase']!r}; "
        f"original damage-credit UUID {owner} retained."
    )


def self_test() -> None:
    from copy import deepcopy

    owner = UUID("00000a93-0000-0002-0000-000000000001")
    line = f"  ok: 00:00:00  INFO territory queue source={owner.hex}"
    assert observed_owner(line) == owner
    for invalid in ("", line + "\n" + line, line.replace("  ok:", "  observed:")):
        try:
            observed_owner(invalid)
        except ValueError:
            continue
        raise AssertionError("invalid source receipt accepted")

    request = {
        "center": [1032.5, 201.1, 1032.5],
        "power": 65.0,
        "fire": False,
        "source": str(owner),
    }
    for actual in ("Start", {"Rays": deepcopy(UNSTARTED_RAYS)}):
        verify_marker({"request": request, "phase": actual}, "Start", owner)
    verify_marker({"request": request, "phase": "Finished"}, "Finished", owner)
    for actual in (
        "Finished",
        {"Rays": {"next": 1, "positions": [], "resistance": []}},
        {"Rays": {"next": False, "positions": [], "resistance": []}},
        {"Rays": {"next": 0, "positions": [[1, 2, 3]], "resistance": []}},
        {"Rays": {"next": 0, "positions": [], "resistance": [[[1, 2, 3], 1.0]]}},
        {"Terrain": {"next": 0, "positions": []}},
        {"Rays": {"next": 0, "positions": [], "resistance": [], "unknown": 0}},
    ):
        try:
            verify_marker({"request": request, "phase": actual}, "Start", owner)
        except ValueError:
            continue
        raise AssertionError(f"nonempty queue progress accepted: {actual!r}")
    try:
        verify_marker(
            {"request": dict(request, source=str(UUID(int=9))), "phase": "Finished"},
            "Finished",
            owner,
        )
    except ValueError:
        pass
    else:
        raise AssertionError("replacement credited actor accepted")
    print("Territory queue phase and owner receipt controls passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, nargs="?")
    parser.add_argument("phase", choices=("Start", "Finished"), nargs="?")
    parser.add_argument("transcript", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test and not (args.run or args.phase or args.transcript):
        self_test()
    elif args.run and args.phase and args.transcript and not args.self_test:
        check(args.run, args.phase, args.transcript)
    else:
        parser.error("provide a run, phase, and actor transcript, or --self-test")
