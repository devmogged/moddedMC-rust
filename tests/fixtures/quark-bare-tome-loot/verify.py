"""Check deterministic bare-tome fixture receipts; never launch a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CONFIG = {
    "lootTables": [
        "dot_fixture/quark_bare_tome,20",
        "minecraft:dot_fixture/quark_bare_tome,0",
        "minecraft:dot_fixture/quark_bare_tome,-7",
    ],
    "itemQuality": 0,
    "enchantNames": ["minecraft:fortune"],
}
TABLE = {
    "type": "minecraft:chest",
    "pools": [
        {"rolls": 1, "bonus_rolls": 0, "entries": [{
            "type": "minecraft:empty", "weight": 0, "quality": 0,
        }]},
        {"rolls": 1, "bonus_rolls": 0, "entries": [{
            "type": "minecraft:item", "name": "minecraft:stick", "weight": 1, "quality": 0,
        }]},
    ],
}
PACK_FILES = (
    "pack.mcmeta",
    "data/minecraft/loot_table/dot_fixture/quark_bare_tome.json",
    "data/minecraft/loot_table/dot_fixture/quark_tome_control.json",
)
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (QT_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
DATA = re.compile(PREFIX + r"(-?[0-9]+, -?[0-9]+, -?[0-9]+) has the following block data: (.+)$")
MARKERS = ("QT_PENDING", "QT_TARGET_BEGIN", "QT_TARGET_END", "QT_CONTROL_BEGIN",
           "QT_CONTROL_END", "QT_COLD_BEGIN", "QT_COLD_END")
TARGET = [("128, 151, 132", "3"), ("128, 151, 132", "1"), ("128, 151, 132", "1")]
CONTROL = [("134, 151, 132", "1")]
FORBIDDEN = re.compile(
    r"panicked|(?<!INFO moddedmc: registered content block quark:)trapped|trapped(?!_[a-z0-9_]+_chest \(24 states\)$)|failed to register|\[bot\] error", re.IGNORECASE
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def verify(log: str) -> dict[str, object]:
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
    require(len(packages) == len(boots) == len(ready) == 2, "expected two packaged-only boots")
    require([boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
            "boot order or staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == MARKERS, "missing or reordered table controls")
    positions = {name: i for i, name in markers}
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions["QT_PENDING"]
        < positions["QT_CONTROL_END"] < packages[1][0] < boots[1][0] < ready[1]
        < positions["QT_COLD_BEGIN"],
        "table observations were not separated by two actual package boots",
    )
    require(any("Saved the game" in line for line in
                lines[positions["QT_CONTROL_END"] + 1:packages[1][0]]),
            "missing save receipt before cold boot")

    def read(stage: str, expected: list[tuple[str, str]]) -> None:
        results = [
            (match.group(1), match.group(2))
            for line in lines[positions[f"QT_{stage}_BEGIN"] + 1:positions[f"QT_{stage}_END"]]
            if (match := DATA.fullmatch(line))
        ]
        require(results == expected, f"{stage}: wrong, missing, typed or repeated exact readout")

    read("TARGET", TARGET)
    read("CONTROL", CONTROL)
    read("COLD", TARGET + CONTROL)
    return {"packageSha256": packages[1][1], "fortuneLevel": 3,
            "targetTomeCount": 1, "targetStickCount": 1, "controlStickCount": 1}


def verify_run(run: Path) -> dict[str, object]:
    fixture = Path(__file__).parent
    expected = (fixture / "config.json").read_bytes()
    actual = (run / "config/quark/ancient-tomes.json").read_bytes()
    require(actual == expected, "wrong retained bare-table configuration bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == CONFIG.keys()
            and all(type(parsed[key]) is type(value) and parsed[key] == value
                    for key, value in CONFIG.items()), "authored configuration changed")
    for rel in PACK_FILES:
        expected = (fixture / "datapack" / rel).read_bytes()
        actual = (run / "world/datapacks/quark-bare-tome-proof" / rel).read_bytes()
        require(actual == expected, f"wrong retained authored datapack bytes: {rel}")
        parsed = json.loads(expected.decode("utf-8-sig"))
        if rel == "pack.mcmeta":
            require(parsed["pack"]["min_format"] == [129, 0]
                    and parsed["pack"]["max_format"] == [129, 0], "wrong DATA pack format")
        else:
            require(json.dumps(parsed, sort_keys=True) == json.dumps(TABLE, sort_keys=True),
                    f"wrong authored deterministic table shape: {rel}")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        result = verify_run(args.run)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"Bare-tome receipt refused: {error}\n")
    print(f"Exact named table raw receipts: {result}")
    print("Require actual separate scenario PASS, conditional controls, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
