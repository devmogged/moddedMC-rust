"""Check retained, isolated Quark rune-duplication receipts; never launch a game."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import stat
from pathlib import Path

CASES = {"DEFAULT": (True, True), "NO_CORUNDUM": (True, False), "RUNES_OFF": (False, True)}
TEMPLATE = "quark:smithing_template_rune"
RECIPES = ("quark:tools/crafting/rune_duplication",
           "quark:tools/crafting/rune_duplication_no_corundum")
ADVANCES = ("quark:recipes/tools/tools/crafting/rune_duplication",
            "quark:recipes/tools/tools/crafting/rune_duplication_no_corundum")
ROUTES = ("NORMAL", "ALTERNATE")
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] RD_([A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
NORMAL_STOP = "[scenario] normal-stop exit-code=0"
UNKNOWN = re.compile(PREFIX + r"Unknown (recipe|advancement|item) '([a-z0-9_:/.+-]+)'$")
UNLOCKED = re.compile(PREFIX + r"Unlocked ([0-9]+) recipe\(s\) for (\S+)$")
FOUND = re.compile(PREFIX + r"Found ([1-9][0-9]*) matching item\(s\) on player (\S+)$")
NONE = re.compile(PREFIX + r"No items were found on player (\S+)$")
SAVED = re.compile(PREFIX + r"Saved the game$")
REGISTRATION = re.compile(r"(?:^|\s)registered content item " + re.escape(TEMPLATE) + r"$")
# Quark legitimately registers trapped wooden chests. Suppress only this one
# word occurrence on the exact healthy INFO line; all other trap text is fatal.
FORBIDDEN = re.compile(
    r"panicked|(?<!INFO moddedmc: registered content block quark:)trapped"
    r"|trapped(?!_[a-z0-9_]+_chest \(24 states\)$)|failed to register|\[bot\] error",
    re.IGNORECASE,
)
STORAGE_FAILURE = re.compile(
    r"Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
    r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task during shutdown"
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def admission_markers(lead: str) -> tuple[str, ...]:
    return tuple(lead + route + kind for route in ROUTES
                 for kind in ("_RECIPE", "_ADV")) + (lead + "ITEM",)


def expected_markers(mode: str) -> tuple[str, ...]:
    return (f"{mode}_READY", *admission_markers(""), "REFUSE_BEGIN", "REFUSE_END",
            *(("PAID_BEGIN", "PAID_END") if CASES[mode][0] else ()),
            "COLD_BEGIN", *admission_markers("COLD_"), "COLD_END")


def observations(lines: list[str]) -> list[tuple[str, str, str]]:
    result = []
    for line in lines:
        if match := UNKNOWN.fullmatch(line):
            result.append(("unknown", match.group(1), match.group(2)))
        elif match := UNLOCKED.fullmatch(line):
            result.append(("unlock", match.group(1), match.group(2)))
        elif match := FOUND.fullmatch(line):
            result.append(("count", match.group(1), match.group(2)))
        elif match := NONE.fullmatch(line):
            result.append(("count", "0", match.group(1)))
    return result


def verify(log: str, mode: str) -> str:
    require(mode in CASES, "unknown fixture case")
    runes, corundum = CASES[mode]
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) or STORAGE_FAILURE.search(line) for line in lines),
            "server, bot or native storage failure")
    packages = []
    boots = []
    ready = []
    stops = []
    markers = []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if line.startswith("[scenario] normal-stop exit-code="):
            require(line == NORMAL_STOP, "nonzero or malformed normal stop")
            stops.append(i)
        if match := MARKER.fullmatch(line):
            # A read-only await-cmd retry can repeat the same contiguous marker.
            if not markers or markers[-1][1] != match.group(1):
                markers.append((i, match.group(1)))
    require(len(packages) == len(boots) == len(ready) == len(stops) == 2,
            "expected two packaged-only boots and two successful normal stops")
    require([boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
            "boot order or staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == expected_markers(mode),
            "missing, mixed or reordered rune-duplication observations")
    pos = {name: i for i, name in markers}
    first_ready = f"{mode}_READY"
    last = "PAID_END" if runes else "REFUSE_END"
    require(packages[0][0] < boots[0][0] < ready[0] < pos[first_ready]
            < pos[last] < stops[0] < packages[1][0] < boots[1][0] < ready[1]
            < pos["COLD_BEGIN"] < pos["COLD_END"] < stops[1],
            "observations not separated by successful normal package boots")
    require(any(SAVED.fullmatch(line) for line in lines[pos[last] + 1:stops[0]]),
            "missing exact save acknowledgment before first normal stop")

    def received(begin: str, end: str, expected: list[tuple[str, str, str]]) -> None:
        actual = observations(lines[pos[begin] + 1:pos[end]])
        require(actual == expected, f"{mode} {begin}: wrong ordered response(s)")

    for boot, boundary in ((0, first_ready), (1, "COLD_BEGIN")):
        registrations = sum(bool(REGISTRATION.search(line))
                            for line in lines[boots[boot][0] + 1:pos[boundary]])
        require(registrations == int(runes), f"{mode} boot {boot + 1}: wrong rune registration")

    def admissions(begin: str, lead: str) -> None:
        for index, route in enumerate(ROUTES):
            enabled = runes and (corundum if index == 0 else not corundum)
            recipe, advancement = lead + route + "_RECIPE", lead + route + "_ADV"
            received(begin, recipe, [("unlock", "1", "tester")] if enabled
                     else [("unknown", "recipe", RECIPES[index])])
            received(recipe, advancement, [] if enabled
                     else [("unknown", "advancement", ADVANCES[index])])
            begin = advancement
        received(begin, lead + "ITEM", [] if runes else [("unknown", "item", TEMPLATE)])

    def counts(begin: str, end: str, expected: tuple[int, ...]) -> None:
        received(begin, end, [("count", str(n), "tester") for n in expected])

    admissions(first_ready, "")
    admissions("COLD_BEGIN", "COLD_")
    counts("REFUSE_BEGIN", "REFUSE_END", (7, 1, 1))
    if runes:
        counts("PAID_BEGIN", "PAID_END", (0, 0, 2))
    counts("COLD_ITEM", "COLD_END", (0, 0, 2) if runes else (7, 1, 1))
    return packages[1][1]


def ordinary_entry(metadata, *, directory: bool) -> bool:
    # lstat describes the entry itself, not a symlink's target. On Windows
    # also reject reparse entries (including junctions), like the PS runner.
    reparse = getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    return not reparse and kind(metadata.st_mode)


def verify_run(run: Path, mode: str) -> str:
    require(mode in CASES, "unknown fixture case")
    for filename, enabled in zip(("color-runes.json", "corundum.json"), CASES[mode]):
        expected = Path(__file__).with_name("enabled.json" if enabled else "disabled.json").read_bytes()
        require((run / "config/quark" / filename).read_bytes() == expected,
                f"{mode}: wrong retained exact {filename} bytes")
        parsed = json.loads(expected.decode("utf-8-sig"))
        require(isinstance(parsed, dict) and parsed.keys() == {"enabled"}
                and parsed["enabled"] is enabled, f"{mode}: authored config changed")
    sha = verify((run / "scenario.log").read_text(encoding="utf-8-sig"), mode)
    mods = run / "mods"
    require(ordinary_entry(mods.lstat(), directory=True), f"{mode}: missing retained mod directory")
    archives = []
    for entry in mods.iterdir():
        if entry.name == ".cache":
            # Both boots have finished. The host's native extraction/key-cache
            # directory is explicitly permitted by PackagedAssetsOnly.
            require(ordinary_entry(entry.lstat(), directory=True),
                    f"{mode}: invalid retained native cache directory")
        else:
            archives.append(entry)
    require(len(archives) == 1 and archives[0].name == "quark.mmc"
            and ordinary_entry(archives[0].lstat(), directory=False),
            f"{mode}: wrong retained package selection")
    with archives[0].open("rb") as stream:
        retained_sha = hashlib.file_digest(stream, "sha256").hexdigest()
    require(retained_sha == sha, f"{mode}: retained package SHA-256 differs from both boots")
    return sha


def verify_all(default: Path, no_corundum: Path, runes_off: Path) -> str:
    runs = {"DEFAULT": default, "NO_CORUNDUM": no_corundum, "RUNES_OFF": runes_off}
    require(len({path.resolve() for path in runs.values()}) == 3,
            "each config requires its own distinct isolated run")
    packages = [verify_run(run, mode) for mode, run in runs.items()]
    require(len(set(packages)) == 1, "three independent runs must use the same matched package")
    return packages[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("default", type=Path)
    parser.add_argument("no_corundum", type=Path)
    parser.add_argument("runes_off", type=Path)
    args = parser.parse_args()
    try:
        sha = verify_all(args.default, args.no_corundum, args.runes_off)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Rune duplication receipt refused: {error}\n")
    print(f"All three separate case receipts use package {sha}")
    print("Require three actual independent scenario PASS results, normal exits and matched artifacts.")


if __name__ == "__main__":
    main()
