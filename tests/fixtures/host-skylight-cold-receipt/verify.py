"""Read authored native skylight diagnostics; no game launch or stock verdict."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re

ARMS = ("CORNERS", "HALO")
CENTER = (1050, 301, 1030)
EDGES = ((1042, 301, 1030), (1058, 301, 1030), (1050, 302, 1030), (1050, 303, 1030))
WITNESSES = ((1008, 302, 992), (1008, 302, 1056), (1088, 302, 992), (1088, 302, 1056))
PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:(?P<unsigned>\[Not Secure\])\s+)?\[Server\] (?P<name>SLD_[A-Z0-9_]+)$")
DETAIL = re.compile(r"SLD_C[12]_(?:PRE|POST)_(?:FULL|W[1-4]_(?:LOADED|UNLOADED))$")
SAMPLE = re.compile(r".*abi light sample (-?\d+) (-?\d+) (-?\d+) sky=Some\((\d+)\) raw=Some\((\d+)\)$")
READY = re.compile(PREFIX + r"Started server; took(?:\s|$)")
STOP = re.compile(r"\[scenario\] normal-stop exit-code=(-?\d+)$")
FORBIDDEN = re.compile(r"panicked|trapped|\[bot\] error:|failed to register|Server did not stop within", re.I)
# Current engine shutdown may log these failures without a nonzero wrapper exit.
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:",
    "Failed flushing due regions:", "Failed syncing idle regions:",
    "Failed writing Chunk to disk ", "Failed writing region file:",
)
FILL = "Successfully filled 289 block(s)"


class InvalidFixture(ValueError):
    """Incomplete, contradictory or non-matching diagnostic transcript."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise InvalidFixture(message)


def boundaries(arm: str) -> list[str]:
    result = [f"SLD_{arm}_READY"]
    for cycle in (1, 2):
        result += [f"SLD_OPEN{cycle}_BEGIN", f"SLD_OPEN{cycle}_END"]
        for phase in ("PRE", "CENTER", "POST", "EDGES"):
            result += [f"SLD_C{cycle}_{phase}_BEGIN", f"SLD_C{cycle}_{phase}_END"]
    return result + ["SLD_DONE"]


def marker_receipts(lines: list[str]) -> list[tuple[int, str, int]]:
    # The pinned engine logs each accepted console /say twice: first the
    # unsigned broadcast, then its ordinary announcement. Require that exact
    # ordered pair, not blanket deduplication of repeated marker names.
    raw = [(i, m.group("name"), bool(m.group("unsigned")))
           for i, line in enumerate(lines) if (m := MARKER.fullmatch(line))]
    require(len(raw) % 2 == 0, "incomplete diagnostic announcement pair")
    paired = []
    for first, echo in zip(raw[::2], raw[1::2]):
        require(first[2] and not echo[2] and first[1] == echo[1],
                "missing, reversed or mismatched diagnostic announcement echo")
        paired.append((first[0], first[1], echo[0]))
    return paired


def verify(log: str, arm: str) -> dict:
    require(arm in ARMS, "unknown diagnostic arm")
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    require(not any(marker in line for line in lines for marker in NATIVE_STOP_FAILURES),
            "native storage failure")
    ready = [i for i, line in enumerate(lines) if READY.match(line)]
    stops = [(i, m.group(1)) for i, line in enumerate(lines) if (m := STOP.fullmatch(line))]
    require(len(ready) == len(stops) == 1 and stops[0][1] == "0",
            "one actual normal native boot/stop required")
    pairs = marker_receipts(lines)
    markers = [(index, name) for index, name, _ in pairs]
    require(len({name for _, name in markers}) == len(markers), "duplicate diagnostic marker")
    require([name for _, name in markers if not DETAIL.fullmatch(name)] == boundaries(arm),
            "missing, unexpected or reordered diagnostic boundary")
    positions = {name: i for i, name in markers}
    require(ready[0] < markers[0][0] < markers[-1][0] < pairs[-1][2] < stops[0][0],
            "diagnostic not inside its normal native boot")
    consumed_samples, consumed_details = set(), set()

    def span(name: str) -> range:
        return range(positions[name + "_BEGIN"] + 1, positions[name + "_END"])

    def samples(name: str, expected_positions: tuple[tuple[int, int, int], ...],
                *, open_sky=False, filled=False) -> list[dict]:
        indices = span(name)
        found = []
        for i in indices:
            if "abi light sample " not in lines[i]:
                continue
            match = SAMPLE.fullmatch(lines[i])
            require(match is not None, f"{name}: missing loaded sky/raw sample")
            x, y, z, sky, raw = map(int, match.groups())
            require(0 <= sky <= 15 and 0 <= raw <= 15, f"{name}: out-of-range light")
            found.append((i, {"pos": [x, y, z], "sky": sky, "raw": raw}))
            consumed_samples.add(i)
        require(bool(found), f"{name}: missing light sample")
        if filled:
            fills = [i for i in indices if lines[i] == FILL]
            require(len(fills) == 1 and fills[0] < found[0][0], f"{name}: missing prior exact fill")
        if open_sky:
            # The existing open control may retry while awaiting 15/15.
            require(all(tuple(sample["pos"]) == CENTER for _, sample in found)
                    and found[-1][1]["sky"] == found[-1][1]["raw"] == 15,
                    f"{name}: open center did not reach 15/15")
        else:
            require([tuple(sample["pos"]) for _, sample in found] == list(expected_positions),
                    f"{name}: missing, repeated or reordered one-shot sample")
        return [sample for _, sample in found]

    def readiness(name: str) -> dict:
        observed = [(i, marker) for i, marker in markers if i in span(name)]
        require(all(DETAIL.fullmatch(marker) and marker.startswith(name + "_")
                    for _, marker in observed), f"{name}: unexpected readiness marker")
        suffixes = [marker[len(name) + 1:] for _, marker in observed]
        full = bool(suffixes and suffixes[0] == "FULL")
        witnesses = suffixes[1:] if full else suffixes
        require(len(witnesses) == 4, f"{name}: missing or contradictory witness")
        loaded = []
        for i, status in enumerate(witnesses, 1):
            require(status in (f"W{i}_LOADED", f"W{i}_UNLOADED"),
                    f"{name}: missing or reordered witness {i}")
            loaded.append(status.endswith("_LOADED"))
        require(not full or all(loaded), f"{name}: conflicting full-halo and witness receipts")
        consumed_details.update(i for i, _ in observed)
        return {"full_guard_observed": full,
                "witnesses": [{"pos": list(p), "loaded": state} for p, state in zip(WITNESSES, loaded)]}

    cycles = []
    for cycle in (1, 2):
        opened = samples(f"SLD_OPEN{cycle}", (CENTER,), open_sky=True, filled=True)
        prefix = f"SLD_C{cycle}"
        pre = readiness(prefix + "_PRE")
        middle = samples(prefix + "_CENTER", (CENTER,), filled=True)
        post = readiness(prefix + "_POST")
        edges = samples(prefix + "_EDGES", EDGES)
        cycles.append({"cycle": cycle, "open": opened[-1], "pre": pre,
                       "center": middle[0], "post": post, "edges": edges})
    require(consumed_samples == {i for i, line in enumerate(lines) if "abi light sample " in line},
            "sample outside its exact observation window")
    require(consumed_details == {i for i, marker in markers if DETAIL.fullmatch(marker)},
            "readiness witness outside its exact observation window")
    return {"arm": arm, "cycles": cycles}


def verify_pair(corners: Path, halo: Path) -> dict:
    require(corners.resolve() != halo.resolve(), "distinct owned runs required")
    minimal = verify((corners / "scenario.log").read_text(encoding="utf-8-sig"), "CORNERS")
    complete = verify((halo / "scenario.log").read_text(encoding="utf-8-sig"), "HALO")
    require(all(cycle[phase]["full_guard_observed"]
                for cycle in complete["cycles"] for phase in ("pre", "post")),
            "full-halo arm lacked a full loaded guard")
    pre = minimal["cycles"][0]["pre"]
    missing = any(not witness["loaded"] for witness in pre["witnesses"])
    # Only a positive unloaded observation in the first PRE window is
    # discriminating. No simultaneous readiness or sample-time causality claim.
    return {"outcome": "native_observations" if missing else "non_discriminating",
            "stock": "not_run", "corners": minimal, "halo": complete}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("corners", type=Path)
    parser.add_argument("halo", type=Path)
    args = parser.parse_args()
    try:
        result = verify_pair(args.corners, args.halo)
    except (OSError, InvalidFixture) as error:
        parser.exit(1, f"Skylight diagnostic invalid: {error}\n")
    print(json.dumps(result, indent=2, sort_keys=True))
    if result["outcome"] != "native_observations":
        parser.exit(2, "Minimal arm did not observe an unloaded first-cover PRE witness.\n")


if __name__ == "__main__":
    main()
