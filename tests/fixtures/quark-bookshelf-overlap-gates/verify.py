"""Verify retained bookshelf presence-policy receipts. Never launch or fetch a mod."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
from pathlib import Path

CASES = {
    "NO_OVERLAP": ("enabled.json", {"enabled": True}, False, True, True),
    "OVERLAP": ("enabled.json", {"enabled": True}, True, False, True),
    "OVERRIDE": ("override.json", {"enabled": True, "ignoreAntiOverlap": True, "changeNames": False},
                 True, True, True),
    "DISABLED": ("disabled-override.json", {"enabled": False, "ignoreAntiOverlap": True},
                 True, False, False),
}
VANILLA_VARIANTS = tuple(f"quark:{wood}_bookshelf" for wood in (
    "spruce", "birch", "jungle", "acacia", "dark_oak", "crimson", "warped", "mangrove", "bamboo", "cherry"))
WOODSET = "quark:azalea_bookshelf"
VANILLA_BOOKSHELF = "minecraft:bookshelf"
RECIPES = ("quark:building/crafting/bookshelves/oak_bookshelf",
           "quark:building/crafting/bookshelves/lectern_with_variant_bookshelves")
QUARK = "quark.mmc"
SENTINEL = "quark-bookshelf-overlap.mmc"
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] BS_([A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) (\S+\.mmc)$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
NORMAL_STOP = "[scenario] normal-stop exit-code=0"
REGISTRATION = re.compile(r"registered content block (quark:[a-z_]+_bookshelf) \(([0-9]+) states\)$")
UNKNOWN = re.compile(PREFIX + r"Unknown (recipe|item) '([a-z0-9_:/.+-]+)'$")
UNLOCKED = re.compile(PREFIX + r"Unlocked ([0-9]+) recipe\(s\) for (\S+)$")
GIVEN = re.compile(PREFIX + r"Gave ([0-9]+) .+ to (\S+)$")
FOUND = re.compile(PREFIX + r"Found ([1-9][0-9]*) matching item\(s\) on player (\S+)$")
NONE = re.compile(PREFIX + r"No items were found on player (\S+)$")
SAVED = re.compile(PREFIX + r"Saved the game$")
FORBIDDEN = re.compile(r"panicked|failed to register|carrier slots exhausted|\[bot\] error", re.IGNORECASE)
STORAGE_FAILURE = re.compile(
    r"Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
    r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task(?::| during shutdown)"
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def expected_markers(mode: str) -> tuple[str, ...]:
    return (f"{mode}_READY", "RECIPE_OAK", "RECIPE_LECTERN", "ITEMS_BEGIN", "ITEMS_END",
            "COLD_BEGIN", "COLD_RECIPE_OAK", "COLD_RECIPE_LECTERN", "COLD_ITEMS_BEGIN", "COLD_ITEMS_END")


def controls(mode: str) -> list[tuple[str, bool]]:
    _, _, _, variants, woodset = CASES[mode]
    return [(id, variants) for id in VANILLA_VARIANTS] + [(WOODSET, woodset), (VANILLA_BOOKSHELF, True)]


def expected_names(mode: str) -> set[str]:
    return {QUARK, SENTINEL} if CASES[mode][2] else {QUARK}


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


def verify(log: str, mode: str) -> dict[str, str]:
    require(mode in CASES, "unknown fixture case")
    _, _, _, variants, _ = CASES[mode]
    names = expected_names(mode)
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) or STORAGE_FAILURE.search(line) for line in lines),
            "server, native storage or bot failure")
    packages = []
    boots = []
    ready = []
    stops = []
    markers = []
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
    require(len(boots) == len(ready) == len(stops) == 2 and len(packages) == 2 * len(names),
            "expected two complete packaged-only boots/stops")
    require([boot for _, boot in boots] == ["1", "2"], "wrong boot order")
    require(tuple(name for _, name in markers) == expected_markers(mode),
            "missing or reordered bookshelf observations")
    pos = {name: i for i, name in markers}
    first_ready = f"{mode}_READY"
    require(boots[0][0] < ready[0] < pos[first_ready] < pos["ITEMS_END"] < stops[0]
            < boots[1][0] < ready[1] < pos["COLD_BEGIN"] < pos["COLD_ITEMS_END"] < stops[1],
            "incorrect first/cold observation chronology")
    require(any(SAVED.fullmatch(line) for line in lines[pos["ITEMS_END"] + 1:stops[0]]),
            "missing exact save receipt before normal stop")
    epochs = []
    expected_reg = sorted(id for id, available in controls(mode) if available and id != VANILLA_BOOKSHELF)
    for i, boundary in ((0, first_ready), (1, "COLD_BEGIN")):
        prev = -1 if i == 0 else stops[0]
        records = [(name, sha) for index, name, sha in packages if prev < index < boots[i][0]]
        require(len(records) == len(names) and {name for name, _ in records} == names,
                f"{mode} boot {i + 1}: wrong exact staged package selection")
        epochs.append(dict(records))
        # Only the selected exact vanilla variants plus the explicitly enabled
        # Quark woodset control. Other independent woodsets remain out of scope.
        targets = {*VANILLA_VARIANTS, WOODSET}
        observed_reg = []
        for line in lines[boots[i][0] + 1:pos[boundary]]:
            if (match := REGISTRATION.search(line)) and match.group(1) in targets:
                require(match.group(2) == "1", "wrong native bookshelf state count")
                observed_reg.append(match.group(1))
        require(sorted(observed_reg) == expected_reg, f"{mode} boot {i + 1}: wrong bookshelf registration")
    require(epochs[0] == epochs[1], "staged package hashes changed across boots")

    def received(begin: str, end: str, expected: list[tuple[str, str, str]]) -> None:
        actual = observations(lines[pos[begin] + 1:pos[end]])
        require(actual == expected, f"{mode} {begin}: unexpected named or ordered response(s)")

    for begin, lead in ((first_ready, ""), ("COLD_BEGIN", "COLD_")):
        for id, suffix in zip(RECIPES, ("OAK", "LECTERN")):
            mark = lead + "RECIPE_" + suffix
            expected = [("unlock", "1", "tester")] if variants else [("unknown", "recipe", id)]
            received(begin, mark, expected)
            begin = mark

    for cold, begin, end in ((False, "ITEMS_BEGIN", "ITEMS_END"),
                             (True, "COLD_ITEMS_BEGIN", "COLD_ITEMS_END")):
        expected = []
        for id, available in controls(mode):
            if available:
                if not cold:
                    expected.append(("give", "1", "tester"))
                expected.append(("count", "1", "tester"))
            else:
                expected.append(("unknown", "item", id))
        received(begin, end, expected)
    return epochs[1]


def ordinary_entry(metadata, *, directory: bool) -> bool:
    reparse = getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return not reparse and kind(metadata.st_mode)


def verify_run(run: Path, mode: str) -> dict[str, str]:
    require(mode in CASES, "unknown fixture case")
    filename, config, *_ = CASES[mode]
    for destination, fixture, expected in (
        ("variant-bookshelves.json", filename, config),
        ("azalea-wood.json", "enabled.json", {"enabled": True}),
    ):
        authored = Path(__file__).with_name(fixture).read_bytes()
        require((run / "config/quark" / destination).read_bytes() == authored,
                f"{mode}: wrong retained exact {destination} bytes")
        parsed = json.loads(authored.decode("utf-8-sig"))
        require(isinstance(parsed, dict) and parsed.keys() == expected.keys()
                and all(parsed[key] is value for key, value in expected.items()),
                f"{mode}: authored config changed")
    receipts = verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)
    mods = run / "mods"
    require(ordinary_entry(mods.lstat(), directory=True), f"{mode}: wrong retained mods directory")
    archives = {}
    for entry in mods.iterdir():
        if entry.name == ".cache":
            require(ordinary_entry(entry.lstat(), directory=True), f"{mode}: invalid retained native cache")
        else:
            require(entry.name in receipts and ordinary_entry(entry.lstat(), directory=False),
                    f"{mode}: unexpected retained package entry")
            with entry.open("rb") as stream:
                archives[entry.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    require(archives == receipts, f"{mode}: retained package bytes differ from the two actual boots")
    return archives


def verify_all(no_overlap: Path, overlap: Path, override: Path, disabled: Path, sentinel_sha: str) -> str:
    require(bool(re.fullmatch(r"[0-9a-fA-F]{64}", sentinel_sha)),
            "require independently recorded synthetic sentinel SHA-256")
    runs = {"NO_OVERLAP": no_overlap, "OVERLAP": overlap, "OVERRIDE": override, "DISABLED": disabled}
    require(len({path.resolve() for path in runs.values()}) == 4,
            "each configuration requires its own distinct fresh run")
    receipts = {mode: verify_run(run, mode) for mode, run in runs.items()}
    require(len({receipt[QUARK] for receipt in receipts.values()}) == 1,
            "all four runs must use the same exact Quark package")
    require(all(receipts[mode].get(SENTINEL) == sentinel_sha.lower()
                for mode in ("OVERLAP", "OVERRIDE", "DISABLED")),
            "three sentinel arms must match the independent synthetic package receipt")
    return receipts["NO_OVERLAP"][QUARK]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("no_overlap", "overlap", "override", "disabled"):
        parser.add_argument(argument, type=Path)
    parser.add_argument("--sentinel-sha256", required=True)
    args = parser.parse_args()
    try:
        sha = verify_all(args.no_overlap, args.overlap, args.override, args.disabled, args.sentinel_sha256)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Bookshelf overlap receipt refused: {error}\n")
    print(f"All four fresh receipts use exact Quark package {sha}.")
    print("The three presence arms match the separately built synthetic package, not a real external mod.")
    print("Require actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
