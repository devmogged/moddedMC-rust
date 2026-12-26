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
MARKER_COMMAND = re.compile(r"^>\s*await-cmd\b.*&& execute .* run say (" + "|".join(MARKERS) + r")$")
PACKAGED = re.compile(r"\[scenario\] packaged-assets-only: 3 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$")
ANSI = re.compile(r"\x1b\[[0-9;]*m")
LIMIT = 64 << 20


def verify_package_boots(log, expected):
    """Bind each actual boot to the same built source archive, not just final cmp."""
    if re.fullmatch(r"[a-f0-9]{64}", expected) is None:
        raise ValueError("invalid expected package digest")
    pending = False
    boots = 0
    for line in log.decode("utf-8-sig").splitlines():
        if line.startswith("[mods] SHA256 "):
            match = re.fullmatch(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc", line)
            if pending or match is None or match[1].lower() != expected:
                raise ValueError("wrong or repeated actual boot package digest")
            pending = True
        elif line.startswith("[scenario] packaged-assets-only="):
            boots += 1
            if not pending or line != f"[scenario] packaged-assets-only=1 boot={boots}":
                raise ValueError("missing or misplaced package digest for actual boot")
            pending = False
    if pending or boots != 3:
        raise ValueError("expected three exact actual boot packages")


def verify(transcript, log, expected_package):
    verify_package_boots(log, expected_package)
    identity = {name: [] for name in CHILDREN}
    ages = {}
    markers = []
    boots = []
    boot_number = 0
    active_boot = None
    packaged = []
    success = 0
    pending = None
    for raw in transcript.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith(">"):
            if pending is not None:
                raise ValueError("missing actual family command receipt")
            if line == "> start":
                if active_boot is not None:
                    raise ValueError("overlapping boots")
                boot_number += 1
                active_boot = boot_number
                boots.append("start")
            elif line == "> stop":
                if active_boot is None:
                    raise ValueError("stop without active boot")
                active_boot = None
                boots.append("stop")
            elif match := MARKER_COMMAND.fullmatch(line):
                marker = match[1]
                if (len(markers) >= len(MARKERS) or marker != MARKERS[len(markers)]
                        or active_boot != (1, 2, 2, 3)[len(markers)]):
                    raise ValueError("family marker not in its declared boot/order")
                pending = ("marker", marker)
            elif match := UUID_COMMAND.fullmatch(line):
                if active_boot not in (2, 3) or len(markers) != active_boot:
                    raise ValueError("child identity read not in its declared boot")
                pending = ("uuid", match[1])
            elif match := AGE_COMMAND.fullmatch(line):
                if active_boot != 2 or len(markers) != 2:
                    raise ValueError("child age read not in birth boot")
                pending = ("age", match[1])
            continue
        if line.startswith("ok:"):
            if pending is None:
                continue
            kind, child = pending
            pending = None
            if kind == "marker":
                if not line.endswith(child):
                    raise ValueError("actual family marker reply does not match its command")
                markers.append(child)
            elif kind == "uuid":
                match = UUID_REPLY.search(line)
                if match is None:
                    raise ValueError("invalid actual child UUID receipt")
                uuid = tuple(int(part) for part in match.groups())
                if not any(uuid) or any(part < -(1 << 31) or part >= (1 << 31) for part in uuid):
                    raise ValueError("invalid child UUID")
                identity[child].append((active_boot, uuid))
            else:
                match = AGE_REPLY.search(line)
                if match is None or child in ages:
                    raise ValueError("invalid actual birth age")
                remaining = int(match[1])
                if not 23900 <= remaining <= 24000:
                    raise ValueError("unexpected newborn age")
                ages[child] = remaining
        elif match := PACKAGED.fullmatch(line):
            if active_boot is not None:
                raise ValueError("packaged-only receipt before stop")
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            if active_boot is not None:
                raise ValueError("scenario success before stop")
            success += 1
    if (pending is not None or active_boot is not None or boots != ["start", "stop"] * 3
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
    p.add_argument("package", type=Path)
    args = p.parse_args()
    package_sha = hashlib.sha256(read(args.package)).hexdigest()
    actual, ages = verify(read(args.transcript).decode("utf-8-sig"), read(args.log), package_sha)
    print(f"All three actual boot package SHA256={package_sha}")
    print("Actual Raevyx pending-family receipt: five distinct child UUIDs created once "
          "after cold pending 2/3 and identical on active cold replay")
    for child in CHILDREN:
        print(f"{child}: UUID {actual[child]}, birth growth remaining {ages[child]}")


if __name__ == "__main__":
    main()
