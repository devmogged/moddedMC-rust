"""Check three separate Industrial Iron Plate config receipt arms; never launch a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CASES = {
    "DEFAULT": ("default.json", {"enabled": True}),
    "PLATE_OFF": ("plate-off.json", {"enabled": True, "enableIronPlates": False}),
    "MODULE_OFF": ("module-off.json", {"enabled": False, "enableIronPlates": True}),
}
RECIPES = (
    "quark:building/crafting/iron_pillar",
    "quark:building/crafting/iron_plate",
    "quark:building/crafting/rusty_iron_plate",
    "quark:building/crafting/rusty_iron_plate_from_iron_plate",
    "quark:building/crafting/slabs/iron_plate_slab",
    "quark:building/crafting/slabs/rusty_iron_plate_slab",
    "quark:building/crafting/stairs/iron_plate_stairs",
    "quark:building/crafting/stairs/rusty_iron_plate_stairs",
    "quark:building/crafting/vertslabs/iron_plate_vertical_slab",
    "quark:building/crafting/vertslabs/iron_plate_vertical_slab_revert",
    "quark:building/crafting/vertslabs/rusty_iron_plate_vertical_slab",
    "quark:building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert",
    "quark:building/stonecutting/iron_pillar_stonecutter",
    "quark:building/stonecutting/slabs/iron_plate_slab_stonecutter",
    "quark:building/stonecutting/slabs/rusty_iron_plate_slab_stonecutter",
    "quark:building/stonecutting/stairs/iron_plate_stairs_stonecutter",
    "quark:building/stonecutting/stairs/rusty_iron_plate_stairs_stonecutter",
)
ADVANCES = (
    "quark:recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab",
    "quark:recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab_revert",
    "quark:recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab",
    "quark:recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert",
)
PRESERVED = (
    "quark:building/stonecutting/vertslabs/iron_plate_vertical_slab_stonecutter",
    "quark:building/stonecutting/vertslabs/rusty_iron_plate_vertical_slab_stonecutter",
)
REGISTRATION = (
    ("quark:iron_plate", 1),
    ("quark:rusty_iron_plate", 1),
    ("quark:iron_pillar", 3),
    ("quark:iron_plate_vertical_slab", 10),
    ("quark:rusty_iron_plate_vertical_slab", 10),
)
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (IP_[A-Z_]+)$")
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
    return (f"IP_{mode}_READY", "IP_ADMITTED", "IP_CRAFT_BEGIN", "IP_CRAFT_END",
            "IP_STONE_BEGIN", "IP_STONE_END", "IP_COLD_BEGIN", "IP_COLD_END")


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
    positions = {name.removeprefix("IP_"): i for i, name in markers}
    positions["READY"] = positions[f"{mode}_READY"]
    last = "STONE_END"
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
        for block, states in REGISTRATION:
            require(
                any(f"registered content block {block} ({states} states)" in line
                    for line in lines[boots[boot][0] + 1:positions[boundary]]),
                f"{mode} boot {boot + 1}: missing plate registration",
            )

    expected_unknown = [] if mode == "DEFAULT" else [
        *(("recipe", recipe) for recipe in RECIPES),
        *(("advancement", advance) for advance in ADVANCES),
    ]
    expected_unlocks = len(PRESERVED) + (len(RECIPES) if mode == "DEFAULT" else 0)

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
    counts("CRAFT_BEGIN", "CRAFT_END", [0, 24] if mode == "DEFAULT" else [8, 0])
    stone_counts = [0, 0, 1 if mode == "DEFAULT" else 0, 2, 2]
    counts("STONE_BEGIN", "STONE_END", stone_counts)
    counts("COLD_BEGIN", "COLD_END", stone_counts)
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
    vertical = Path(__file__).with_name("vertical-enabled.json").read_bytes()
    require((run / "config/quark/vertical-slabs.json").read_bytes() == vertical,
            f"{mode}: wrong retained vertical-slabs config bytes")
    vertical_config = json.loads(vertical.decode("utf-8-sig"))
    require(isinstance(vertical_config, dict) and vertical_config.keys() == {"enabled"}
            and vertical_config["enabled"] is True, "authored vertical config changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)


def verify_all(default: Path, plate_off: Path, module_off: Path) -> str:
    runs = {"DEFAULT": default, "PLATE_OFF": plate_off, "MODULE_OFF": module_off}
    require(len({path.resolve() for path in runs.values()}) == 3,
            "each config requires its own distinct isolated run")
    packages = [verify_run(run, mode) for mode, run in runs.items()]
    require(len(set(packages)) == 1, "three independent runs must use the same matched package")
    return packages[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("default", type=Path)
    parser.add_argument("plate_off", type=Path)
    parser.add_argument("module_off", type=Path)
    args = parser.parse_args()
    try:
        sha = verify_all(args.default, args.plate_off, args.module_off)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Industrial Iron Plate recipe-gate receipt refused: {error}\n")
    print(f"All three separate case receipts use package {sha}")
    print("Require three actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
