"""Check real rendered local transforms against ModelMantisShrimp 1.22.9."""
import json
import math
from pathlib import Path
import sys


def check(report):
    if report["status"] != "PASS":
        raise ValueError("requires a passing real-client report")
    seen = []
    textures = set()
    for step in report["steps"]:
        r = step.get("result") or {}
        if r.get("entity") != "00000000-0000-0000-0000-000000004310":
            continue
        if not r.get("custom") or not r.get("visible") or r["renderer"] != "alexsmobs:mantis_shrimp":
            raise ValueError("carrier fallback or invisible subject")
        textures.add(r["texture"])
        t, w, a = (r[k] for k in ("entity_age", "stride_phase", "stride_amount"))
        if not all(math.isfinite(x) for x in (t, w, a)):
            raise ValueError("nonfinite clock")
        whisker = .225 * math.cos(.1*t + 1)
        flap = .225 * math.cos(.1*t + 2) - .3
        arm = .15 * math.cos(.1*t + 1) - .2
        swing = math.cos(.9*w + 2) * a
        bounce = abs(2.4 * math.sin(.45*w) * a)
        expected = (
            ("whisker_left", 3, .3*math.cos(.15*t) - .25),
            ("whisker_right", 3, -.3*math.cos(.15*t) - .25),
            ("whisker_left", 4, -.3927 + whisker),
            ("whisker_right", 4, .3927 + whisker),
            ("flapper_left", 4, .2182 + flap),
            ("flapper_right", 4, -.2182 - flap),
            ("arm_left", 4, arm),
            ("arm_right", 4, -arm),
            ("legs_front", 3, -.6*swing),
            ("legs_back", 3, -.12*swing),
            ("legs_front", 1, 5 - bounce),
            ("legs_back", 1, 8 - bounce),
        )
        for part, axis, want in expected:
            got = r["part_pose." + part][axis]
            if not math.isfinite(got) or abs(got - want) > .002:
                raise ValueError(f"{part}[{axis}] age {t}: {got} vs {want}")
        seen.append((t, a, r["part_pose.whisker_left"][3]))
    allowed = {f"alexsmobs:textures/entity/mantis_shrimp_{i}.png" for i in range(4)}
    if len(textures) != 1 or not textures <= allowed:
        raise ValueError(f"invalid or changing skin {textures}")
    idle = [v for _, a, v in seen if a <= .01]
    if (len(seen) < 5 or len(idle) < 3 or max(idle)-min(idle) < .04
            or max(a for _, a, _ in seen) < .05
            or len({int(t) for t, _, _ in seen}) < 5):
        raise ValueError("insufficient distinct idle and walking samples")
    return len(seen), textures.pop()


if __name__ == "__main__":
    count, texture = check(json.loads(Path(sys.argv[1]).read_text(encoding="utf-8-sig")))
    print(f"{count} rendered samples matched 12 channels using {texture}")
