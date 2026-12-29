"""Verify retained exact Storage Network Stock/Void scenario receipts only."""
from __future__ import annotations

import argparse
from pathlib import Path
import re

# Existing conditional stage names, grouped by the three normal boots.
STAGES = (
    ("ssn-stock-strict-source", "ssn-stock-loose-paid"),
    ("ssn-stock-loose-cold", "ssn-stock-void-initial", "ssn-stock-void-paid",
     "ssn-stock-void-no-loss", "ssn-stock-void-unpowered", "ssn-stock-void-only-surplus",
     "ssn-stock-void-stable"),
    ("ssn-stock-void-cold", "ssn-stock-first-arena-cold"),
)
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(
    PREFIX + r"(?:(?P<unsigned>\[Not Secure\])\s+)?\[Server\] (?P<name>ssn-stock-[a-z-]+)$"
)
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) ([^\s]+\.mmc)$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([123])$")
READY = re.compile(PREFIX + r"Started server; took(?:\s|$)")
STOP = re.compile(r"\[scenario\] normal-stop exit-code=(-?\d+)$")
DATA = re.compile(r".*following block data: (.+)$")
FOUND = re.compile(PREFIX + r"Found ([1-9][0-9]*) matching item")
NONE = re.compile(PREFIX + r"No items were found")
FORBIDDEN = re.compile(
    r"panicked|could not restore|\[bot\] error:|moddedmc: cannot read local asset JAR|"
    r"moddedmc: using local |Server did not stop within", re.IGNORECASE,
)
# The pinned native engine can report storage failure while the wrapper
# still returns normal exit code 0. Recognize the actual terminal messages.
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:",
    "Failed flushing due regions:", "Failed syncing idle regions:",
    "Failed writing Chunk to disk ", "Failed writing region file:",
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def consecutive_unique(values: list[str]) -> list[str]:
    # A read-only await-cmd may repeat while waiting. Only identical,
    # consecutive relevant receipts are equivalent; reordering is not.
    result = []
    for value in values:
        if not result or result[-1] != value:
            result.append(value)
    return result


def name_literal(value: str, name: str) -> bool:
    # Data get may show a plain quoted text component or its quoted text
    # inside SNBT/escaped JSON. Require the actual exact quoted name token,
    # not a substring such as "Sharpness II". This is not a full component
    # decoder; the conditioned stage separately checks StockVariant/count.
    return re.search(r'\\?"' + re.escape(name) + r'\\?"', value) is not None


def is_custody_receipt(line: str) -> bool:
    return bool(DATA.fullmatch(line) or FOUND.match(line) or NONE.match(line)
                or "Storage cable upgrade installed" in line)


def marker_receipts(lines: list[str]) -> list[tuple[int, int, str]]:
    # Current console /say logs the accepted unsigned broadcast first,
    # then the ordinary announcement. Whole paired read-only retries are
    # equivalent only when consecutive in the relevant marker stream.
    raw = [(i, m.group("name"), bool(m.group("unsigned")))
           for i, line in enumerate(lines) if (m := MARKER.fullmatch(line))]
    require(len(raw) % 2 == 0, "incomplete Stock/Void announcement pair")
    paired = []
    for first, echo in zip(raw[::2], raw[1::2]):
        require(first[2] and not echo[2] and first[1] == echo[1],
                "missing, reversed or mismatched Stock/Void announcement echo")
        require(not any(is_custody_receipt(line) for line in lines[first[0] + 1:echo[0]]),
                "custody evidence embedded inside a Stock/Void announcement pair")
        if paired and paired[-1][2] == first[1]:
            require(not any(is_custody_receipt(line)
                            for line in lines[paired[-1][1] + 1:first[0]]),
                    "contrary or ambiguous custody evidence between marker retries")
            paired[-1] = (paired[-1][0], echo[0], first[1])
        else:
            paired.append((first[0], echo[0], first[1]))
    return paired


def verify(log: str) -> str:
    raw_lines = log.lstrip("\ufeff").splitlines()
    lines = [line.strip() for line in raw_lines]
    require(not any(FORBIDDEN.search(line) for line in lines), "server, bot or packaged-only failure")
    require(not any(marker in line for line in raw_lines for marker in NATIVE_STOP_FAILURES),
            "native storage failure")
    packages, boots, ready, stops = [], [], [], []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            require(match.group(2) == "storagenetwork.mmc", "unexpected package")
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, int(match.group(1))))
        if READY.match(line):
            ready.append(i)
        if match := STOP.fullmatch(line):
            require(match.group(1) == "0", "nonzero normal stop")
            stops.append(i)
    markers = marker_receipts(lines)
    require(len(packages) == len(boots) == len(ready) == len(stops) == 3,
            "expected three complete packaged-only normal boots/stops")
    require([number for _, number in boots] == [1, 2, 3] and
            len({digest for _, digest in packages}) == 1,
            "boot sequence or retained exact package SHA-256 changed")
    require(tuple(name for _, _, name in markers) == sum(STAGES, ()),
            "missing, extra or reordered Stock/Void custody markers")
    first_positions = {name: first for first, _, name in markers}
    last_positions = {name: last for _, last, name in markers}
    for boot, stages in enumerate(STAGES):
        lower = -1 if boot == 0 else stops[boot - 1]
        require(lower < packages[boot][0] < boots[boot][0] < ready[boot] <
                first_positions[stages[0]] <= last_positions[stages[-1]] < stops[boot],
                f"stage group {boot + 1} is not within its own normal package boot")

    def raw(start: int, end: int) -> list[str]:
        return consecutive_unique([m.group(1) for line in lines[start + 1:end]
                                   if (m := DATA.fullmatch(line))])

    def names(start: str, end: int, strict: bool = False) -> None:
        values = raw(last_positions[start], end)
        require(len(values) == (3 if strict else 2) and name_literal(values[0], "Sharpness") and
                not name_literal(values[0], "Unbreaking") and name_literal(values[1], "Unbreaking") and
                not name_literal(values[1], "Sharpness") and (not strict or values[2] == "[]"),
                f"{start}: missing/reordered exact named/empty raw block receipt")

    names("ssn-stock-strict-source", first_positions["ssn-stock-loose-paid"], strict=True)
    names("ssn-stock-loose-paid", stops[0])
    names("ssn-stock-loose-cold", first_positions["ssn-stock-void-initial"])

    def paid_receipts(start: int, end: int) -> list[str]:
        values = []
        for line in lines[start + 1:end]:
            if match := FOUND.match(line):
                values.append("found:" + match.group(1))
            elif NONE.match(line):
                values.append("none")
            elif "Storage cable upgrade installed" in line:
                values.append("installed")
        return consecutive_unique(values)

    require(paid_receipts(ready[0], first_positions["ssn-stock-strict-source"]) ==
            ["found:5", "none", "found:1", "installed"],
            "missing/reordered initial paper/Stock item and install receipts")
    require(paid_receipts(last_positions["ssn-stock-void-no-loss"], first_positions["ssn-stock-void-unpowered"]) ==
            ["found:1", "installed", "none"],
            "missing/reordered separately paid Void item/install/refusal-state receipts")
    return packages[-1][1]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    args = parser.parse_args()
    try:
        log = (args.run / "scenario.log").read_text(encoding="utf-8-sig")
        sha = verify(log)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Stock/Void receipt refused: {error}\n")
    print(f"Ordered three-boot Stock/Void receipt for package {sha}")
    print("Require the actual exact authored scenario PASS, matched artifacts and retained run; checker is not an independent in-game transaction proof.")


if __name__ == "__main__":
    main()
