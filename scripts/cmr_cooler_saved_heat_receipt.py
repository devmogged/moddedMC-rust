#!/usr/bin/env python3
"""Check owned paired CMR cooler fixture receipts; never run the game."""

import argparse
import hashlib
from pathlib import Path
import re
import uuid

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/cmr-cooler-saved-heat"
LIMIT = 64 << 20
ANSI = re.compile(r"\x1b\[[0-9;]*m")
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) (create(?:-more-recipes)?\.mmc)$")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 3 complete normal boots, "
    r"0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
READY = re.compile(r"^(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?Started server; took(?:\s|$)")
UUID_REPLY = re.compile(
    r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$"
)
CLOCK = re.compile(r"Completed overworld game time (\d+): (0|[1-9]\d*) tick\(s\)$")
TIME = re.compile(r"The game time is (0|[1-9]\d*) tick\(s\)$")


def expected_steps(arm):
    if arm not in ("baseline", "candidate"):
        raise ValueError("unknown product arm")
    return [
        line.strip() for line in (FIXTURE / f"{arm}.txt").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    ]


def offline_uuid():
    raw = uuid.UUID(
        bytes=hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest(),
        version=3,
    ).bytes
    return tuple(int.from_bytes(raw[i:i + 4], "big", signed=True) for i in range(0, 16, 4))


def boot_ranges(raw, expected):
    if set(expected) != {"create.mmc", "create-more-recipes.mmc"} or any(
        re.fullmatch(r"[a-f0-9]{64}", digest) is None for digest in expected.values()
    ):
        raise ValueError("invalid independent package digests")
    pending, active, ready, boots = {}, None, False, []
    for i, line in enumerate(raw):
        if re.search(r"moddedmc: (?:using local |cannot read local asset JAR)", line, re.I):
            raise ValueError("local asset admission/failure")
        if line.startswith("[mods] SHA256 "):
            m = PACKAGE.fullmatch(line)
            if active is not None or m is None or m[2] in pending:
                raise ValueError("wrong or repeated boot package")
            pending[m[2]] = m[1].lower()
        elif line.startswith("[scenario] packaged-assets-only="):
            if (active is not None or pending != expected
                    or line != f"[scenario] packaged-assets-only=1 boot={len(boots) + 1}"):
                raise ValueError("wrong package or missing boot marker")
            pending, active, ready = {}, i + 1, False
        elif READY.search(line):
            if active is None or ready:
                raise ValueError("misplaced native readiness")
            ready = True
        elif line.startswith("[scenario] normal-stop exit-code="):
            if active is None or not ready or line != "[scenario] normal-stop exit-code=0":
                raise ValueError("missing or failed normal stop")
            boots.append((active, i))
            active, ready = None, False
    if pending or active is not None or len(boots) != 3:
        raise ValueError("expected three complete normal boots")
    return boots


def verify(arm, transcript, log, create_sha, cmr_sha, exit_code):
    if exit_code != 0:
        raise ValueError("scenario command failed")
    steps = expected_steps(arm)
    raw = [line.strip() for line in log.decode("utf-8-sig").splitlines()]
    ranges = boot_ranges(raw, {"create.mmc": create_sha, "create-more-recipes.mmc": cmr_sha})
    groups, packaged, passed = [], [], []
    for original in transcript.splitlines():
        line = ANSI.sub("", original).strip()
        if line.startswith("FAIL:"):
            raise ValueError("scenario transcript contains a failure")
        if line.startswith("> "):
            groups.append((line[2:], []))
        elif groups:
            groups[-1][1].append(line)
        if match := PACKAGED.fullmatch(line):
            packaged.append((len(groups), match[1].lower()))
        if line.startswith("all checks passed; log:"):
            passed.append(len(groups))
    if [step for step, _ in groups] != steps:
        raise ValueError("transcript does not match the complete selected arm")
    if packaged != [(len(steps), hashlib.sha256(log).hexdigest())] or passed != [len(steps)]:
        raise ValueError("missing or mismatched terminal packaged-only receipt")

    boot, active, cursor = -1, False, 0
    clocks, times, players, acks = [], [], [], []
    cells, inventories = [], []
    for step, outputs in groups:
        if step == "start frozen":
            boot += 1
            if active or boot >= len(ranges):
                raise ValueError("unexpected scenario boot")
            cursor, _ = ranges[boot]
            active = True
        elif step == "stop":
            if not active:
                raise ValueError("stop without a boot")
            active = False
        elif step.startswith("reject-log "):
            if active or outputs.count("ok: none") != 1 or any(
                re.search(step[11:], line) for line in raw
            ):
                raise ValueError("missing terminal scan or forbidden raw line")
        elif step.startswith(("await ", "await-cmd ")):
            if not active:
                raise ValueError("receipt outside active boot")
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            matches = [value[4:] for value in outputs if value.startswith("ok: ")]
            if len(matches) != 1 or re.search(pattern, matches[0], re.I) is None:
                raise ValueError("missing or mismatched awaited result")
            reply = matches[0]
            try:
                cursor = raw.index(reply, cursor, ranges[boot][1]) + 1
            except ValueError as exc:
                raise ValueError("receipt absent/reordered in its raw boot log") from exc
            if " && tick query completed " in step:
                m = CLOCK.search(reply)
                if m is None or m[1] != step.rsplit(" ", 1)[1]:
                    raise ValueError("wrong completed-clock token")
                clocks.append((boot, int(m[2])))
            elif step.endswith(" && time query gametime"):
                m = TIME.search(reply)
                if m is None:
                    raise ValueError("missing ordinary game time")
                times.append((boot, int(m[1])))
            elif step.endswith(" && data get entity tester UUID"):
                m = UUID_REPLY.search(reply)
                if m is None:
                    raise ValueError("missing exact offline UUID")
                players.append((boot, tuple(map(int, m.groups()))))
            elif step.endswith(" && data get entity tester Inventory"):
                inventories.append(boot)
            elif " && data get block " in step:
                cells.append((boot, step.rsplit(" && data get block ", 1)[1]))
            elif pattern.startswith(r"^\[bot\] block ack "):
                m = re.fullmatch(r"\[bot\] block ack ([1-5])", reply)
                if m is None:
                    raise ValueError("invalid block-use acknowledgement")
                acks.append((boot, int(m[1])))

    if active or boot != 2 or acks != [(1, n) for n in range(1, 6)]:
        raise ValueError("incomplete boot/use sequence")
    if players != [(1, offline_uuid()), (2, offline_uuid())] or inventories != [1, 2]:
        raise ValueError("missing same player or actual inventory receipt")
    if (clocks != times or [b for b, _ in clocks] != [0, 0, 1, 1, 2, 2]
            or any(clocks[i] != clocks[i + 1] for i in (0, 2, 4))):
        raise ValueError("game elements did not stay on one frozen clock per boot")
    positions = [f"{x} 200 1026" for x in (1027, 1033, 1039, 1045, 1051)]
    if cells != ([(0, p) for p in positions] + [(1, p) for p in positions * 2]
                 + [(2, p) for p in positions]):
        raise ValueError("missing raw cooler data after setup/cold/action/restart")
    return tuple(age for _, age in clocks[::2])


def read_bounded(path, limit=LIMIT):
    if not path.is_file() or not 0 < path.stat().st_size <= limit:
        raise ValueError("missing or oversized owned receipt")
    with path.open("rb") as source:
        raw = source.read(limit + 1)
    if len(raw) > limit:
        raise ValueError("oversized owned receipt")
    return raw


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arm", choices=("baseline", "candidate"))
    parser.add_argument("--transcript", type=Path, required=True)
    parser.add_argument("--log", type=Path, required=True)
    parser.add_argument("--create-sha256", required=True)
    parser.add_argument("--cmr-sha256", required=True)
    parser.add_argument("--exit-code-file", type=Path, required=True)
    args = parser.parse_args()
    try:
        status = read_bounded(args.exit_code_file, 16).decode("ascii").strip()
        if status != "0":
            raise ValueError("scenario command failed")
        clocks = verify(
            args.arm, read_bounded(args.transcript).decode("utf-8-sig"),
            read_bounded(args.log), args.create_sha256.lower(),
            args.cmr_sha256.lower(), int(status),
        )
    except (OSError, ValueError) as exc:
        parser.exit(1, f"invalid owned cooler receipt: {exc}\n")
    print(f"{args.arm}: three complete packaged-only boots, frozen clocks {clocks}")


if __name__ == "__main__":
    main()
