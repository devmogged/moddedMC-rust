"""Validate ordered raw signed Toretoise state receipts; never launch the game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

CONFIG = {
    "enabled": True,
    "regrowChance": 1,
    "cooldownTicks": -7,
    "foods": ["minecraft:glow_berries", "minecraft:carrot"],
}
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (ST_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
DATA = re.compile(PREFIX + r"(.+?) has the following entity data: (.+)$")
FENCE = re.compile(
    PREFIX + r"Completed overworld game time (431|432): (0|[1-9][0-9]*) tick\(s\)$"
)
UUID = re.compile(r"\[I; (-?[0-9]+(?:, -?[0-9]+){3})\]")
BYTE_ARRAY = re.compile(r"\[B; (-?[0-9]+b(?:, -?[0-9]+b)+)\]")
ORE_NAMES = ("coal", "iron", "redstone", "lapis", "copper")
STAGES = (
    "SPAWN", "HARVEST_ONE", "TAMED", "REGROWN", "COLD",
    "HARVEST_TWO", "REFUSED_REGROWTH", "AFTER_TICKS",
)
MARKERS = tuple(
    f"ST_{stage}_{boundary}"
    for stage in STAGES
    for boundary in ("BEGIN", "END")
)
STOP_PREFIX = "[scenario] normal-stop exit-code="
NORMAL_STOP = STOP_PREFIX + "0"
NATIVE_STOP_FAILURES = (
    "Failed to save",
    "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:",
    "Failed flushing due regions:", "Failed syncing idle regions:",
    "Failed writing Chunk to disk ", "Failed writing region file:",
)
FORBIDDEN = re.compile(
    r"panicked|^(?!(?-i:[0-9]{2}:[0-9]{2}:[0-9]{2}  INFO moddedmc: registered content block quark:trapped_[a-z0-9_]+_chest \(24 states\))$).*trapped|failed to register|\[bot\] error", re.IGNORECASE
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    output: dict[str, object] = {}
    for key, value in pairs:
        require(key not in output, "duplicate state JSON key")
        output[key] = value
    return output


def parse_uuid(value: str) -> tuple[int, ...]:
    match = UUID.fullmatch(value)
    require(match is not None, "expected complete UUID IntArray")
    assert match is not None
    parts = tuple(int(part) for part in match.group(1).split(", "))
    require(all(-2**31 <= part < 2**31 for part in parts), "UUID part out of range")
    return parts


def parse_state(value: str) -> dict[str, object]:
    match = BYTE_ARRAY.fullmatch(value)
    require(match is not None, "expected complete, unfolded state ByteArray")
    assert match is not None
    signed = [int(part[:-1]) for part in match.group(1).split(", ")]
    require(0 < len(signed) <= 128 and all(-128 <= part <= 127 for part in signed),
            "state ByteArray size or signed byte out of range")
    decoded = bytes(part & 255 for part in signed).decode("ascii")
    state = json.loads(decoded, object_pairs_hook=unique_object)
    require(isinstance(state, dict) and set(state) == {
        "tamed", "oreType", "eatCooldown", "angeryTicks",
    }, "wrong saved state schema")
    require(type(state["tamed"]) is bool and type(state["oreType"]) is int
            and type(state["eatCooldown"]) is int and type(state["angeryTicks"]) is int,
            "wrong saved state field types")
    require(0 <= state["oreType"] <= len(ORE_NAMES)
            and -2**31 <= state["eatCooldown"] < 2**31
            and 0 <= state["angeryTicks"] <= 255, "saved state field out of range")
    return state


def snapshot(lines: list[str], start: int, end: int, stage: str):
    reads = [
        (match.group(1), match.group(2))
        for line in lines[start + 1:end]
        if (match := DATA.fullmatch(line))
    ]
    harvested = stage in ("HARVEST_ONE", "HARVEST_TWO")
    require(len(reads) == (4 if harvested else 2),
            f"{stage}: missing or duplicate raw data replies")
    require(reads[0][0] == reads[1][0], f"{stage}: mismatched state/UUID source")
    identity = parse_uuid(reads[0][1])
    state = parse_state(reads[1][1])
    drop = None
    if harvested:
        require(reads[2][0] == reads[3][0], f"{stage}: mismatched item data source")
        item = re.fullmatch(r'"minecraft:deepslate_(coal|iron|redstone|lapis|copper)_ore"',
                            reads[2][1])
        require(item is not None and bool(re.fullmatch(r"[1-9][0-9]*", reads[3][1])),
                f"{stage}: missing harvested ore identity or positive exact count")
        assert item is not None
        drop = (item.group(1), int(reads[3][1]))
    return identity, state, drop


def verify(log: str) -> dict[str, object]:
    raw = log.lstrip("\ufeff").splitlines()
    require(not any(FORBIDDEN.search(line) for line in raw), "server or bot failure")
    require(not any(message in line for line in raw for message in NATIVE_STOP_FAILURES),
            "native storage failure")
    stops = [(i, line) for i, line in enumerate(raw) if line.lstrip().startswith(STOP_PREFIX)]
    require([line for _, line in stops] == [NORMAL_STOP, NORMAL_STOP],
            "expected two exact normal native stops")
    first_stop, last_stop = (i for i, _ in stops)
    lines = [line.strip() for line in raw]
    packages: list[tuple[int, str]] = []
    boots: list[tuple[int, str]] = []
    ready: list[int] = []
    markers: list[tuple[int, str]] = []
    fences: dict[str, list[tuple[int, int]]] = {"431": [], "432": []}
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if match := BOOT.fullmatch(line):
            boots.append((i, match.group(1)))
        if "Started server; took" in line:
            ready.append(i)
        if match := FENCE.fullmatch(line):
            fences[match.group(1)].append((i, int(match.group(2))))
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == 2, "expected two matched packaged-only boots")
    require([boot for _, boot in boots] == ["1", "2"] and packages[0][1] == packages[1][1],
            "boot order or staged package SHA-256 changed")
    require(tuple(name for _, name in markers) == MARKERS, "missing or reordered paid/state controls")
    positions = {name: i for i, name in markers}
    require(
        packages[0][0] < boots[0][0] < ready[0] < positions["ST_SPAWN_BEGIN"]
        < positions["ST_REGROWN_END"] < first_stop < packages[1][0] < boots[1][0] < ready[1]
        < positions["ST_COLD_BEGIN"] < positions["ST_AFTER_TICKS_END"] < last_stop,
        "state observations were not separated by two actual package boots",
    )
    require(any("Saved the game" in line for line in
                lines[positions["ST_REGROWN_END"] + 1:first_stop]),
            "missing save receipt before cold boot")

    fence_values = {}
    lower = positions["ST_REFUSED_REGROWTH_END"]
    for nonce in ("431", "432"):
        reads = fences[nonce]
        upper = positions["ST_AFTER_TICKS_BEGIN"]
        require(bool(reads) and all(lower < i < upper for i, _ in reads)
                and len({value for _, value in reads}) == 1,
                f"missing, out-of-order, or ambiguous completed fence {nonce}")
        fence_values[nonce] = reads[0][1]
        lower = reads[-1][0]
    require(fence_values["432"] - fence_values["431"] == 120,
            "expected exactly 120 completed overworld ticks between fences")

    observations = {
        stage: snapshot(lines, positions[f"ST_{stage}_BEGIN"],
                        positions[f"ST_{stage}_END"], stage)
        for stage in STAGES
    }
    identity = observations["SPAWN"][0]
    require(all(record[0] == identity for record in observations.values()),
            "the same saved entity UUID did not survive all observations")

    # Each tuple describes observations, not a synthetic replay of native State::feed.
    states = {stage: record[1] for stage, record in observations.items()}
    def check(stage: str, tamed: bool, ore: int | None, cooldown: int) -> None:
        state = states[stage]
        require(state["tamed"] is tamed and state["eatCooldown"] == cooldown
                and (state["oreType"] == ore if ore is not None else state["oreType"] > 0),
                f"{stage}: unexpected tame, ore, or signed cooldown state")

    check("SPAWN", False, None, 0)
    check("HARVEST_ONE", False, 0, 0)
    check("TAMED", True, 0, 0)
    check("REGROWN", True, None, -7)
    check("COLD", True, states["REGROWN"]["oreType"], -7)
    check("HARVEST_TWO", True, 0, -7)
    check("REFUSED_REGROWTH", True, 0, -7)
    check("AFTER_TICKS", True, 0, -7)
    drops = {}
    for harvest, earlier in (("HARVEST_ONE", "SPAWN"), ("HARVEST_TWO", "COLD")):
        drop = observations[harvest][2]
        expected = ORE_NAMES[states[earlier]["oreType"] - 1]
        require(drop is not None and drop[0] == expected,
                f"{harvest}: emitted ore did not match the earlier owned shell")
        drops[harvest] = drop
    return {"uuid": identity, "cooldownTicks": -7, "oreType": states["AFTER_TICKS"]["oreType"],
            "observedDrops": drops, "completedTicks": 120}


def verify_run(run: Path) -> dict[str, object]:
    expected = Path(__file__).with_name("config.json").read_bytes()
    actual = (run / "config/quark/toretoises.json").read_bytes()
    require(actual == expected, "wrong retained signed cooldown configuration bytes")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == CONFIG.keys()
            and all(type(parsed[key]) is type(value) and parsed[key] == value
                    for key, value in CONFIG.items()), "authored fixture configuration changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        values = verify_run(args.run)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Signed cooldown receipt refused: {error}\n")
    print(f"Observed exact signed cooldown state sequence: {values}")
    print("Require actual separate scenario PASS, normal exits and matched host/package evidence.")


if __name__ == "__main__":
    main()
