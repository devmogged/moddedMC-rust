"""Verify the ordered anvil row-arity fixture receipts, not live gameplay."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (ANVIL_ROW_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
READY = re.compile(PREFIX + r"Started server; took(?:\s|$)")
STOP = "[scenario] normal-stop exit-code=0"
INVENTORY = re.compile(PREFIX + r"tester has the following entity data: (\[.*\])$")
DAMAGE = re.compile(PREFIX + r"tester has the following entity data: ([0-9]+)$")
XP = re.compile(PREFIX + r"tester has ([0-9]+) experience levels$")
ENTRY = re.compile(
    r'\{Slot: (-?[0-9]+)b, components: \{(.*?)\}, count: ([0-9]+), '
    r'id: "minecraft:([a-z0-9_]+)"\}'
)
MARK = re.compile(r"(?:^|, )minecraft:custom_data: \{RowProof: ([0-9]+)\}(?=, |$)")
TOOL_DAMAGE = re.compile(r"(?:^|, )minecraft:damage: ([0-9]+)(?=, |$)")
FORBIDDEN = re.compile(
    r"moddedmc: (?:using local |cannot read local asset JAR)|"
    r"panicked|failed to register|failed to commit|\[bot\] error", re.IGNORECASE
)
# The native process can log an unsuccessful save or sync and still exit 0.
STOP_FAILURE = re.compile(
    r"Failed to save|Failed to flush|Failed to write chunk|Failed to write region|"
    r"Failed to join map save task:|Failed to join map save task during shutdown:|"
    r"Failed flushing chunk data:|Failed flushing entity data:|Failed flushing due regions:|"
    r"Failed syncing idle regions:|Failed writing Chunk to disk |Failed writing region file:"
)
CONFIG = {
    "repairItemChanges": [
        "diamond_pickaxe=emerald,minecraft:amethyst_shard=invalid",
        "netherite_pickaxe=emerald,minecraft:amethyst_shard==",
    ]
}
MARKERS = (
    "ANVIL_ROW_READY",
    "ANVIL_ROW_REFUSED",
    "ANVIL_ROW_VANILLA_PAID",
    "ANVIL_ROW_TRAILING_FIRST",
    "ANVIL_ROW_TRAILING_PAID",
    "ANVIL_ROW_COLD",
)
START = {
    "diamond_pickaxe": (11, 800),
    "emerald": (12, None),
    "diamond": (13, None),
    "netherite_pickaxe": (14, 800),
    "amethyst_shard": (15, None),
}
PAID_FIRST = {
    "diamond_pickaxe": (11, 410),
    "emerald": (12, None),
    "netherite_pickaxe": (14, 800),
    "amethyst_shard": (15, None),
}
PREVIEW_FIRST = {
    "diamond_pickaxe": (11, 410),
    "emerald": (12, None),
    "amethyst_shard": (15, None),
}
PAID_LAST = {
    "diamond_pickaxe": (11, 410),
    "netherite_pickaxe": (14, 293),
    "emerald": (12, None),
}
EXPECTED = (START, START, PAID_FIRST, PREVIEW_FIRST, PAID_LAST, PAID_LAST)
EXPECTED_XP = (10, 10, 9, 9, 8, 8)
EXPECTED_DAMAGE = ((), (), (410,), (), (293,), (410, 293))


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def parse_inventory(raw: str) -> tuple[dict, dict]:
    """Read the pinned raw NBT display, which sorts unquoted compound keys."""
    require(raw.startswith("[") and raw.endswith("]") and "<...>" not in raw,
            "missing or folded full inventory")
    inner = raw[1:-1]
    items: dict[str, tuple[int, int | None]] = {}
    slots: dict[str, int] = {}
    pos = 0
    while pos < len(inner):
        entry = ENTRY.match(inner, pos)
        require(entry is not None, "unrecognized inventory entry")
        assert entry is not None
        slot, components, count, item = entry.groups()
        marks = MARK.findall(components)
        damages = TOOL_DAMAGE.findall(components)
        require(len(marks) == 1 and len(damages) <= 1 and count == "1",
                "missing marker, duplicated damage or wrong stack count")
        require(item not in items and int(slot) not in slots.values(),
                "duplicate item identity or slot")
        items[item] = (int(marks[0]), int(damages[0]) if damages else None)
        slots[item] = int(slot)
        pos = entry.end()
        if pos < len(inner):
            require(inner.startswith(", ", pos) and pos + 2 < len(inner),
                    "unparsed inventory suffix")
            pos += 2
    return items, slots


def unique_order(values: list[int]) -> tuple[int, ...]:
    result: list[int] = []
    for value in values:
        if not result or result[-1] != value:
            result.append(value)
    return tuple(result)


def verify(log: str) -> str:
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    require(not any(STOP_FAILURE.search(line) for line in lines),
            "native save/flush/write failure")
    packages: list[tuple[int, str]] = []
    boots: list[tuple[int, str]] = []
    ready: list[int] = []
    stops: list[int] = []
    markers: list[tuple[int, str]] = []
    for i, line in enumerate(lines):
        if line.startswith("[mods] SHA256 "):
            package = PACKAGE.fullmatch(line)
            require(package is not None, "unexpected package receipt")
            assert package is not None
            packages.append((i, package.group(1).lower()))
        if line.startswith("[scenario] packaged-assets-only="):
            boot = BOOT.fullmatch(line)
            require(boot is not None, "invalid packaged boot")
            assert boot is not None
            boots.append((i, boot.group(1)))
        if READY.match(line):
            ready.append(i)
        if line.startswith("[scenario] normal-stop exit-code="):
            require(line == STOP, "failed or malformed normal stop")
            stops.append(i)
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two complete packaged-only boots")
    require([boot for _, boot in boots] == ["1", "2"]
            and packages[0][1] == packages[1][1],
            "boot order or exact staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == MARKERS,
            "missing or reordered anvil row controls")
    pos = [i for i, _ in markers]
    require(packages[0][0] < boots[0][0] < ready[0] < pos[0] < pos[4] < stops[0]
            < packages[1][0] < boots[1][0] < ready[1] < pos[5] < stops[1],
            "observations not separated by two actual package boots")
    require(any("Saved the game" in line for line in lines[pos[4] + 1:stops[0]]),
            "missing explicit save receipt before cold boot")

    for stage, start in enumerate(pos):
        end = stops[0] if stage == 4 else stops[1] if stage == 5 else pos[stage + 1]
        window = lines[start + 1:end]
        raw = [(i, m.group(1)) for i, line in enumerate(window)
               if (m := INVENTORY.fullmatch(line))]
        xp = [(i, int(m.group(1))) for i, line in enumerate(window)
              if (m := XP.fullmatch(line))]
        damage = [(i, int(m.group(1))) for i, line in enumerate(window)
                  if (m := DAMAGE.fullmatch(line))]
        require(bool(raw) and bool(xp), f"{MARKERS[stage]} missing full inventory or XP")
        for _, receipt in raw:
            items, slots = parse_inventory(receipt)
            require(items == EXPECTED[stage],
                    f"{MARKERS[stage]} incorrect full inventory/identity/damage")
            if stage in (0, 1):
                require(slots == {item: i for i, item in enumerate(START)},
                        "initial/refused hotbar identity changed")
        require(all(value == EXPECTED_XP[stage] for _, value in xp),
                f"{MARKERS[stage]} wrong level payment")
        require(unique_order([value for _, value in damage]) == EXPECTED_DAMAGE[stage],
                f"{MARKERS[stage]} wrong/missing raw scalar damage")
        require(raw[-1][0] < (damage[0][0] if damage else xp[0][0])
                and (not damage or damage[-1][0] < xp[0][0]),
                f"{MARKERS[stage]} inventory/damage/XP receipts out of order")
    return packages[1][1]


def verify_run(run: Path) -> str:
    expected = Path(__file__).with_name("diamond-repair.json").read_bytes()
    actual = (run / "config/quark/diamond-repair.json").read_bytes()
    require(actual == expected and json.loads(expected.decode("utf-8-sig")) == CONFIG,
            "wrong exact copied row-arity configuration bytes")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        sha = verify_run(args.run)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Anvil row-arity receipt refused: {error}\n")
    print(f"Ordered full inventories, XP and two normal package boots match {sha}")
    print("Require separate actual scenario PASS, bot preview/click checks and matching artifacts.")


if __name__ == "__main__":
    main()
