#!/usr/bin/env python3
"""Verify the original deliberately outside-damaged marker across a cold save."""

import argparse
from decimal import Decimal
from pathlib import Path
import re

ANSI = re.compile(r"\x1b\[[0-9;]*m")
MARKERS = ("TerritoryDamagedControlBeforeSave", "TerritoryDamagedControlAfterReload")
UUID = "00000a93-0000-0001-0000-000000000002"
QUERY = re.compile(r"^> await-cmd .+ && data get entity " + UUID + r" Health$")
HEALTH = re.compile(r"^\s*ok:\s+Iron Golem has the following entity data: ([0-9]+(?:\.[0-9]+)?)f$")


def verify(transcript: str) -> Decimal:
    values = []
    stage = None
    pending = False
    for raw in transcript.splitlines():
        line = ANSI.sub("", raw)
        if line.lstrip().startswith("ok:") and any(line.endswith(marker) for marker in MARKERS):
            if (
                stage is not None
                or pending
                or len(values) >= 2
                or not line.endswith(MARKERS[len(values)])
            ):
                raise ValueError("unexpected or duplicate damaged-control barrier")
            stage = MARKERS[len(values)]
        elif QUERY.fullmatch(line):
            if stage is None or pending:
                raise ValueError("unbound damaged-control UUID query")
            pending = True
        elif pending and line.lstrip().startswith("ok:"):
            match = HEALTH.fullmatch(line)
            if not match:
                raise ValueError("wrong damaged-control health receipt")
            value = Decimal(match.group(1))
            if not Decimal(0) < value < Decimal(100):
                raise ValueError(f"expected actual damage without death, got {value}")
            values.append(value)
            stage = None
            pending = False
        elif pending and line.startswith("> "):
            raise ValueError("another action intervened before damaged-control health")
    if pending or stage is not None or len(values) != 2 or values[0] != values[1]:
        raise ValueError(f"original damaged control health changed across restart: {values}")
    return values[0]


def self_test() -> None:
    query = f"> await-cmd 12 actual && data get entity {UUID} Health"
    before = f"  ok: 00:00:00 INFO [Server] {MARKERS[0]}"
    after = f"  ok: 00:00:00 INFO [Server] {MARKERS[1]}"
    health = "  ok: Iron Golem has the following entity data: 70.58179f"
    good = "\n".join([before, query, health, after, query, health])
    if verify(good) != Decimal("70.58179"):
        raise AssertionError("valid retained damaged health rejected")
    for bad in (
        good.replace(health, "  ok: Iron Golem has the following entity data: 71f", 1),
        good.replace(health, "  ok: Iron Golem has the following entity data: 100f"),
        good.replace(health, "  ok: Iron Golem has the following entity data: 0f"),
        good.replace(query, "", 1),
        good.replace(query, "> cmd data get entity different Health", 1),
        good + "\n" + query,
        good.replace(before, after, 1),
    ):
        try:
            verify(bad)
        except ValueError:
            continue
        raise AssertionError("invalid damaged-health receipt was accepted")
    print("Territory damaged-control health receipt tests passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test and args.transcript is None:
        self_test()
    elif args.transcript is not None and not args.self_test:
        print(
            "Verified original outside-damaged control health across restart:",
            verify(args.transcript.read_text(encoding="utf-8-sig")),
        )
    else:
        parser.error("provide a transcript, or --self-test")
