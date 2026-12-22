"""Check a kept native Stegonaut ground-rider scenario.log; ratio gates come from 0.9.88, not an FPS timing benchmark."""

from __future__ import annotations

import argparse
import json
import math
import re
from pathlib import Path

PHASES = (
    ("walk", "forward", 1),
    ("run", "forward sprint", 2),
    ("back", "back", 1),
    ("rest", "none", 0),
)
MARK = re.compile(
    r"^\d\d:\d\d:\d\d\s+INFO \[Not Secure\] \[Server\] SGW_(walk|run|back|rest)$", re.M
)
TRIPLE = re.compile(
    r"^Ravager has the following entity data: \[([-+.0-9eE]+)d, ([-+.0-9eE]+)d, ([-+.0-9eE]+)d\]$",
    re.M,
)


def require(test: bool, reason: str) -> None:
    if not test:
        raise ValueError(reason)


def verify(data: str) -> dict:
    require(
        not re.search(
            r"panicked at|FATAL|\[bot\] error:|Incorrect argument for command", data
        ),
        "runtime or bot error",
    )
    marks = list(MARK.finditer(data))
    require(
        [m[1] for m in marks] == [k[0] for k in PHASES],
        "missing, duplicated, or unordered phase fence",
    )
    require(
        "moddedmc: loaded saints-dragons " in data
        and "saintsdragons:stegonaut: spawned " in data
        and "[bot] chat: Dragon tamed." in data,
        "missing module, species, or owner action",
    )
    require(
        "Added tag 'sgw' to Ravager" in data
        and "[bot] expect riding ok ravager" in data[: marks[0].start()],
        "missing tracked mount",
    )
    out = {}
    for i, (phase, key, gait) in enumerate(PHASES):
        start = marks[i].end()
        end = marks[i + 1].start() if i + 1 < len(marks) else len(data)
        before = data[marks[i - 1].end() if i else 0 : marks[i].start()]
        input_ack = re.search(
            r"^\[bot\] did: input " + re.escape(key) + r"$", before, re.M
        )
        require(
            input_ack is not None
            and re.search(
                r"^Ravager has the following entity data: " + str(gait) + r"b$",
                before[input_ack.end() :],
                re.M,
            )
            is not None,
            "no input/current server gait for " + phase,
        )
        after = data[start:end]
        triples = [tuple(map(float, m.groups())) for m in TRIPLE.finditer(after)]
        require(
            len(triples) == 3 and "[bot] expect riding ok ravager" in after,
            "missing velocity, paired positions or mounted control for " + phase,
        )
        v, first, last = triples
        require(
            v[0] == 0
            and first[:2] == last[:2] == (1025.5, 100.0)
            and all(math.isfinite(x) for t in triples for x in t),
            "not same-axis same-level travel",
        )
        out[phase] = {"z_velocity": v[2], "z_delta": last[2] - first[2]}
    w, r, b, n = [out[p[0]] for p in PHASES]
    require(
        w["z_velocity"] > 0
        and r["z_velocity"] > 0
        and b["z_velocity"] < 0
        and n["z_velocity"] == 0,
        "wrong movement sign",
    )
    require(
        w["z_delta"] > 0
        and r["z_delta"] > 0
        and b["z_delta"] < 0
        and n["z_delta"] == 0,
        "velocity did not become real motion",
    )
    sprint = r["z_velocity"] / w["z_velocity"]
    reverse = b["z_velocity"] / w["z_velocity"]
    require(
        math.isclose(sprint, 2.5, rel_tol=0.01)
        and math.isclose(reverse, -0.5, rel_tol=0.01),
        "0.9.88 rider ratios not met",
    )
    tail = data[marks[-1].end() :]
    require(
        re.search(
            r"\[bot\] did: input sneak.*?\[bot\] teleported to.*?\[bot\] expect riding ok none.*?INFO The server has stopped\.",
            tail,
            re.S,
        )
        is not None,
        "missing acknowledged dismount or clean stop",
    )
    return {"phases": out, "sprint_over_walk": sprint, "reverse_over_walk": reverse}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("scenario_log", type=Path)
    print(
        json.dumps(
            verify(p.parse_args().scenario_log.read_text(encoding="utf-8-sig")),
            indent=2,
        )
    )
