"""Verify future disabled-brewing Resilience receipts; never launch a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CONFIG = {"enabled": True, "enableBrewing": False}
EFFECT = "quark:resilience"
SHELL = "quark:crab_shell"
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (QCR_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
STOP = re.compile(r"\[scenario\] normal-stop exit-code=(-?[0-9]+)$")
DATA = re.compile(PREFIX + r"tester has the following entity data: (.+)$")
ATTRIBUTE = re.compile(PREFIX + r"The value of attribute Knockback Resistance for entity tester is (.+)$")
UNKNOWN_ITEM = re.compile(PREFIX + r"Unknown item '([^']+)'$")
STAGES = ("BASE", "SHELL", "ACTIVE", "COLD", "COLD_SHELL", "CLEAR")
MARKERS = tuple(f"QCR_{stage}_{edge}" for stage in STAGES for edge in ("BEGIN", "END"))
FORBIDDEN = re.compile(
    r"panicked|"
    r"^(?!(?-i:[0-9]{2}:[0-9]{2}:[0-9]{2}  INFO moddedmc: registered content block quark:trapped_[a-z0-9_]+_chest \(24 states\))$).*trapped|"
    r"failed to register|carrier slots exhausted|\[bot\] error",
    re.IGNORECASE,
)
STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def verify(log: str) -> dict[str, object]:
    raw_lines = log.lstrip("\ufeff").splitlines()
    require(not any(FORBIDDEN.search(line) or any(bad in line for bad in STOP_FAILURES)
                    for line in raw_lines), "server, bot or stop failure")
    lines = [line.strip() for line in raw_lines]
    packages, boots, ready, stops, markers = [], [], [], [], []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if match := STOP.fullmatch(line):
            stops.append((i, match.group(1)))
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two packaged-only boots and normal stops")
    require([boot for _, boot in boots] == ["1", "2"]
            and [code for _, code in stops] == ["0", "0"]
            and packages[0][1] == packages[1][1], "boot, stop or package identity changed")
    require(tuple(name for _, name in markers) == MARKERS, "missing or reordered effect controls")
    positions = {name: i for i, name in markers}
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions["QCR_BASE_BEGIN"]
        < positions["QCR_ACTIVE_END"] < stops[0][0]
        < packages[1][0] < boots[1][0] < ready[1] < positions["QCR_COLD_BEGIN"]
        < positions["QCR_CLEAR_END"] < stops[1][0], "controls not separated by two complete boots",
    )
    for stage, stop in (("ACTIVE", stops[0][0]), ("CLEAR", stops[1][0])):
        require(any("Saved the game" in line for line in
                    lines[positions[f"QCR_{stage}_END"] + 1:stop]),
                f"{stage}: missing save receipt before normal stop")

    def window(stage: str) -> list[str]:
        return lines[positions[f"QCR_{stage}_BEGIN"] + 1:positions[f"QCR_{stage}_END"]]

    for stage in ("SHELL", "COLD_SHELL"):
        # The command dispatcher prints optional parser context separately.
        # Match only its one exact quoted resource refusal, not an ID prefix.
        unknown = [match.group(1) for line in window(stage)
                   if (match := UNKNOWN_ITEM.fullmatch(line))]
        require(unknown == [SHELL], f"{stage}: missing or wrong actual unknown shell refusal")

    def raw(stage: str) -> list[tuple[str, str]]:
        results = []
        for line in window(stage):
            if match := DATA.fullmatch(line):
                results.append(("data", match.group(1)))
            if match := ATTRIBUTE.fullmatch(line):
                results.append(("attribute", match.group(1)))
        return results

    for stage in ("BASE", "CLEAR"):
        require(raw(stage) == [("attribute", "0")], f"{stage}: expected exact neutral attribute")

    def duration(stage: str) -> int:
        results = raw(stage)
        require(len(results) == 3 and results[0] == ("data", f'"{EFFECT}"')
                and results[1][0] == "data" and results[2] == ("attribute", "0.5"),
                f"{stage}: wrong, missing or repeated actual identity/attribute readout")
        value = results[1][1]
        require(re.fullmatch(r"[1-9][0-9]*", value) is not None and len(value) <= 5,
                f"{stage}: duration must be a positive raw Int")
        ticks = int(value)
        require(ticks <= 12000, f"{stage}: duration exceeds requested effect")
        return ticks

    active, cold = duration("ACTIVE"), duration("COLD")
    require(cold <= active, "cold effect unexpectedly gained duration")
    return {"packageSha256": packages[1][1], "effect": EFFECT, "activeDuration": active,
            "coldDuration": cold, "attributeSequence": [0, 0.5, 0.5, 0],
            "shellRefusals": 2}


def verify_run(run: Path) -> dict[str, object]:
    fixture = Path(__file__).parent
    expected = (fixture / "config.json").read_bytes()
    actual = (run / "config/quark/crabs.json").read_bytes()
    require(actual == expected, "wrong retained Crabs config bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == CONFIG.keys()
            and all(type(parsed[key]) is bool and parsed[key] == value
                    for key, value in CONFIG.items()), "authored Crabs config changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        result = verify_run(args.run)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"Resilience receipt refused: {error}\n")
    print(f"Exact disabled-brewing effect receipts: {result}")
    print("Require separate actual scenario PASS, conditional controls, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
