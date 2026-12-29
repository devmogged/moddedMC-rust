"""Check three separate Iron Ladder config receipt arms; never launch a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CASES = {
    "DEFAULT": ("default.json", {"enabled": True}),
    "LADDER_OFF": ("ladder-off.json", {"enabled": True, "enableIronLadder": False}),
    "MODULE_OFF": ("module-off.json", {"enabled": False, "enableIronLadder": True}),
}
RECIPE = "quark:building/crafting/iron_ladder"
ADVANCE = "quark:recipes/building_blocks/building/crafting/iron_ladder"
REGISTRATION = ("quark:iron_ladder", "quark:spruce_ladder")
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (IL_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
UNKNOWN = re.compile(PREFIX + r"Unknown (recipe|advancement)(?: ['\"]|: )([a-z0-9_:/.+-]+)['\"]?$")
UNLOCKED = re.compile(PREFIX + r"Unlocked 1 recipe")
FOUND = re.compile(PREFIX + r"Found ([1-9][0-9]*) matching item")
NONE = re.compile(PREFIX + r"No items were found")
FORBIDDEN = re.compile(
    r"panicked|(?<!INFO moddedmc: registered content block quark:)trapped|trapped(?!_[a-z0-9_]+_chest \(24 states\)$)|failed to register|\[bot\] error", re.IGNORECASE
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def expected_markers(mode: str) -> tuple[str, ...]:
    return (f"IL_{mode}_READY", "IL_ADMITTED", "IL_WOOD_BEGIN", "IL_WOOD_END",
            "IL_IRON_BEGIN", "IL_IRON_END", "IL_COLD_BEGIN", "IL_COLD_END")


def verify(log: str, mode: str) -> str:
    require(mode in CASES, "unknown fixture case")
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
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
    require(len(packages) == len(boots) == len(ready) == 2, "expected two normal packaged-only boots")
    require([boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
            "boot order or staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == expected_markers(mode),
            "missing or reordered recipe/paid/refusal controls")
    positions = {name.removeprefix("IL_"): i for i, name in markers}
    positions["READY"] = positions[f"{mode}_READY"]
    last = "IRON_END"
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions["READY"]
        < positions[last] < packages[1][0] < boots[1][0] < ready[1] < positions["COLD_BEGIN"],
        "case observations were not separated by two actual package boots",
    )
    require(any("Saved the game" in line for line in lines[positions[last] + 1:packages[1][0]]),
            "missing save receipt before cold boot")

    def window(begin: str, end: str) -> list[str]:
        return lines[positions[begin] + 1:positions[end]]

    for boot, boundary in ((0, "READY"), (1, "COLD_BEGIN")):
        for block in REGISTRATION:
            require(
                any(f"registered content block {block} (8 states)" in line
                    for line in lines[boots[boot][0] + 1:positions[boundary]]),
                f"{mode} boot {boot + 1}: missing ladder registration",
            )

    expected_unknown = [] if mode == "DEFAULT" else [
        ("recipe", RECIPE), ("advancement", ADVANCE),
    ]
    expected_unlocks = {"DEFAULT": 3, "LADDER_OFF": 2, "MODULE_OFF": 1}[mode]

    def admissions(begin: str, end: str) -> None:
        observed = [
            (match.group(1), match.group(2))
            for line in window(begin, end)
            if (match := UNKNOWN.fullmatch(line))
        ]
        require(observed == expected_unknown, f"{mode} {begin}: wrong recipe/advancement refusal")
        unlocks = sum(bool(UNLOCKED.match(line)) for line in window(begin, end))
        require(unlocks == expected_unlocks,
                f"{mode} {begin}: wrong available recipe-display receipt")

    def counts(begin: str, end: str, expected: list[int]) -> None:
        observed = []
        for line in window(begin, end):
            if match := FOUND.match(line):
                observed.append(int(match.group(1)))
            elif NONE.match(line):
                observed.append(0)
        require(observed == expected, f"{mode} {begin}: wrong/missing/repeated read-only item counts")

    admissions("READY", "ADMITTED")
    admissions("COLD_BEGIN", "COLD_END")
    counts("WOOD_BEGIN", "WOOD_END", [0, 0, 4])
    iron_counts = [0, 0, 3] if mode == "DEFAULT" else [6, 1, 0]
    counts("IRON_BEGIN", "IRON_END", iron_counts)
    counts("COLD_BEGIN", "COLD_END", iron_counts)
    return packages[1][1]


def verify_run(run: Path, mode: str) -> str:
    require(mode in CASES, "unknown fixture case")
    filename, config = CASES[mode]
    expected = Path(__file__).with_name(filename).read_bytes()
    actual = (run / "config/quark/industrial-palette.json").read_bytes()
    require(actual == expected, f"{mode}: wrong retained exact config bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == config.keys()
            and all(type(parsed[key]) is type(value) and parsed[key] == value
                    for key, value in config.items()), f"{mode}: authored config changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)


def verify_all(default: Path, ladder_off: Path, module_off: Path) -> str:
    runs = {"DEFAULT": default, "LADDER_OFF": ladder_off, "MODULE_OFF": module_off}
    require(len({path.resolve() for path in runs.values()}) == 3,
            "each config requires its own distinct isolated run")
    packages = [verify_run(run, mode) for mode, run in runs.items()]
    require(len(set(packages)) == 1, "three independent runs must use the same matched package")
    return packages[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("default", type=Path)
    parser.add_argument("ladder_off", type=Path)
    parser.add_argument("module_off", type=Path)
    args = parser.parse_args()
    try:
        sha = verify_all(args.default, args.ladder_off, args.module_off)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Iron Ladder recipe-gate receipt refused: {error}\n")
    print(f"All three separate case receipts use package {sha}")
    print("Require three actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
