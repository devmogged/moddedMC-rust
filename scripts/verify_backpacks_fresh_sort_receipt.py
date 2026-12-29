"""Check actual warm, post-restart and final bag identity in a stock harness report."""
import argparse
import json
from pathlib import Path
import re


SCENE = (Path(__file__).resolve().parents[1] / "tests" / "fixtures"
         / "sophisticated-backpacks-fresh-sort-default" / "scene.txt")
COMMAND = ('cmd data get entity TestClient Inventory[{Slot:0b}]'
           '.components."minecraft:custom_data"."moddedmc:data"')
PHASES = ("SBFS_WARM_COUNT", "SBFS_COLD_PRE", "SBFS_COLD_FINAL")
REPLY = re.compile(r"TestClient has the following entity data: \[B; "
                   r"(-?(?:0|[1-9][0-9]{0,2})b(?:, -?(?:0|[1-9][0-9]{0,2})b){7})\]")
MAX_REPORT = 32 * 1024 * 1024


def verify(report, scene):
    if not isinstance(report, dict) or report.get("status") != "PASS" or report.get("error") is not None:
        raise ValueError("need a complete, passing stock harness report")
    # The runner does not emit StepReports for comments or scenario metadata.
    authored = [(i, s.strip()) for i, s in enumerate(scene.splitlines(), 1)
                if s.strip() and not s.strip().startswith(("#", "seed ", "area ", "properties ", "gamerules "))]
    steps = report.get("steps")
    if not isinstance(steps, list) or len(steps) != len(authored):
        raise ValueError("missing or extra scene steps")
    ids = []
    for j, ((number, text), step) in enumerate(zip(authored, steps)):
        if (not isinstance(step, dict) or type(step.get("line")) is not int or step["line"] != number
                or step.get("step") != text or step.get("status") != "PASS"):
            raise ValueError(f"wrong scene line or unpassed step at {number}")
        if text != COMMAND:
            continue
        if len(ids) >= len(PHASES) or j < 2:
            raise ValueError("unexpected identity query")
        phase = PHASES[len(ids)]
        if not authored[j - 2][1].endswith(" run say " + phase) or authored[j - 1][1] != rf"expect \b{phase}$":
            raise ValueError(f"identity query not attached to {phase}")
        result = step.get("result")
        output = result.get("output") if isinstance(result, dict) else None
        if not isinstance(output, list) or not all(isinstance(s, str) for s in output):
            raise ValueError(f"{phase}: missing fenced command output")
        # Use this command response, never the following historical console 'expect'.
        replies = [line for line in output if " has the following entity data: " in line]
        match = REPLY.fullmatch(replies[0]) if len(replies) == 1 else None
        if match is None:
            raise ValueError(f"{phase}: expected exactly one signed-byte identity")
        values = tuple(int(x[:-1]) for x in match.group(1).split(", "))
        if not any(values) or any(v < -128 or v > 127 for v in values):
            raise ValueError(f"{phase}: zero identity or byte outside signed range")
        ids.append(values)
    if len(ids) != len(PHASES) or len(set(ids)) != 1:
        raise ValueError("carrier identity changed or a phase is missing")
    return ids[0]


def unique_keys(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key: {key}")
        result[key] = value
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help="report.json from the exact stock scene")
    args = parser.parse_args()
    try:
        with args.report.open("rb") as stream:
            raw = stream.read(MAX_REPORT + 1)
        if len(raw) > MAX_REPORT:
            raise ValueError("report exceeds 32 MiB")
        result = verify(json.loads(raw, object_pairs_hook=unique_keys), SCENE.read_text(encoding="utf-8"))
    except (ValueError, OSError) as err:
        parser.exit(1, f"identity receipt rejected: {err}\n")
    print("Same eight-byte carrier at all three checked phases:", *result)


if __name__ == "__main__":
    main()
