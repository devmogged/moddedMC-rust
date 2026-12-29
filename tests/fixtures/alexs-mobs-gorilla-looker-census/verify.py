"""Verify future same-world Gorilla looker census receipts; never launch a game."""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import math
from pathlib import Path
import re

CASES = ("BASELINE", "CROWD", "NEGATIVE")
ACTOR_POS = (1028.5, 105.0, 1028.5)
ACTOR_EYE = 1.95 * 0.85
PLAYER_EYE = 1.62
PLAYERS = {
    "NEAR": ((1028.5, 105.0, 1036.5), 180.0, 0.0, 0),
    "FAR": ((1040.5, 105.0, 1028.5), 90.0, 0.0, 0),
    "SPECTATOR": ((1028.5, 105.0, 1024.5), 0.0, 0.0, 3),
    "LOOKAWAY": ((1023.5, 105.0, 1028.5), 90.0, 0.0, 0),
}
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (GM_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) alexs-mobs\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=([12])$")
CLOCK = re.compile(PREFIX + r"Completed overworld game time (70[1-6]): (\d+) tick\(s\)$")
DATA = re.compile(r".*following entity data: (.+)$")
COUNT = re.compile(PREFIX + r"Test passed(?:\. Count: ([1-9][0-9]*))?$")
FORBIDDEN = re.compile(r"panicked|trapped|failed to register|\[bot\] error", re.I)
NUMBER = r"-?\d+(?:\.\d+)?(?:[Ee][+-]?\d+)?"


class InvalidFixture(ValueError):
    """The actual geometry/census/scan/identity evidence is insufficient."""


class SelectionMismatch(ValueError):
    """A valid observed scan chose a different candidate than expected."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise InvalidFixture(message)


def parse_bytes(value: str, length: int) -> bytes:
    match = re.fullmatch(r"\[B; (-?\d+b(?:, -?\d+b)*)\]", value)
    require(match is not None, "missing exact unfolded signed byte array")
    parts = [int(item[:-1]) for item in match.group(1).split(", ")]
    require(len(parts) == length and all(-128 <= item <= 127 for item in parts),
            "wrong byte-array length or signed bounds")
    return bytes(item & 255 for item in parts)


def parse_uuid(value: str) -> bytes:
    match = re.fullmatch(r"\[I; (-?\d+(?:, -?\d+){3})\]", value)
    require(match is not None, "missing exact UUID IntArray")
    parts = [int(item) for item in match.group(1).split(", ")]
    require(all(-(1 << 31) <= item < (1 << 31) for item in parts), "invalid UUID IntArray bounds")
    return b"".join(item.to_bytes(4, "big", signed=True) for item in parts)


def parse_vector(value: str, length: int, suffix: str) -> tuple[float, ...]:
    atom = NUMBER + suffix
    require(re.fullmatch(r"\[" + atom + (r", " + atom) * (length - 1) + r"\]", value) is not None,
            "missing exact typed finite vector")
    result = tuple(float(item[:-1]) for item in value[1:-1].split(", "))
    require(all(math.isfinite(item) for item in result), "nonfinite geometry")
    return result


def near_vector(a: tuple[float, ...], b: tuple[float, ...]) -> bool:
    return len(a) == len(b) and all(math.isclose(x, y, rel_tol=0.0, abs_tol=1e-6)
                                     for x, y in zip(a, b))


@dataclass(frozen=True)
class Player:
    uuid: bytes
    pos: tuple[float, ...]
    yaw: float
    pitch: float
    mode: int


def player_witness(name: str, values: list[str], case: str) -> Player:
    require(len(values) == 4, f"{name}: missing/repeated player geometry or identity")
    identity, pos, rotation, mode = values
    expected_pos, yaw, pitch, expected_mode = PLAYERS[name]
    if case == "NEGATIVE":
        yaw = {"NEAR": 0.0, "FAR": -90.0}.get(name, yaw)
    actual_pos = parse_vector(pos, 3, "d")
    actual_yaw, actual_pitch = parse_vector(rotation, 2, "f")
    require(mode == str(expected_mode), f"{name}: wrong live game mode")
    require(near_vector(actual_pos, expected_pos) and
            math.isclose(math.remainder(actual_yaw - yaw, 360.0), 0.0, abs_tol=1e-6) and
            math.isclose(actual_pitch, pitch, abs_tol=1e-6), f"{name}: wrong live position/rotation")
    return Player(parse_uuid(identity), actual_pos, actual_yaw % 360.0, actual_pitch, expected_mode)


def distance_sq(a: tuple[float, ...], b: tuple[float, ...]) -> float:
    return sum((x - y) ** 2 for x, y in zip(a, b))


def looking_at_actor(player: Player, pos: tuple[float, ...]) -> bool:
    yaw, pitch = math.radians(player.yaw), math.radians(player.pitch)
    forward = (-math.sin(yaw) * math.cos(pitch), -math.sin(pitch),
               math.cos(yaw) * math.cos(pitch))
    source = (player.pos[0], player.pos[1] + PLAYER_EYE, player.pos[2])
    target = (pos[0], pos[1] + ACTOR_EYE, pos[2])
    length = math.sqrt(distance_sq(source, target))
    return length > 0 and sum(f * (b - a) / length
                             for f, a, b in zip(forward, source, target)) > 1 - 0.025 / length


@dataclass(frozen=True)
class Census:
    package: str
    actor: bytes
    players: dict[str, Player]
    expected: bytes | None
    chosen: bytes | None


def verify_fixture(log: str, case: str) -> Census:
    require(case in CASES, "unknown fixture case")
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    packages, boots, ready, markers = [], [], [], []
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
    names = [name for _, name in markers]
    for prefix in ("GM_CHOICE", "GM_COLD_CHOICE"):
        require(sum(name in (prefix + "_PRESENT", prefix + "_ABSENT") for name in names) == 1,
                f"{prefix}: absent or contradictory presence receipt")
    normalized = [name.replace("_PRESENT", "_OBSERVED").replace("_ABSENT", "_OBSERVED") for name in names]
    expected = [f"GM_{case}_READY", "GM_WARM_BEGIN", "GM_WARM_END",
                "GM_CROWD_PRE_BEGIN", "GM_CROWD_PRE_END", "GM_ACTOR_BEGIN", "GM_ACTOR_END"]
    expected += [f"GM_PRE_{name}_{edge}" for name in PLAYERS for edge in ("BEGIN", "END")]
    expected += ["GM_RAYS_CLEAR", "GM_SCAN_ACTOR_BEGIN", "GM_SCAN_ACTOR_END", "GM_SCAN_BEGIN", "GM_SCAN_END",
                 "GM_CHOICE_BEGIN", "GM_CHOICE_OBSERVED", "GM_CHOICE_END"]
    expected += [f"GM_POST_{name}_{edge}" for name in PLAYERS for edge in ("BEGIN", "END")]
    expected += ["GM_CROWD_POST_BEGIN", "GM_CROWD_POST_END", "GM_COLD_BEGIN",
                 "GM_COLD_CHOICE_BEGIN", "GM_COLD_CHOICE_OBSERVED", "GM_COLD_CHOICE_END", "GM_COLD_END"]
    require(normalized == expected, "missing, extra or reordered fixture/observation marker")
    positions = {name: i for i, name in markers}
    first, last = positions[f"GM_{case}_READY"], positions["GM_CROWD_POST_END"]
    require(packages[0][0] < boots[0][0] < ready[0] < first < last <
            packages[1][0] < boots[1][0] < ready[1] < positions["GM_COLD_BEGIN"],
            "observations not separated by two actual normal package boots")
    require(any("Saved the game" in line for line in lines[last + 1:packages[1][0]]),
            "missing save receipt before cold boot")

    def window(begin: str, end: str) -> list[str]:
        return lines[positions[begin] + 1:positions[end]]

    def raw(begin: str, end: str) -> list[str]:
        return [m.group(1) for line in window(begin, end) if (m := DATA.fullmatch(line))]

    def times(begin: str, end: str, nonces: list[int]) -> list[int]:
        observed = [(int(m.group(1)), int(m.group(2)))
                    for line in window(begin, end) if (m := CLOCK.fullmatch(line))]
        require([nonce for nonce, _ in observed] == nonces, "missing/reordered completed-clock proof")
        return [clock for _, clock in observed]

    warm = times("GM_WARM_BEGIN", "GM_WARM_END", [701, 702])
    scan = times("GM_SCAN_BEGIN", "GM_SCAN_END", [703, 704])
    cold = times("GM_COLD_BEGIN", "GM_COLD_END", [705, 706])
    require(warm[1] - warm[0] == 2 and scan[0] == warm[1] and scan[1] - scan[0] == 2
            and cold[0] == cold[1], "warm/scan or cold completed tick fences failed")

    for stage in ("PRE", "POST"):
        counts = [m.group(1) for line in window(f"GM_CROWD_{stage}_BEGIN", f"GM_CROWD_{stage}_END")
                  if (m := COUNT.fullmatch(line))]
        require(counts == (["257", "257", "258", "4"] if case == "CROWD" else [None, "1", "4"]),
                "crowd absent, contaminated, moved beyond envelope or not exact live count")

    values = raw("GM_ACTOR_BEGIN", "GM_ACTOR_END")
    require(len(values) == 6, "missing/repeated actor identity, position or adult/geometry/NoAI evidence")
    actor, pos, age, no_ai, silverback, geometry = values
    identity = parse_uuid(actor)
    pos = parse_vector(pos, 3, "d")
    require(near_vector(pos, ACTOR_POS) and age == "0" and no_ai == silverback == "1b"
            and parse_bytes(geometry, 1) == b"\x01", "wrong warm actor/adult/silverback/geometry preflight")

    scan_actor = raw("GM_SCAN_ACTOR_BEGIN", "GM_SCAN_ACTOR_END")
    require(len(scan_actor) == 3 and near_vector(parse_vector(scan_actor[0], 3, "d"), pos)
            and parse_bytes(scan_actor[1], 1) == b"\x01" and scan_actor[2] == "1b",
            "actor position/geometry changed when enabling AI")

    observed_players = {}
    for name in PLAYERS:
        before = player_witness(name, raw(f"GM_PRE_{name}_BEGIN", f"GM_PRE_{name}_END"), case)
        after = player_witness(name, raw(f"GM_POST_{name}_BEGIN", f"GM_POST_{name}_END"), case)
        require(before == after, f"{name}: player identity/position/look/mode changed in scan")
        observed_players[name] = before
    require(len({player.uuid for player in observed_players.values()} | {identity}) == 5,
            "actor/player identities were not distinct")

    # Cardinal air cells and actual mode/look snapshots are separately required by
    # the scenario. This computes only the known source dot/nearest predicates.
    watchers = [name for name, player in observed_players.items()
                if looking_at_actor(player, pos)]
    require(set(watchers) == ({"SPECTATOR"} if case == "NEGATIVE"
                             else {"NEAR", "FAR", "SPECTATOR"}),
            "actual player snapshots do not distinguish look/negative controls")
    eligible = [observed_players[name] for name in watchers if observed_players[name].mode != 3]
    chosen_expected = min(eligible, key=lambda p: distance_sq(p.pos, pos)).uuid if eligible else None
    require(chosen_expected == (None if case == "NEGATIVE" else observed_players["NEAR"].uuid),
            "actual nearest/no-spectator controls did not isolate an eligible player")

    values = raw("GM_SCAN_BEGIN", "GM_SCAN_END")
    require(len(values) == 1, "missing/repeated raw scan-delay witness (fixture invalid)")
    delay = parse_bytes(values[0], 8)
    require(100 <= int.from_bytes(delay, "little", signed=True) < 300,
            "positive CAN_START census delay absent/incorrect (fixture invalid, not selection failure)")

    def selection(prefix: str) -> bytes | None:
        values = raw(prefix + "_BEGIN", prefix + "_END")
        if prefix + "_PRESENT" in positions:
            require(len(values) == 1, f"{prefix}: missing/repeated persisted selection array")
            require(positions[prefix + "_BEGIN"] < positions[prefix + "_PRESENT"] <
                    positions[prefix + "_END"], "selection presence marker misplaced")
            return parse_bytes(values[0], 16)
        require(prefix + "_ABSENT" in positions and not values, f"{prefix}: contradictory absent selection")
        return None

    chosen = selection("GM_CHOICE")
    cold_data = raw("GM_COLD_BEGIN", "GM_COLD_CHOICE_BEGIN")
    require(len(cold_data) == 4 and parse_uuid(cold_data[0]) == identity and
            parse_uuid(cold_data[1]) == observed_players["NEAR"].uuid and
            parse_bytes(cold_data[2], 8) == delay and parse_bytes(cold_data[3], 1) == b"\x01",
            "cold actor/near identity, delay or geometry receipt changed")
    require(selection("GM_COLD_CHOICE") == chosen, "saved selection changed on frozen cold observation")
    return Census(packages[1][1], identity, observed_players, chosen_expected, chosen)


def verify_all(baseline: Path, crowd: Path, negative: Path, legacy_crowd: bool = False) -> str:
    runs = dict(zip(CASES, (baseline, crowd, negative)))
    require(len({path.resolve() for path in runs.values()}) == 3, "each case requires a distinct isolated run")
    results = {case: verify_fixture((path / "scenario.log").read_text(encoding="utf-8-sig"), case)
               for case, path in runs.items()}
    require(len({item.package for item in results.values()}) == 1,
            "all three arms must use the same matched package")
    require(all(item.players[name].uuid == results["BASELINE"].players[name].uuid
                for item in results.values() for name in PLAYERS), "player identities changed between fresh arms")
    for case, evidence in results.items():
        expected = None if legacy_crowd and case == "CROWD" else evidence.expected
        if evidence.chosen != expected:
            raise SelectionMismatch(f"{case}: observed valid scan selected different or absent UUID")
    return results["BASELINE"].package


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("crowd", type=Path)
    parser.add_argument("negative", type=Path)
    parser.add_argument("--legacy-crowd", action="store_true",
                        help="explicit old matched parent expectation: valid crowded scan has no selected UUID")
    args = parser.parse_args()
    try:
        sha = verify_all(args.baseline, args.crowd, args.negative, args.legacy_crowd)
    except SelectionMismatch as error:
        parser.exit(2, f"Gorilla census selection mismatch: {error}\n")
    except (OSError, InvalidFixture) as error:
        parser.exit(1, f"Gorilla census fixture invalid/incomplete: {error}\n")
    print(f"Three separate validated census receipts use package {sha}")
    print("Require actual independent scenario PASS results, normal exits, exact matched artifacts and separate A/B runs.")


if __name__ == "__main__":
    main()
