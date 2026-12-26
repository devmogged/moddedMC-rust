"""Check only actual local prepared-bone and orientation receipts, never pixels/items."""
import argparse
import json
import math
from pathlib import Path
import re
import stat

SCENE = Path(__file__).resolve().parent / "client-scene.txt"
LIMIT = 4 << 20
RIGS = {"rigged": ("00000000-0000-0000-0000-00000000613b", -3.5),
        "plain": ("00000000-0000-0000-0000-00000000613c", 3.5)}
PHASES = ("baseline", "positive", "steady", "negative")
MARKERS = re.compile(r"# LOOK_WITNESS (baseline|positive|steady|negative) (rigged|plain)$")
PITCH = re.compile(r"^.*following entity data: (-?[0-9]+(?:\.[0-9]+)?)f$")
BASE_PARTS = ["body", "look_joint", "main_mark", "motion_flag", "off_mark"]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate report key")
        result[key] = value
    return result


def nonfinite(token):
    raise ValueError(f"nonfinite report token {token}")


def read_report(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= LIMIT,
            "expected regular bounded harness report")
    with path.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    require(len(data) <= LIMIT, "oversized harness report")
    return json.loads(data, object_pairs_hook=unique, parse_constant=nonfinite)


def number(value):
    require(type(value) in (float, int) and math.isfinite(value), "missing finite numeric sample")
    return value


def near(value, expected, eps):
    return abs(number(value) - expected) <= eps


def scene_steps(scene):
    steps, witnesses, clips = [], {}, {}
    for line, raw in enumerate(scene.splitlines(), 1):
        step = raw.strip()
        if not step:
            continue
        if step.startswith("#"):
            if match := MARKERS.fullmatch(step):
                label = (match[1], match[2])
                require(label not in witnesses, "repeated look witness")
                witnesses[label] = len(steps)
            if step.startswith("# CLIP_WITNESS "):
                key = step.split()[-1]
                require(key not in clips, "repeated clip witness")
                clips[key] = len(steps)
            continue
        if not steps and step != "start":
            continue
        steps.append((line, step))
    require(steps and steps[-1][1] == "stop", "fixture needs complete run")
    require(tuple(witnesses) == tuple((p, k) for p in PHASES for k in RIGS)
            and tuple(clips) == ("walk_first", "walk_later", "finite_end"),
            "unexpected look/clip witness order")
    return steps, witnesses, clips


def result(row):
    value = row.get("result")
    require(isinstance(value, dict), "missing report result")
    return value


def angles(bounds, kind):
    uuid, x = RIGS[kind]
    require(bounds.get("entity") == uuid and bounds.get("carrier_type") == "minecraft:pig"
            and bounds.get("logical_type") == "living_look_rig:" + kind
            and bounds.get("baby") is False
            and type(bounds.get("runtime_id")) is int
            and near(bounds.get("position_x"), x, .03)
            and near(bounds.get("position_y"), 150, .03)
            and near(bounds.get("position_z"), .5, .03),
            "wrong tracked stationary living carrier")
    return number(bounds.get("body_yaw")), number(bounds.get("head_yaw"))


def bone(sample, name):
    values = sample.get("part_pose." + name)
    require(isinstance(values, list) and len(values) == 9, "missing actual prepared local bone")
    return [number(value) for value in values]


def prepared(sample, kind, pose, runtime_id):
    require(sample.get("entity") == RIGS[kind][0] and sample.get("runtime_id") == runtime_id
            and sample.get("custom") is True and sample.get("visible") is True
            and sample.get("renderer") == "living_look_rig:" + kind
            and sample.get("texture") == "living_look_rig:textures/entity/checker.png"
            and sample.get("pose") == pose and sample.get("animation") == pose
            and sample.get("model_pass.base.parts") == BASE_PARTS
            and sample.get("model_pass.accent.parts") == ["accent"]
            and sample.get("model_pass.accent.mode") == "EMISSIVE"
            and sample.get("model_pass.accent.correct_type") is True
            and type(sample.get("client_tick")) is int and sample["client_tick"] >= 0,
            "missing matching prepared custom model frame")


def check_look(rows, offset, phase, kind):
    group = rows[offset:offset + 5]
    require(len(group) == 5 and group[0]["step"].startswith("cmd data get entity ")
            and group[0]["step"].endswith("Rotation[1]")
            and group[1]["step"].startswith("expect ")
            and group[2]["step"].startswith("client entity_bounds ")
            and group[3]["step"].startswith("client entity_presentation ")
            and group[4]["step"].startswith("client entity_bounds "),
            "look witness must bracket one actual prepared frame in a frozen phase")
    output = result(group[0]).get("output")
    require(isinstance(output, list) and all(isinstance(line, str) for line in output),
            "missing native pitch output")
    values = [float(m[1]) for line in output if (m := PITCH.fullmatch(line))]
    require(len(values) == 1, "missing or ambiguous native pitch")
    pitch = number(values[0])
    first, sample, last = map(result, group[2:])
    body, head = angles(first, kind)
    body_after, head_after = angles(last, kind)
    runtime_id = first["runtime_id"]
    require(runtime_id == last["runtime_id"] and near(body_after, body, .25)
            and near(head_after, head, .25), "look basis did not remain stable across model sample")
    relative = math.remainder(head - body, 360)
    if phase == "baseline":
        require(abs(relative) <= 2 and abs(pitch) <= .1, "not neutral baseline")
    elif phase == "positive":
        require(relative >= 15 and pitch >= 20, "missing positive actual look")
    elif phase == "steady":
        require(body >= 25 and head >= 25 and abs(relative) <= 3 and pitch >= 20,
                "missing nonzero absolute yaw with near-zero relative yaw")
    else:
        require(body >= 25 and head > 0 and relative <= -15 and pitch <= -20,
                "missing negative relative look with positive raw head yaw")
    prepared(sample, kind, "idle", runtime_id)
    values = bone(sample, "look_joint")
    require(all(near(values[i], expected, .0001) for i, expected in
                [(0, 0), (1, -8), (2, 0), (5, 0), (6, 1), (7, 1), (8, 1)]),
            "unexpected non-look local transform")
    # Raw client head/body and native pitch are distinct witnesses; the two
    # client angles bracket the actual prepared pose, not a fabricated input.
    expected_x = math.radians(max(-12, min(12, pitch))) if kind == "rigged" else 0
    expected_y = math.radians(max(-12, min(12, relative))) if kind == "rigged" else 0
    # Packet/interpolation tolerance is narrower than the clamped nonzero turn;
    # at the steady phase it cannot hide using the absolute yaw instead.
    tolerance = math.radians(2) if kind == "rigged" else .0001
    require(near(values[3], expected_x, tolerance) and near(values[4], expected_y, tolerance),
            "prepared bone does not follow the observed relative look or plain control")
    return {"phase": phase, "kind": kind, "runtime_id": runtime_id,
            "body_yaw": body, "head_yaw": head, "relative_yaw": relative,
            "native_pitch": pitch, "prepared_pitch_radians": values[3],
            "prepared_yaw_radians": values[4], "client_tick": sample["client_tick"],
            "loop_flag_yaw": bone(sample, "motion_flag")[4]}


def verify(report, scene):
    require(isinstance(report, dict) and report.get("status") == "PASS"
            and "error" in report and report["error"] is None, "incomplete harness run")
    steps, witnesses, clips = scene_steps(scene)
    rows = report.get("steps")
    require(isinstance(rows, list) and len(rows) == len(steps), "missing/extra harness rows")
    for row, (line, step) in zip(rows, steps):
        require(isinstance(row, dict) and type(row.get("line")) is int
                and row["line"] == line and row.get("step") == step
                and row.get("status") == "PASS" and "detail" in row and row["detail"] is None,
                "mismatched or failed exact scene step")
        if step.startswith("expect "):
            actual = result(row).get("line")
            require(isinstance(actual, str) and re.search(step[7:], actual) is not None,
                    "missing matched actual console witness")
    looks = [check_look(rows, offset, phase, kind) for (phase, kind), offset in witnesses.items()]
    ids = {}
    for entry in looks:
        previous = ids.setdefault(entry["kind"], entry["runtime_id"])
        require(previous == entry["runtime_id"], "different actor across look phases")
    require(ids["rigged"] != ids["plain"], "look controls alias the same native actor")
    idle = [entry for entry in looks if entry["kind"] == "rigged"]
    require(all(b["client_tick"] > a["client_tick"] for a, b in zip(looks, looks[1:])),
            "same prepared frame reused across ordered look witnesses")
    require(max(e["loop_flag_yaw"] for e in idle) - min(e["loop_flag_yaw"] for e in idle) > .05,
            "idle loop has no separated prepared transform samples")

    clip_samples = {}
    for label, offset in clips.items():
        row = rows[offset]
        require(row["step"].startswith("client entity_presentation "), "clip sample missing")
        sample = result(row)
        pose = "finite" if label == "finite_end" else "walk"
        prepared(sample, "rigged", pose, ids["rigged"])
        clip_samples[label] = sample
    first, last, finite = map(clip_samples.get, ("walk_first", "walk_later", "finite_end"))
    require(looks[-1]["client_tick"] < first["client_tick"] < last["client_tick"] < finite["client_tick"],
            "same prepared frame reused across ordered clip witnesses")
    for sample in (first, last):
        require(number(sample.get("elapsed_ticks")) >= 8 and sample.get("duration_ticks") == 8
                and sample.get("keyframe_index") in (0, 1), "walk clip did not keep looping")
    require(number(last["elapsed_ticks"]) > number(first["elapsed_ticks"])
            and last["client_tick"] > first["client_tick"]
            and abs(bone(last, "motion_flag")[4] - bone(first, "motion_flag")[4]) > .05,
            "walk loop samples not actually separated")
    require(number(finite.get("elapsed_ticks")) >= 4 and finite.get("duration_ticks") == 4
            and finite.get("keyframe_index") == -1 and finite.get("animation_progress") == 1
            and all(near(x, 0, .0001) for x in bone(finite, "motion_flag")[3:6]),
            "ordinary finite pose did not finish")
    return {"scope": "actual prepared local look/clip receipts only; inspect hands/overlay pixels separately",
            "looks": looks, "walk_loop_samples": 2, "finite_end": True,
            "item_submissions_observed": False, "pixels_observed": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(verify(read_report(args.report), SCENE.read_text(encoding="utf-8")),
                         allow_nan=False))
    except (OSError, ValueError, OverflowError, TypeError, KeyError) as error:
        parser.exit(1, f"Prepared look receipt refused: {error}\n")


if __name__ == "__main__":
    main()
