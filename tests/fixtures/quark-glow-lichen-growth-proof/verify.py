"""Check ordered Glow Lichen Growth receipt controls, never launch a game."""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

PREFIX = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
MARKER = re.compile(PREFIX + r"(?:\[Not Secure\]\s+)?\[Server\] (LG_[A-Z_]+)$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([0-9A-Fa-f]{64}) quark\.mmc$")
BOOT = re.compile(r"\[scenario\] packaged-assets-only=1 boot=1$")
DATA = re.compile(PREFIX + r"(.+?) has the following entity data: (.+)$")
MARKERS = (
    "LG_PAID_READY", "LG_PAID_BEGIN", "LG_PAID_END",
    "LG_BLOCKED_BEGIN", "LG_BLOCKED_END",
    "LG_UNSUPPORTED_READY", "LG_UNSUPPORTED_BEGIN", "LG_UNSUPPORTED_END",
    "LG_CREATIVE_READY", "LG_CREATIVE_BEGIN", "LG_CREATIVE_END",
    "LG_FINAL_PAID", "LG_FINAL_UNSUPPORTED",
)
FORBIDDEN = re.compile(
    r"panicked|^(?!(?-i:[0-9]{2}:[0-9]{2}:[0-9]{2}  INFO moddedmc: registered content block quark:trapped_[a-z0-9_]+_chest \(24 states\))$).*trapped|failed to register|\[bot\] error", re.IGNORECASE
)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def verify(log: str) -> dict[str, object]:
    lines = [line.strip() for line in log.lstrip("\ufeff").splitlines()]
    require(not any(FORBIDDEN.search(line) for line in lines), "server or bot failure")
    packages: list[tuple[int, str]] = []
    boots: list[int] = []
    ready: list[int] = []
    markers: list[tuple[int, str]] = []
    for i, line in enumerate(lines):
        if match := PACKAGE.fullmatch(line):
            packages.append((i, match.group(1).lower()))
        if BOOT.fullmatch(line):
            boots.append(i)
        if "Started server; took" in line:
            ready.append(i)
        if match := MARKER.fullmatch(line):
            name = match.group(1)
            if not markers or markers[-1][1] != name:
                markers.append((i, name))
    require(len(packages) == len(boots) == len(ready) == 1, "expected one packaged-only normal boot")
    require(tuple(name for _, name in markers) == MARKERS, "missing or reordered growth controls")
    positions = {name: i for i, name in markers}
    require(packages[0][0] < boots[0] < ready[0] < positions["LG_PAID_READY"],
            "missing actual package start before the growth controls")
    player = None
    for name, expected in (("PAID", 1), ("BLOCKED", 1), ("UNSUPPORTED", 1), ("CREATIVE", 2)):
        replies = [
            (match.group(1), match.group(2))
            for line in lines[positions[f"LG_{name}_BEGIN"] + 1:positions[f"LG_{name}_END"]]
            if (match := DATA.fullmatch(line))
        ]
        require(len(replies) == expected and all(value == "1" for _, value in replies),
                f"{name}: wrong, missing, typed or repeated exact count")
        if player is None:
            player = replies[0][0]
        require(all(source == player for source, _ in replies), f"{name}: wrong raw player source")
    return {"packageSha256": packages[0][1], "observedPaidStack": 1,
            "observedCreativeStack": 1}


def verify_run(run: Path) -> dict[str, object]:
    expected = Path(__file__).with_name("config.json").read_bytes()
    actual = (run / "config/quark/glimmering-weald.json").read_bytes()
    require(actual == expected, "wrong retained enabled growth configuration")
    parsed = json.loads(expected.decode("utf-8-sig"))
    require(isinstance(parsed, dict) and parsed.keys() == {"enabled"}
            and parsed["enabled"] is True, "authored growth config changed")
    return verify((run / "scenario.log").read_text(encoding="utf-8-sig"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="retained isolated successful scenario directory")
    args = parser.parse_args()
    try:
        result = verify_run(args.run)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Lichen growth receipt refused: {error}\n")
    print(f"Ordered growth controls and raw count receipts: {result}")
    print("Require actual scenario PASS, conditional cell/custody checks, normal exit and matched artifacts.")


if __name__ == "__main__":
    main()
