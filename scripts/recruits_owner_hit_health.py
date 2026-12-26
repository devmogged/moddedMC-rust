#!/usr/bin/env python3
"""Verify actual victim health before and after each real owner strike.

Pass the console transcript produced by scripts/scenario.ps1 (tee its stdout),
not the raw server log. The shared unchanged scenario has one hit; the complete
candidate has four, including the forbidden same-escort and valid rival-escort
cases. Every one must damage the selected victim, independent of guard targeting.
"""
from __future__ import annotations

import argparse
import math
import re
from pathlib import Path

QUERY = "> cmd data get entity @e[tag=other_guard,limit=1] Health"
HEALTH = re.compile(r"^  ok: .+ has the following entity data: ([0-9]+(?:\.[0-9]+)?)f$")
HIT = re.compile(r"^  ok: \[bot\] did: attack villager(?: |$)")


def read_pairs(transcript: str, count: int) -> list[tuple[float, float]]:
    events: list[float | None] = []
    pending = False
    for line in transcript.splitlines():
        if line == QUERY:
            if pending:
                raise ValueError("the previous health query did not receive an answer")
            pending = True
        elif pending and line.startswith("  ok: "):
            match = HEALTH.fullmatch(line)
            if not match:
                raise ValueError("expected the selected victim's numeric health: " + line)
            value = float(match[1])
            if not math.isfinite(value) or value < 0:
                raise ValueError("invalid health observation")
            events.append(value)
            pending = False
        elif pending and line.startswith("> ") and not line.startswith("> await "):
            raise ValueError("another command intervened before the health answer")
        elif HIT.match(line):
            events.append(None)
    if pending or len(events) != count * 3:
        raise ValueError(f"expected {count} health/attack/health sequences, got {events}")
    pairs = []
    for index in range(0, len(events), 3):
        before, attack, after = events[index:index + 3]
        if before is None or attack is not None or after is None or not after < before:
            raise ValueError(f"hit {index // 3 + 1} did not demonstrably lower health: "
                             f"{events[index:index + 3]}")
        pairs.append((before, after))
    return pairs


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("count", type=int, choices=(1, 4))
    args = parser.parse_args()
    for index, (before, after) in enumerate(read_pairs(args.log.read_text(), args.count), 1):
        print(f"Confirmed owner hit {index}: victim health {before:g} -> {after:g}")


if __name__ == "__main__":
    main()
