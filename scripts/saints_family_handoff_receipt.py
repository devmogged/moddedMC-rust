#!/usr/bin/env python3
"""Verify actual Raevyx pending-family handoff identities across three normal boots."""

import argparse
import hashlib
from pathlib import Path
import re

MARKERS = (
    "RA_FAMILY_PENDING_FIRST",
    "RA_FAMILY_PENDING_COLD",
    "RA_FAMILY_BORN_SAVED",
    "RA_FAMILY_BORN_COLD",
)
CHILDREN = ("ra_child_2a", "ra_child_2b", "ra_child_3a", "ra_child_3b", "ra_child_3c")
PARENTS = {(18971, 18972, 18973, 18974), (18981, 18982, 18983, 18984)}
NAME = "|".join(CHILDREN)
UUID_COMMAND = re.compile(r"^>\s*await-cmd\b.*&& data get entity @e\[tag=(" + NAME + r"),limit=1\] UUID$")
AGE_COMMAND = re.compile(r'^>\s*await-cmd\b.*&& data get entity @e\[tag=(' + NAME + r'),limit=1\] data\."saintsdragons:growth"\.remaining$')
UUID_REPLY = re.compile(r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$")
AGE_REPLY = re.compile(r"following entity data: (\d+)$")
PACKAGED = re.compile(r"\[scenario\] packaged-assets-only: 3 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
LIMIT = 64 << 20


def verify(transcript, log):
    identity = {name: [] for name in CHILDREN}
    ages = {}
    markers = []
    boots = []
    packaged = []
    success = 0
    pending = None
    for raw in transcript.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith(">"):
            if pending is not None:
                raise ValueError("missing actual child data receipt")
            if line in ("> start", "> stop"):
                boots.append(line[2:])
            match = UUID_COMMAND.fullmatch(line)
            if match:
                pending = ("uuid", match[1])
            elif match := AGE_COMMAND.fullmatch(line):
                pending = ("age", match[1])
            continue
        if line.startswith("ok:"):
            if pending is not None:
                kind, child = pending
                pending = None
                if kind == "uuid":
                    match = UUID_REPLY.search(line)
                    if match is None or len(markers) not in (2, 3):
                        raise ValueError("invalid or misplaced actual child UUID receipt")
                    uuid = tuple(int(part) for part in match.groups())
                    if any(part < -(1 << 31) or part >= (1 << 31) for part in uuid):
                        raise ValueError("child UUID component outside signed int range")
                    identity[child].append((len(markers), uuid))
                else:
                    match = AGE_REPLY.search(line)
                    if match is None or len(markers) != 2 or child in ages:
                        raise ValueError("invalid or misplaced actual birth age")
                    remaining = int(match[1])
                    if not 23900 <= remaining <= 24000:
                        raise ValueError("unexpected newborn age")
                    ages[child] = remaining
            for marker in MARKERS:
                if line.endswith(marker):
                    markers.append(marker)
                    break
        elif match := PACKAGED.fullmatch(line):
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            success += 1
    if (pending is not None or boots != ["start", "stop"] * 3
            or markers != list(MARKERS) or success != 1):
        raise ValueError("missing, repeated or out-of-order actual family/boot witness")
    if packaged != [hashlib.sha256(log).hexdigest()]:
        raise ValueError("missing or mismatched packaged-only actual log receipt")
    if set(ages) != set(CHILDREN):
        raise ValueError("missing actual birth ages")
    if any(len(identities) != 2 or [phase for phase, _ in identities] != [2, 3]
           or identities[0][1] != identities[1][1] for identities in identity.values()):
        raise ValueError("missing or changed child identity across cold replay")
    actual = {child: receipts[0][1] for child, receipts in identity.items()}
    if len(set(actual.values())) != 5 or set(actual.values()) & PARENTS:
        raise ValueError("children did not have five distinct new UUIDs")
    return actual, ages


def read(path):
    if not 0 < path.stat().st_size <= LIMIT:
        raise ValueError("missing or oversized scenario receipt")
    with path.open("rb") as source:
        data = source.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise ValueError("oversized scenario receipt")
    return data


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("transcript", type=Path)
    p.add_argument("log", type=Path)
    args = p.parse_args()
    actual, ages = verify(read(args.transcript).decode("utf-8-sig"), read(args.log))
    print("Actual Raevyx pending-family receipt: five distinct child UUIDs created once "
          "after cold pending 2/3 and identical on active cold replay")
    for child in CHILDREN:
        print(f"{child}: UUID {actual[child]}, birth growth remaining {ages[child]}")


if __name__ == "__main__":
    main()
