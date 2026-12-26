#!/usr/bin/env python3
"""Verify all four actual paid recruit UUID observations across relocation and cold boot."""
import argparse
import re
from pathlib import Path

TAGS = ("qa_reloc_mounted", "qa_reloc_carrier", "qa_reloc_other")
FIXED_UUIDS = {(2317, 1, 0, 101), (2317, 2, 0, 102), (2317, 3, 0, 103)}
ROUNDS = 4
QUERY = re.compile(
    r"^> await-cmd .+ && data get entity "
    r"@e\[type=recruits:recruit,tag=(qa_reloc_(?:mounted|carrier|other)),limit=1\] UUID$"
)
VALUE = re.compile(
    r"^  ok: .+ has the following entity data: "
    r"\[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]$"
)


def verify(transcript):
    original, partial = {}, {}
    pending = None
    rounds = 0
    for line in transcript.splitlines():
        query = QUERY.fullmatch(line)
        if query:
            if pending or rounds >= ROUNDS or query[1] != TAGS[len(partial)]:
                raise ValueError("missing, repeated, or out-of-order recruit UUID query")
            pending = query[1]
        elif pending and line.startswith("  ok: "):
            match = VALUE.fullmatch(line)
            if not match:
                raise ValueError("expected a real four-word UUID for the pending query")
            value = tuple(map(int, match.groups()))
            if (
                not any(value)
                or value in FIXED_UUIDS
                or any(not -(2**31) <= x < 2**31 for x in value)
            ):
                raise ValueError("invalid paid recruit UUID")
            if original.setdefault(pending, value) != value:
                raise ValueError(f"paid recruit identity changed: {pending}")
            partial[pending] = value
            pending = None
            if len(partial) == len(TAGS):
                if len(set(partial.values())) != len(TAGS):
                    raise ValueError("distinct paid recruits share a UUID")
                rounds += 1
                partial.clear()
        elif pending and line.startswith("> "):
            raise ValueError("another action intervened before the UUID answer")
    if pending or partial or rounds != ROUNDS:
        raise ValueError(f"expected {ROUNDS} complete identity rounds, observed {rounds}")
    return original


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    args = parser.parse_args()
    if not 0 < args.transcript.stat().st_size <= 8 * 1024 * 1024:
        raise ValueError("missing or oversized qualification transcript")
    print("Actual paid recruit UUIDs, equal and distinct in all four rounds:",
          verify(args.transcript.read_text(encoding="utf-8-sig")))


if __name__ == "__main__":
    main()
