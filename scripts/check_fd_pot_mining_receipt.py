"""Check raw receipts from the opt-in #4502 pot mining scene (not visual parity)."""
import json
import re
import sys
from pathlib import Path

# The existing #4503 checker has shared bounded JSON and exact source-step helpers.
from check_fd_safety_net_landing import read_report, require, steps_from

SCENARIO = Path(__file__).resolve().parents[1] / "tests/fixtures/farmersdelight-cooking-pot-mining/scenario.txt"
LANTERN = "minecraft:block.lantern."


def args(step):
    return json.loads(step[step.index("{"):])


def verify(report, scenario):
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and report.get("error", "missing") is None, "Incomplete/not-PASS harness report")
    expected = steps_from(scenario)
    rows = report.get("steps")
    require(isinstance(rows, list) and len(rows) == len(expected), "Missing/extra report steps")
    sounds, models, stages, screenshots, paid = [], {}, {}, [], []
    previous_tick = -1
    for i, (row, (line, step)) in enumerate(zip(rows, expected)):
        require(isinstance(row, dict) and type(row.get("line")) is int
                and row["line"] == line and row.get("step") == step
                and row.get("status") == "PASS" and row.get("detail", "missing") is None,
                f"Unexpected, incomplete or failed row {line}: {step}")
        result = row.get("result")
        if step.startswith("expect "):
            observed = result.get("line") if isinstance(result, dict) else None
            require(isinstance(observed, str) and re.search(step[7:], observed) is not None,
                    f"Missing matched console receipt at line {line}")
        if step.startswith("client assert_result "):
            require(json.dumps(result, allow_nan=False, sort_keys=True)
                    == json.dumps(args(step)["equals"], sort_keys=True),
                    f"Wrong harness pointer receipt at line {line}")
        if step.startswith("client assert_sound "):
            a = args(step)
            # The testkit's default sincePreviousCommand is the start of the
            # immediately preceding client action. Never reuse a session-wide hit.
            require("since_tick" not in a and i > 0
                    and rows[i-1]["step"].startswith("client-step ")
                    and " attack " in rows[i-1]["step"],
                    f"Sound not scoped to the preceding real attack at line {line}")
            require(isinstance(result, dict) and type(result.get("count")) is int
                    and result["count"] > 0 and type(result.get("tick")) is int
                    and result["tick"] > previous_tick,
                    f"Missing or reused actual SoundEngine STARTED receipt at line {line}")
            previous_tick = result["tick"]
            sounds.append((a["id"], args(rows[i-1]["step"])["ticks"], result))
        if step.startswith("client assert_model "):
            a = args(step)
            pos = tuple(a["pos"])
            require(pos not in models and isinstance(result, dict)
                    and result.get("block") == "minecraft:tripwire"
                    and result.get("missing") is False
                    and type(result.get("quads")) is int and result["quads"] > 0,
                    f"Missing actual stock carrier/model at {pos}")
            if "expected" in a:
                require(isinstance(result.get("models"), list) and a["expected"] in result["models"]
                        and result.get("terrain_visible") is True
                        and type(result.get("terrain_quads")) is int and result["terrain_quads"] > 0
                        and result.get("has_collision") is True,
                        f"Missing reserved logical pot body/collision at {pos}")
            models[pos] = result["block"]
        if " assert_break_stage " in " " + step:
            a = args(step)
            pos = tuple(a["pos"])
            n = result.get("stage") if isinstance(result, dict) else None
            require(type(n) is int and a["stage"] <= n <= a.get("max_stage", a["stage"]),
                    f"Wrong actual break overlay at {pos}")
            stages.setdefault(pos, []).append(n)
        if step.startswith("client screenshot "):
            name = args(step)["name"]
            require(isinstance(result, dict) and result.get("path") == f"screenshots/{name}.png"
                    and result.get("width") == 1280 and result.get("height") == 720
                    and result.get("hide_hud") is True
                    and f"client/screenshots/{name}.png" in [str(p).replace("\\", "/") for p in row.get("artifacts", [])],
                    f"Missing actual screenshot report at {name}")
            screenshots.append(name)
        if step == "cmd clear TestClient farmersdelight:cooking_pot 0":
            output = result.get("output") if isinstance(result, dict) else None
            require(isinstance(output, list) and all(isinstance(x, str) for x in output),
                    "Missing actual server pot count query")
            count = [x for x in output if re.match(r"^(Found [0-9]+ matching item|No items were found)", x)]
            require(len(count) == 1, "Missing/ambiguous command-owned pot count")
            paid.append(1 if re.match(r"^Found 1 matching item", count[0]) else
                        0 if count[0].startswith("No items were found") else -1)
    require([(a, n) for a, n, _ in sounds] == [
        (LANTERN + "hit", 5), (LANTERN + "break", 20),
        (LANTERN + "hit", 5), (LANTERN + "break", 20), (LANTERN + "break", 5),
    ], "Wrong dry/wet scoped hit/break and marked pickaxe sequence")
    require(set(models) == {(3,150,6), (8,150,6), (12,150,6), (2,150,11)},
            "Missing all three pot bodies and ordinary string witness")
    for x in (3, 8):
        actual = stages.get((x,150,6), [])
        require(len(actual) == 5 and actual[0] == actual[3] == actual[4] == -1
                and 0 <= actual[1] <= 4 < actual[2] <= 8,
                "Missing increasing actual held-attack overlays and cleared abort/break")
    require(stages.get((12,150,6)) == [-1] and len(stages) == 3, "Missing pickaxe overlay clear")
    require(paid == [1,0,1,0,1,0], "Wrong independent paid pot/no-surplus counts")
    require(screenshots == ["pot-dry-before", "pot-wet-before"], "Missing dry/wet captures")
    require("client-step 4 attack {\"ticks\":1}" in [step for _, step in expected],
            "Missing one-tick ordinary string control")
    return {"scope": "raw scoped client/authoritative server receipts; manual dry/wet visuals remain",
            "sound_events": [{"id": a, "attack_ticks": n, **r} for a,n,r in sounds],
            "break_stages": {",".join(map(str,k)): v for k,v in stages.items()},
            "paid_pots": paid, "capture_names": screenshots}


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 2, "Usage: check_fd_pot_mining_receipt.py <report.json>")
        print(json.dumps(verify(read_report(Path(sys.argv[1])),
                                SCENARIO.read_text(encoding="utf-8")), allow_nan=False))
    except (OSError, ValueError, OverflowError) as ex:
        sys.exit(f"Pot mining receipt rejected: {ex}")
