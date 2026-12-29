"""Check the ordered negative-route fixture receipts, not live placement."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (SC_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
STOP_PREFIX = "[scenario] normal-stop exit-code="
NORMAL_STOP = STOP_PREFIX + "0"
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:",
    "Failed flushing due regions:", "Failed syncing idle regions:",
    "Failed writing Chunk to disk ", "Failed writing region file:",
)
MARKERS = (
    "SC_ROUTE_READY", "SC_ROUTE_PAID", "SC_COLD_MATCH",
    "SC_BORDER_READY", "SC_BORDER_REFUSED", "SC_FINAL",
)
FORBIDDEN = re.compile(
    r"panicked|failed to register|failed to commit|\[bot\] error", re.IGNORECASE
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def verify(log: str) -> str:
    raw_lines = log.lstrip("\ufeff").splitlines()
    lines = [line.strip() for line in raw_lines]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    require(not any(message in line for line in raw_lines for message in NATIVE_STOP_FAILURES),
            "native storage failure")
    stop_lines = [(i, line) for i, line in enumerate(lines) if line.startswith(STOP_PREFIX)]
    require([line for _, line in stop_lines] == [NORMAL_STOP, NORMAL_STOP],
            "expected two exact normal native stops")
    first_stop, last_stop = (i for i, _ in stop_lines)
    packages: list[tuple[int, str]] = []
    boots: list[tuple[int, str]] = []
    ready: list[int] = []
    markers: list[tuple[int, str]] = []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == 2, "expected two packaged-only boots")
    require([boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
            "boot order or staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == MARKERS, "missing or reordered route controls")
    positions = {name: i for i, name in markers}
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions["SC_ROUTE_READY"]
        < positions["SC_ROUTE_PAID"] < first_stop < packages[1][0] < boots[1][0] < ready[1]
        < positions["SC_COLD_MATCH"] < positions["SC_FINAL"] < last_stop,
        "route observations were not separated by two actual package boots",
    )
    require(any("Saved the game" in line for line in
                lines[positions["SC_ROUTE_PAID"] + 1:first_stop]),
            "missing save receipt before cold boot")
    return packages[1][1]


def verify_run(run: Path) -> str:
    expected = Path(__file__).with_name("config.json").read_bytes()
    actual = (run / "config/quark/replace-scaffolding.json").read_bytes()
    require(actual == expected, "wrong retained negative route configuration bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == {"maxBounces"}
            and type(parsed["maxBounces"]) is int and parsed["maxBounces"] == -7,
            "authored negative route configuration changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        sha = verify_run(args.run)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Negative route receipt refused: {error}\n")
    print(f"Ordered conditional route markers and two package boots match {sha}")
    print("Require actual separate scenario PASS, read-only counts, and normal process exits.")


if __name__ == "__main__":
    main()
