"""Check retained three-module resource-admission receipts. Never launch a server."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
from pathlib import Path

CASES = {
    "ENABLED": (True, True, True),
    "DISABLED": (False, False, False),
    "SELECTIVE": (True, False, True),
}
MODULES = (
    ("GOLD", "quark:gold_bars", "quark:building/crafting/gold_bars",
     "quark:recipes/building_blocks/building/crafting/gold_bars", 32, "gold-bars.json"),
    ("CHUTE", "quark:chute", "quark:automation/crafting/chute",
     "quark:recipes/redstone/automation/crafting/chute", 2, "chute.json"),
    ("RANDOMIZER", "quark:redstone_randomizer", "quark:automation/crafting/redstone_randomizer",
     "quark:recipes/redstone/automation/crafting/redstone_randomizer", 12,
     "redstone-randomizer.json"),
)
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] QA_([A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) (\S+\.mmc)$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
NORMAL_STOP = "[scenario] normal-stop exit-code=0"
REGISTRATION = re.compile(r"registered content block (quark:[a-z_]+) \(([0-9]+) states\)$")
UNKNOWN = re.compile(PREFIX + r"Unknown (advancement|recipe|item) '([a-z0-9_:/.+-]+)'$")
UNLOCKED = re.compile(PREFIX + r"Unlocked ([0-9]+) recipe\(s\) for (\S+)$")
GIVEN = re.compile(PREFIX + r"Gave ([0-9]+) .+ to (\S+)$")
FOUND = re.compile(PREFIX + r"Found ([1-9][0-9]*) matching item\(s\) on player (\S+)$")
NONE = re.compile(PREFIX + r"No items were found on player (\S+)$")
SAVED = re.compile(PREFIX + r"Saved the game$")
FAILED = re.compile(r"panicked|failed to register|carrier slots exhausted|\[bot\] error", re.IGNORECASE)
STORAGE_FAILURE = re.compile(
    r"Failed to save|Failed to flush|Failed to write chunk|Failed to write region"
    r"|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions"
    r"|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task(?::| during shutdown)"
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def expect_markers(mode: str) -> tuple[str, ...]:
    keys = ["READY"]
    for name, *_ in MODULES:
        keys.extend(f"{name}_{kind}" for kind in ("ADV", "RECIPE", "ITEM"))
    keys.extend(("CONTROL_RECIPE", "CONTROL_ITEM", "END"))
    return tuple(f"{mode}_{phase}_{key}" for phase in ("FIRST", "COLD") for key in keys)


def observations(lines: list[str]) -> list[tuple[str, str, str]]:
    result = []
    for line in lines:
        if match := UNKNOWN.fullmatch(line):
            result.append(("unknown", match.group(1), match.group(2)))
        elif match := UNLOCKED.fullmatch(line):
            result.append(("unlock", match.group(1), match.group(2)))
        elif match := GIVEN.fullmatch(line):
            result.append(("give", match.group(1), match.group(2)))
        elif match := FOUND.fullmatch(line):
            result.append(("count", match.group(1), match.group(2)))
        elif match := NONE.fullmatch(line):
            result.append(("count", "0", match.group(1)))
    return result


def verify(log: str, mode: str) -> str:
    require(mode in CASES, "unknown trio configuration")
    enabled = CASES[mode]
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FAILED.search(line) or STORAGE_FAILURE.search(line) for line in lines),
            "server, native storage or bot failure")
    packages, boots, ready, stops, markers = [], [], [], [], []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(2), match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if line.startswith("[scenario] normal-stop exit-code="):
            require(line == NORMAL_STOP, "nonzero or malformed normal stop")
            stops.append(i)
        if match := MARKER.fullmatch(line):
            if not markers or markers[-1][1] != match.group(1):
                markers.append((i, match.group(1)))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two complete packaged-only boots/stops")
    require([boot for _, boot in boots] == ["1", "2"] and
            all(name == "quark.mmc" for _, name, _ in packages) and
            packages[0][2] == packages[1][2], "wrong boot/package selection or changed hash")
    require(tuple(name for _, name in markers) == expect_markers(mode),
            "missing or reordered trio observations")
    pos = {name: i for i, name in markers}
    targets = {item for _, item, *_ in MODULES}
    expected_reg = sorted((item, str(states)) for (_, item, _, _, states, _), on
                          in zip(MODULES, enabled) if on)
    for i, (phase, cold) in enumerate((("FIRST", False), ("COLD", True))):
        stem = f"{mode}_{phase}"
        previous_stop = -1 if i == 0 else stops[0]
        require(previous_stop < packages[i][0] < boots[i][0] < ready[i] <
                pos[f"{stem}_READY"] < pos[f"{stem}_END"] < stops[i],
                "incorrect package, marker or normal-stop chronology")
        expected_start_reg = []
        for line in lines[boots[i][0] + 1:pos[f"{stem}_READY"]]:
            if (match := REGISTRATION.search(line)) and match.group(1) in targets:
                expected_start_reg.append((match.group(1), match.group(2)))
        require(sorted(expected_start_reg) == expected_reg, f"{stem}: wrong native registration")
        require(not any((match := REGISTRATION.search(line)) and match.group(1) in targets
                        for line in lines[pos[f"{stem}_READY"] + 1:stops[i]]),
                f"{stem}: unexpected late registration")
        require(any(SAVED.fullmatch(line) for line in lines[pos[f"{stem}_END"] + 1:stops[i]]),
                f"{stem}: missing save receipt")

        begin = f"{stem}_READY"

        def advance(mark: str, expected: list[tuple[str, str, str]]) -> None:
            nonlocal begin
            end = f"{stem}_{mark}"
            actual = observations(lines[pos[begin] + 1:pos[end]])
            require(actual == expected, f"{stem} {mark}: unexpected named response or count")
            begin = end

        for (name, item, recipe, advancement, _, _), on in zip(MODULES, enabled):
            # Enabled ADV marker comes from the authored natural selector before
            # the explicit recipe command, not an advancement grant.
            advance(f"{name}_ADV", [] if on else [("unknown", "advancement", advancement)])
            advance(f"{name}_RECIPE", [("unlock", "1", "tester")] if on
                    else [("unknown", "recipe", recipe)])
            expected = ([("count", "1", "tester")] if cold else
                        [("give", "1", "tester"), ("count", "1", "tester")]) if on else [
                            ("unknown", "item", item)]
            advance(f"{name}_ITEM", expected)
        advance("CONTROL_RECIPE", [("unlock", "1", "tester")])
        advance("CONTROL_ITEM", [("count", "1", "tester")] if cold else
                [("give", "1", "tester"), ("count", "1", "tester")])
        advance("END", [])
    return packages[0][2]


def ordinary_entry(metadata, *, directory: bool) -> bool:
    reparse = getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return not reparse and kind(metadata.st_mode)


def verify_run(run: Path, mode: str) -> str:
    require(mode in CASES, "unknown trio configuration")
    choices = []
    for i, ((_, _, _, _, _, destination), on) in enumerate(zip(MODULES, CASES[mode])):
        filename = ("gold-" if i == 0 else "") + ("enabled" if on else "disabled") + ".json"
        expected = {"enabled": on}
        if i == 0:
            expected["generateInNetherFortress"] = not on
        choices.append((destination, filename, expected))
    choices.append(("grate.json", "enabled.json", {"enabled": True}))
    for destination, filename, expected in choices:
        authored = Path(__file__).with_name(filename).read_bytes()
        require((run / "config/quark" / destination).read_bytes() == authored,
                f"{mode}: wrong retained exact {destination} bytes")
        parsed = json.loads(authored.decode("utf-8-sig"))
        require(isinstance(parsed, dict) and parsed.keys() == expected.keys()
                and all(parsed[key] is value for key, value in expected.items()),
                f"{mode}: authored configuration changed")
    receipt = verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)
    mods = run / "mods"
    require(ordinary_entry(mods.lstat(), directory=True), f"{mode}: wrong retained mods directory")
    archives = {}
    for entry in mods.iterdir():
        if entry.name == ".cache":
            require(ordinary_entry(entry.lstat(), directory=True), f"{mode}: invalid native cache")
        else:
            require(entry.name == "quark.mmc" and ordinary_entry(entry.lstat(), directory=False),
                    f"{mode}: unexpected retained package entry")
            with entry.open("rb") as stream:
                archives[entry.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    require(archives == {"quark.mmc": receipt}, f"{mode}: retained package differs from logs")
    return receipt


def verify_all(enabled: Path, disabled: Path, selective: Path) -> str:
    runs = {"ENABLED": enabled, "DISABLED": disabled, "SELECTIVE": selective}
    require(len({path.resolve() for path in runs.values()}) == 3,
            "each configuration needs a distinct fresh run")
    hashes = [verify_run(path, mode) for mode, path in runs.items()]
    require(len(set(hashes)) == 1, "all three runs must use the same exact Quark archive")
    return hashes[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("enabled", "disabled", "selective"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        sha = verify_all(args.enabled, args.disabled, args.selective)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Three-module receipt refused: {error}\n")
    print(f"Three retained resource-admission receipts agree on Quark archive {sha}.")
    print("Require actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
