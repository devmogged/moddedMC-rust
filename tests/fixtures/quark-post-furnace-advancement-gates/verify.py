"""Supplementary retained post/furnace resource-admission verifier; no execution."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
from pathlib import Path

# posts, ancient, azalea, blossom, furnaces, utility minecart recipes.
CASES = {
    "ENABLED": (True, True, True, True, True, True),
    "DISABLED": (False, True, True, True, False, True),
    "SELECTIVE": (True, False, True, False, True, False),
}
VANILLA = ("acacia", "bamboo", "birch", "cherry", "crimson", "dark_oak",
           "jungle", "mangrove", "oak", "spruce", "warped")
CUSTOM = ("ancient", "azalea", "blossom")
CONFIGS = ("wooden-posts.json", "ancient-wood.json", "azalea-wood.json",
           "blossom-trees.json", "variant-furnaces.json", "utility-recipes.json")


def rows() -> tuple[tuple[str, str | None, str, str, str, int], ...]:
    result = []
    for wood in VANILLA + CUSTOM:
        for prefix in ("", "stripped_"):
            item = f"{prefix}{wood}_post"
            path = (f"building/crafting/posts/{item}" if wood in VANILLA else
                    f"world/crafting/woodsets/{wood}/{item}")
            result.append((item.upper(), f"quark:{item}", f"quark:{path}",
                           f"quark:recipes/building_blocks/{path}",
                           "vanilla" if wood in VANILLA else wood, 4374))
    for item, states in (("blackstone_furnace", 16), ("deepslate_furnace", 8)):
        path = f"building/crafting/furnaces/{item}"
        result.append((item.upper(), f"quark:{item}", f"quark:{path}",
                       f"quark:recipes/misc/{path}", "furnace", states))
    for recipe in ("blackstone_minecarft_tweaked", "deepslate_minecarft_tweaked"):
        path = f"building/crafting/furnaces/{recipe}"
        result.append((recipe.upper(), None, f"quark:{path}",
                       f"quark:recipes/misc/{path}", "minecart", 0))
    return tuple(result)


ROWS = rows()


def enabled(mode: str, group: str) -> bool:
    posts, ancient, azalea, blossom, furnace, minecart = CASES[mode]
    if group == "furnace":
        return furnace
    if group == "minecart":
        return furnace and minecart
    return posts and {"vanilla": True, "ancient": ancient,
                      "azalea": azalea, "blossom": blossom}[group]


PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] QPF_([A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) (\S+\.mmc)$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
STOP = "[scenario] normal-stop exit-code=0"
REGISTRATION = re.compile(r"registered content block (quark:[a-z_]+) \(([0-9]+) states\)$")
UNKNOWN = re.compile(PREFIX + r"Unknown (advancement|recipe|item) '([a-z0-9_:/.+-]+)'$")
UNLOCKED = re.compile(PREFIX + r"Unlocked ([0-9]+) recipe\(s\) for (\S+)$")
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


def markers_for(mode: str) -> tuple[str, ...]:
    keys = ["READY"]
    for key, *_ in ROWS:
        keys.extend((f"{key}_ADV", f"{key}_RECIPE"))
    keys.append("CONTROL")
    return tuple(f"{mode}_{phase}_{key}" for phase in ("FIRST", "COLD") for key in keys)


def observations(lines: list[str]) -> list[tuple[str, str, str]]:
    result = []
    for line in lines:
        if match := UNKNOWN.fullmatch(line):
            result.append(("unknown", match.group(1), match.group(2)))
        elif match := UNLOCKED.fullmatch(line):
            result.append(("unlock", match.group(1), match.group(2)))
    return result


def verify(log: str, mode: str) -> str:
    require(mode in CASES, "unknown post/furnace mode")
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FAILED.search(line) or STORAGE_FAILURE.search(line) for line in lines),
            "native storage, registration, panic or bot failure")
    packages, boots, ready, stops, markers = [], [], [], [], []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(2), match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if line.startswith("[scenario] normal-stop exit-code="):
            require(line == STOP, "nonzero or malformed normal stop")
            stops.append(i)
        if match := MARKER.fullmatch(line):
            if not markers or markers[-1][1] != match.group(1):
                markers.append((i, match.group(1)))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two complete normal packaged-only boots/stops")
    require([boot for _, boot in boots] == ["1", "2"] and
            all(name == "quark.mmc" for _, name, _ in packages) and
            packages[0][2] == packages[1][2], "wrong boot or changed package receipt")
    require(tuple(name for _, name in markers) == markers_for(mode),
            "missing, duplicate or reordered resource observations")
    pos = {name: i for i, name in markers}
    targets = {item for _, item, _, _, _, _ in ROWS if item}
    wanted = sorted((item, str(states)) for _, item, _, _, group, states in ROWS
                    if item and enabled(mode, group))
    for i, phase in enumerate(("FIRST", "COLD")):
        stem = f"{mode}_{phase}"
        previous_stop = -1 if i == 0 else stops[0]
        require(previous_stop < packages[i][0] < boots[i][0] < ready[i]
                < pos[f"{stem}_READY"] < pos[f"{stem}_CONTROL"] < stops[i],
                "wrong package/marker/stop chronology")
        registrations = []
        for line in lines[boots[i][0] + 1:pos[f"{stem}_READY"]]:
            if (match := REGISTRATION.search(line)) and match.group(1) in targets:
                registrations.append((match.group(1), match.group(2)))
        require(sorted(registrations) == wanted, f"{stem}: wrong exact native registrations")
        require(not any((match := REGISTRATION.search(line)) and match.group(1) in targets
                        for line in lines[pos[f"{stem}_READY"] + 1:stops[i]]),
                f"{stem}: unexpected late target registration")
        require(any(SAVED.fullmatch(line) for line in lines[pos[f"{stem}_CONTROL"] + 1:stops[i]]),
                f"{stem}: missing save receipt")

        previous = f"{stem}_READY"

        def check(key: str, expected: list[tuple[str, str, str]]) -> None:
            nonlocal previous
            current = f"{stem}_{key}"
            require(observations(lines[pos[previous] + 1:pos[current]]) == expected,
                    f"{stem} {key}: unexpected named result")
            previous = current

        for key, _, recipe, advancement, group, _ in ROWS:
            on = enabled(mode, group)
            # Positive ADV is emitted by the authored natural advancement
            # selector, before the corresponding named recipe command.
            check(f"{key}_ADV", [] if on else [("unknown", "advancement", advancement)])
            check(f"{key}_RECIPE", [("unlock", "1", "tester")] if on
                  else [("unknown", "recipe", recipe)])
        check("CONTROL", [("unlock", "1", "tester")])
    return packages[0][2]


def ordinary_entry(metadata, *, directory: bool) -> bool:
    reparse = getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return not reparse and kind(metadata.st_mode)


def verify_run(run: Path, mode: str) -> str:
    require(mode in CASES, "unknown post/furnace mode")
    options = []
    for i, (destination, on) in enumerate(zip(CONFIGS, CASES[mode])):
        if i == 5:
            name = "utility-enabled.json" if on else "utility-minecarts-disabled.json"
            expected = {"enabled": True, "enableMinecarts": on}
        else:
            name = "enabled.json" if on else "disabled.json"
            expected = {"enabled": on}
        options.append((destination, name, expected))
    options.append(("grate.json", "enabled.json", {"enabled": True}))
    for destination, name, expected in options:
        authored = Path(__file__).with_name(name).read_bytes()
        require((run / "config/quark" / destination).read_bytes() == authored,
                f"{mode}: wrong retained exact {destination} bytes")
        parsed = json.loads(authored.decode("utf-8-sig"))
        require(isinstance(parsed, dict) and parsed.keys() == expected.keys()
                and all(parsed[key] is value for key, value in expected.items()),
                f"{mode}: authored config changed")
    receipt = verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)
    mods = run / "mods"
    require(ordinary_entry(mods.lstat(), directory=True), f"{mode}: wrong mods directory")
    archives = {}
    for entry in mods.iterdir():
        if entry.name == ".cache":
            require(ordinary_entry(entry.lstat(), directory=True), f"{mode}: invalid native cache")
        else:
            require(entry.name == "quark.mmc" and ordinary_entry(entry.lstat(), directory=False),
                    f"{mode}: unexpected retained package entry")
            with entry.open("rb") as stream:
                archives[entry.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    require(archives == {"quark.mmc": receipt}, f"{mode}: exact retained archive differs")
    return receipt


def verify_all(enabled_run: Path, disabled_run: Path, selective_run: Path) -> str:
    runs = {"ENABLED": enabled_run, "DISABLED": disabled_run, "SELECTIVE": selective_run}
    require(len({path.resolve() for path in runs.values()}) == 3,
            "three distinct fresh runs required")
    hashes = [verify_run(run, mode) for mode, run in runs.items()]
    require(len(set(hashes)) == 1, "Quark archive differs across the three arms")
    return hashes[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("enabled", "disabled", "selective"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        sha = verify_all(args.enabled, args.disabled, args.selective)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Post/furnace receipt refused: {error}\n")
    print(f"Three retained resource-admission receipts agree on Quark archive {sha}.")
    print("Require actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
