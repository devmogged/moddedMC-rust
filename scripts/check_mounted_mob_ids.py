#!/usr/bin/env python3
"""Bind each boot's real UUID queries to the exact mounted rider and its original root."""
import argparse
import re
from pathlib import Path

QUERY = re.compile(r'^> await-cmd .+ && data get entity @e\[type=(minecraft:item_display|railways:conductor),tag=(qa_3079_root|qa_3079_rider),limit=1\] UUID$')
VALUE = re.compile(r'^  ok: .+ has the following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]$')
ENTITIES = {"minecraft:item_display": "qa_3079_root", "railways:conductor": "qa_3079_rider"}


def check(transcript, expected):
    pairs, partial, pending, original = 0, {}, None, {}
    for line in transcript.splitlines():
        query = QUERY.fullmatch(line)
        if query:
            if pending or ENTITIES.get(query[1]) != query[2] or query[2] in partial:
                raise ValueError("missing or out-of-order physical identity query")
            pending = query[2]
        elif pending and line.startswith("  ok: "):
            match = VALUE.fullmatch(line)
            if not match:
                raise ValueError("identity answer is not a real four-word UUID")
            value = tuple(map(int, match.groups()))
            if not any(value) or any(not -(2**31) <= x < 2**31 for x in value):
                raise ValueError("invalid physical UUID")
            if original.setdefault(pending, value) != value:
                raise ValueError(f"physical identity changed: {pending}")
            partial[pending] = value
            pending = None
            if len(partial) == 2:
                if len(set(partial.values())) != 2:
                    raise ValueError("root and rider cannot share a UUID")
                pairs += 1
                partial.clear()
        elif pending and line.startswith("> "):
            raise ValueError("another action intervened before the UUID observation")
    if pending or partial or pairs != expected or expected < 3:
        raise ValueError(f"expected {expected} complete identity pairs, observed {pairs}")
    return original


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("pairs", type=int)
    args = parser.parse_args()
    print(check(args.transcript.read_text(encoding="utf-8-sig"), args.pairs))
