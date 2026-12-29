"""Check future isolated rune-pool receipts; this script never launches a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

ARMS = {
    "default": ({"enabled": True}, ("DUNGEON", "NETHER", "JUNGLE", "DESERT")),
    "selective": ({
        "enabled": True, "dungeonWeight": 0, "netherFortressWeight": -5,
        "jungleTempleWeight": 4, "desertTempleWeight": 6, "itemQuality": 0,
    }, ("JUNGLE", "DESERT")),
    "disabled": ({
        "enabled": False, "dungeonWeight": 10, "netherFortressWeight": 8,
        "jungleTempleWeight": 8, "desertTempleWeight": 8, "itemQuality": 0,
    }, ()),
}
CELLS = (
    ("DUNGEON", "simple_dungeon", 128),
    ("NETHER", "nether_bridge", 131),
    ("JUNGLE", "jungle_temple", 134),
    ("DESERT", "desert_pyramid", 137),
    ("CONTROL", "dot_fixture_rune_control", 140),
)
RUNE = "quark:smithing_template_rune"
STICK = "minecraft:stick"
PACK_FILES = ("pack.mcmeta",) + tuple(
    f"data/minecraft/loot_table/chests/{name}.json" for _, name, _ in CELLS
)
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (QRL_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
STOP = re.compile(r"\[scenario\] normal-stop exit-code=(-?[0-9]+)$")
DATA = re.compile(PREFIX + r"(-?[0-9]+, -?[0-9]+, -?[0-9]+) has the following block data: (.+)$")
FORBIDDEN = re.compile(
    r"panicked|^(?!(?-i:[0-9]{2}:[0-9]{2}:[0-9]{2}  INFO moddedmc: registered content block quark:trapped_[a-z0-9_]+_chest \(24 states\))$).*trapped|failed to register|carrier slots exhausted|\[bot\] error",
    re.IGNORECASE,
)
STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def sentinel(name: str) -> str:
    return f"dot_rune_pool_{'control' if name == 'dot_fixture_rune_control' else name}"


def table(name: str) -> dict[str, object]:
    return {
        "type": "minecraft:chest",
        "pools": [
            {"rolls": 1, "bonus_rolls": 0, "entries": [{
                "type": "minecraft:empty", "weight": 0, "quality": 0,
            }]},
            {"rolls": 1, "bonus_rolls": 0, "entries": [{
                "type": "minecraft:item", "name": STICK, "weight": 1, "quality": 0,
                "functions": [{"function": "minecraft:set_name",
                               "name": sentinel(name), "target": "item_name"}],
            }]},
        ],
    }


def marker_names(arm: str) -> tuple[str, ...]:
    prefix = f"QRL_{arm.upper()}"
    result = [f"{prefix}_PENDING"]
    for phase in ("", "COLD_"):
        for stage, _, _ in CELLS:
            result.extend((f"{prefix}_{phase}{stage}_BEGIN", f"{prefix}_{phase}{stage}_END"))
    return tuple(result)


def readouts(arm: str, cell: tuple[str, str, int]) -> list[tuple[str, str]]:
    stage, name, x = cell
    pos = f"{x}, 151, 132"
    result = [(pos, f'"{RUNE}"'), (pos, "1")] if stage in ARMS[arm][1] else []
    return result + [(pos, f'"{STICK}"'), (pos, "1"), (pos, f'"{sentinel(name)}"')]


def verify(log: str, arm: str) -> dict[str, object]:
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
            # await-cmd may retry the same successful marker; do not count it as a new arm.
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two packaged-only boots and normal stops")
    require([boot for _, boot in boots] == ["1", "2"]
            and [code for _, code in stops] == ["0", "0"]
            and packages[0][1] == packages[1][1], "boot, stop or package identity changed")
    expected = marker_names(arm)
    require(tuple(name for _, name in markers) == expected, "missing, mixed or reordered arm controls")
    positions = {name: i for i, name in markers}
    prefix = f"QRL_{arm.upper()}"
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions[f"{prefix}_PENDING"]
        < positions[f"{prefix}_CONTROL_END"] < stops[0][0]
        < packages[1][0] < boots[1][0] < ready[1] < positions[f"{prefix}_COLD_DUNGEON_BEGIN"]
        < positions[f"{prefix}_COLD_CONTROL_END"] < stops[1][0],
        "exact table observations were not separated by two normal package boots",
    )
    require(any("Saved the game" in line for line in
                lines[positions[f"{prefix}_CONTROL_END"] + 1:stops[0][0]]),
            "missing save receipt before first normal stop")

    for phase in ("", "COLD_"):
        for cell in CELLS:
            stage = f"{prefix}_{phase}{cell[0]}"
            results = [
                (match.group(1), match.group(2))
                for line in lines[positions[f"{stage}_BEGIN"] + 1:positions[f"{stage}_END"]]
                if (match := DATA.fullmatch(line))
            ]
            require(results == readouts(arm, cell), f"{stage}: wrong, missing or duplicate raw identity/count")
    return {"arm": arm, "packageSha256": packages[1][1], "runeTables": list(ARMS[arm][1]),
            "markedSentinels": len(CELLS), "boots": 2}


def verify_run(run: Path, arm: str) -> dict[str, object]:
    fixture = Path(__file__).parent
    for name, expected_value in (("color-runes", ARMS[arm][0]), ("ancient-tomes", {"enabled": False})):
        config = f"{arm}.json" if name == "color-runes" else "ancient-tomes-disabled.json"
        expected = (fixture / "configs" / config).read_bytes()
        actual = (run / "config/quark" / f"{name}.json").read_bytes()
        require(actual == expected, f"wrong retained {name} config bytes")
        parsed = json.loads(expected.decode("utf-8-sig"))
        require(isinstance(parsed, dict) and parsed.keys() == expected_value.keys()
                and all(type(parsed[key]) is type(value) and parsed[key] == value
                        for key, value in expected_value.items()), f"authored {name} config changed")
    for rel in PACK_FILES:
        expected = (fixture / "datapack" / rel).read_bytes()
        actual = (run / "world/datapacks/quark-rune-pool-proof" / rel).read_bytes()
        require(actual == expected, f"wrong retained isolated datapack bytes: {rel}")
        parsed = json.loads(expected.decode("utf-8-sig"))
        if rel == "pack.mcmeta":
            require(parsed["pack"]["min_format"] == [129, 0]
                    and parsed["pack"]["max_format"] == [129, 0], "wrong DATA pack format")
        else:
            require(json.dumps(parsed, sort_keys=True) == json.dumps(table(Path(rel).stem), sort_keys=True),
                    f"wrong authored deterministic table: {rel}")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"), arm)


def verify_all(runs: dict[str, Path]) -> dict[str, object]:
    require(set(runs) == set(ARMS), "all three arms required")
    require(len(set(path.resolve() for path in runs.values())) == len(ARMS),
            "each arm requires a distinct isolated run directory")
    results = {arm: verify_run(runs[arm], arm) for arm in ARMS}
    require(len({report["packageSha256"] for report in results.values()}) == 1,
            "all arms must use the same exact package SHA-256")
    return results


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for arm in ARMS:
        parser.add_argument(arm, type=Path, help=f"retained successful {arm} run directory")
    args = parser.parse_args()
    try:
        result = verify_all({arm: getattr(args, arm) for arm in ARMS})
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"Rune-pool receipt refused: {error}\n")
    print(f"Exact isolated rune-pool raw receipts: {result}")
    print("Require separate actual scenario PASS, conditional controls, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
