"""Check the animated head on each rendered adult and calf frame of the proportions case."""
import json
import math
import sys
from pathlib import Path


def verify(report):
    if report.get("status") != "PASS":
        raise ValueError("A passing harness report is required")
    seen = []
    for row in report["steps"]:
        if " entity_presentation " not in row["step"]:
            continue
        result = row["result"]
        actor = result.get("entity", "")
        if actor not in ("00000000-0000-0000-0000-000000000ed0", "00000000-0000-0000-0000-000000000ed1"):
            raise ValueError(f"Unexpected subject {actor}")
        calf = actor.endswith("ed0")
        seen.append(calf)
        age = result["entity_age"]
        stride, amount = result["stride_phase"], result["stride_amount"]
        # ModelMoose.setupAnim uses the same age clock for idle in both age groups.
        pitch = -.1 * math.cos(.1 * age + .5) + .15 * math.cos(.7 * stride + 1) * amount
        scale = 1.35 if calf else 1.0
        expected = [0, 0, -7, pitch, 0, 0, scale, scale, scale]
        observed = result["part_pose.head"]
        for index, (value, target) in enumerate(zip(observed, expected, strict=True)):
            # Minecraft's cosine table has 65,536 entries.
            tolerance = 0.00003 if index == 3 else 0.000001
            if not math.isclose(value, target, rel_tol=0, abs_tol=tolerance):
                raise ValueError(f"Head channel {index} at {age}: expected {target}, saw {value}")
    if seen != [True, False, True]:
        raise ValueError(f"Unexpected sequence of subjects {seen}")


if __name__ == "__main__":
    verify(json.loads(Path(sys.argv[1]).read_text(encoding="utf-8-sig")))
    print("All three rendered Moose head poses match the release")
