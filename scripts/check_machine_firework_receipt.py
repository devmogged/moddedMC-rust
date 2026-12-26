#!/usr/bin/env python3
"""Check the two real, frozen Minecraft entity receipts from one custody scenario."""

from __future__ import annotations

import argparse
import re
from pathlib import Path

ANSI = re.compile(r"\x1b\[[0-9;]*m")
PREFIX = r"\s*ok:\s+Firework Rocket has the following entity data:\s+"
UUID = re.compile(PREFIX + r"\[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]\s*")
LIFETIME = re.compile(PREFIX + r"(\d+)\s*")


def verify(transcript: str) -> tuple[tuple[int, ...], int]:
    identities = []
    lifetimes = []
    for raw in transcript.splitlines():
        line = ANSI.sub("", raw)
        if match := UUID.fullmatch(line):
            identities.append(tuple(map(int, match.groups())))
        elif match := LIFETIME.fullmatch(line):
            lifetimes.append(int(match.group(1)))
    if (
        len(identities) != 2
        or identities[0] != identities[1]
        or any(not -(2**31) <= value < 2**31 for value in identities[0])
        or identities[0] == (0, 0, 0, 0)
    ):
        raise ValueError(f"expected the same single native UUID across both frozen boots: {identities}")
    if len(lifetimes) != 2 or lifetimes[0] != lifetimes[1] or not 40 <= lifetimes[0] <= 51:
        raise ValueError(f"expected the same native flight-duration-three lifetime: {lifetimes}")
    return identities[0], lifetimes[0]


def self_test() -> None:
    uuid = "  ok: Firework Rocket has the following entity data: [I; -1, 2, -3, 4]"
    life = "  ok: Firework Rocket has the following entity data: 46"
    control = "\n".join(["> await-cmd 10 a fabricated UUID", uuid, life, uuid, life])
    if verify(control) != ((-1, 2, -3, 4), 46):
        raise RuntimeError("valid two-boot receipt not recognized")
    for malformed in (
        control.replace(uuid, "", 1),
        control + "\n" + uuid,
        control.replace(uuid, uuid.replace("-3", "-9"), 1),
        control.replace(life, life.replace("46", "47"), 1),
        control.replace("46", "52"),
        control.replace("  ok:", "  observed:"),
    ):
        try:
            verify(malformed)
        except ValueError:
            continue
        raise RuntimeError("invalid receipt was accepted")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        print("Machine rocket receipt parser controls passed")
    elif args.transcript is not None:
        identity, lifetime = verify(args.transcript.read_text(encoding="utf-8"))
        print(f"Same recovered native rocket UUID {identity}, LifeTime={lifetime}")
    else:
        parser.error("supply a transcript or --self-test")


if __name__ == "__main__":
    main()
