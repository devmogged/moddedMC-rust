"""Check the exact two frozen counter readouts of an actual wide-fuel scenario log."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CONFIG = {
    "burnsForever": False,
    "charcoalBlockFuelTime": 72000,
    "blazeLanternFuelTime": 150000,
    "stickBlockFuelTime": 0,
}
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(
    PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (WF_[A-Z_]+)$"
)
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
FENCE = re.compile(
    PREFIX + r"Completed overworld game time (401|402): (0|[1-9][0-9]*) tick\(s\)$"
)
POSITIONS = {"1026, 200, 1027": 72000, "1029, 200, 1027": 75000}
MARKERS = (
    "WF_NORMAL_READY", "WF_NORMAL_PAID",
    "WF_FAST_READY", "WF_FAST_PAID",
    "WF_ZERO_READY", "WF_ZERO_REFUSED", "WF_FIRST_OUTPUT",
    "WF_BEFORE_BEGIN", "WF_BEFORE_END",
    "WF_COLD_ITEMS", "WF_AFTER_BEGIN", "WF_AFTER_END",
    "WF_EMPTY_INPUT_SLOT", "WF_NEW_SMELT", "WF_COLLECTED",
)
FORBIDDEN = re.compile(
    r"invalid compressed-blocks|panicked|failed to register|carrier slots exhausted|\[bot\] error",
    re.IGNORECASE,
)


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def _snapshot(lines: list[str], start: int, end: int) -> dict[str, int]:
    values: dict[str, list[int]] = {pos: [] for pos in POSITIONS}
    for line in lines[start + 1:end]:
        for pos, total in POSITIONS.items():
            preface = PREFIX + re.escape(pos) + r" has the following block data: "
            if re.match(preface, line):
                match = re.fullmatch(preface + r"([1-9][0-9]{4})", line)
                _require(match is not None, f"{pos}: expected exact unsuffixed NBT Int")
                assert match is not None
                value = int(match.group(1))
                _require(65535 < value <= total, f"{pos}: counter was not still wide")
                values[pos].append(value)
    _require(
        all(len(items) == 1 for items in values.values()),
        "missing, repeated, or ambiguous frozen counter readout",
    )
    return {pos: items[0] for pos, items in values.items()}


def verify(log: str) -> dict[str, int]:
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    _require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    packages: list[tuple[int, str]] = []
    boots: list[tuple[int, str]] = []
    ready: list[int] = []
    fences: dict[str, list[tuple[int, int]]] = {"401": [], "402": []}
    markers: list[tuple[int, str]] = []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if match := FENCE.fullmatch(line):
            fences[match.group(1)].append((i, int(match.group(2))))
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            # A retried read-only await-cmd may produce the same marker twice.
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    _require(len(packages) == len(boots) == len(ready) == 2, "expected two packaged-only boots")
    _require(
        [boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
        "boot order or staged package SHA-256 changed",
    )
    _require(tuple(name for _, name in markers) == MARKERS, "missing or reordered scenario marker")
    positions = {name: i for i, name in markers}
    _require(
        packages[0][0] < boots[0][0] < ready[0] < positions["WF_NORMAL_READY"]
        < positions["WF_BEFORE_END"] < packages[1][0] < boots[1][0] < ready[1]
        < positions["WF_COLD_ITEMS"],
        "frozen readouts were not separated by a second actual package boot",
    )
    for nonce, lower, upper in (
        ("401", positions["WF_FIRST_OUTPUT"], positions["WF_BEFORE_BEGIN"]),
        ("402", ready[1], positions["WF_COLD_ITEMS"]),
    ):
        reads = fences[nonce]
        _require(
            bool(reads) and all(lower < i < upper for i, _ in reads)
            and len({value for _, value in reads}) == 1,
            f"missing or ambiguous completed frozen fence {nonce}",
        )
    before = _snapshot(lines, positions["WF_BEFORE_BEGIN"], positions["WF_BEFORE_END"])
    after = _snapshot(lines, positions["WF_AFTER_BEGIN"], positions["WF_AFTER_END"])
    _require(before == after, "cold boot did not preserve both exact remaining counters")
    return after


def verify_run(run: Path) -> dict[str, int]:
    expected = Path(__file__).with_name("config.json").read_bytes()
    actual = (run / "config/quark/compressed-blocks.json").read_bytes()
    _require(actual == expected, "wrong retained wide-fuel configuration bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    _require(
        isinstance(parsed, dict) and parsed.keys() == CONFIG.keys()
        and all(type(parsed[key]) is type(value) and parsed[key] == value
                for key, value in CONFIG.items()),
        "authored fixture configuration changed",
    )
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario run directory")
    args = parser.parse_args()
    try:
        values = verify_run(args.run)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Wide-fuel receipt refused: {error}\n")
    print(f"Exact frozen counter readouts match: {values}")
    print("Require the actual independent scenario PASS and exact host/package receipt too.")


if __name__ == "__main__":
    main()
