"""Validate completed-frame Ponder samples against the pinned Java renderer formulas.

Usage: python assert-poses.py <harness-json-report>
The scenario separately verifies model identities, visibility, and phase boundaries.
"""
import json
import math
import pathlib
import sys


def close(actual, expected, label, tolerance=4e-5):
    assert math.isfinite(actual) and abs(actual - expected) <= tolerance, (
        f"{label}: {actual} != {expected}"
    )


def vector(actual, expected, label):
    assert len(actual) == len(expected)
    for i, (a, b) in enumerate(zip(actual, expected)):
        close(a, b, f"{label}[{i}]")


def quaternion(actual, expected, label):
    if sum(a * b for a, b in zip(actual, expected)) < 0:
        expected = [-x for x in expected]
    vector(actual, expected, label)


def rotate_y(point, radians):
    x, y, z = point
    c, s = math.cos(radians), math.sin(radians)
    return [c * x + s * z, y, -s * x + c * z]


def ease(progress):
    progress = max(0, min(1, progress))
    return progress * progress * (3 - 2 * progress)


def turn_degrees(tick, turns):
    return sum(degrees * max(0, min(1, (tick - start) / duration))
               for start, degrees, duration in turns)


SERVO_TURNS = [(207, 90, 30), (314, -90, 30), (361, -90, 30),
               (468, 90, 30), (595, 60, 20), (806, 60, 20)]
PEI_TURNS = [(20, 360, 70), (248, 360, 60), (508, 270, 120)]
REDSTONE_TURNS = [(50, 1350, 300)]


def multiply_quaternions(a, b):
    x, y, z, w = a
    u, v, r, s = b
    return [w*u + x*s + y*r - z*v, w*v - x*r + y*s + z*u,
            w*r + x*v - y*u + z*s, w*s - x*u - y*v - z*r]


def lever_progress(x, tick):
    # Source's two-tick State increments/decrements, with the released EXP chase.
    schedules = {
        1: [(363 + 2 * i, i + 1) for i in range(15)]
           + [(597 + 2 * i, 14 - i) for i in range(10)],
        3: [(209 + 2 * i, i + 1) for i in range(15)]
           + [(316 + 2 * i, 14 - i) for i in range(15)]
           + [(470 + 2 * i, i + 1) for i in range(15)],
    }
    changes = dict(schedules[x])
    state = value = 0
    for t in range(tick):
        state = changes.get(t, state)
        value = state + (value - state) * .8
    return value / 15


def check_part(frame, part):
    scene = frame["scene"].split(":")[-1]
    tick = int(frame["tick"])
    label = f"{scene} @{tick} {part['block']} {part['name']}"
    assert not part["empty"] and part["sprite"] and "missingno" not in part["sprite"], label
    bounds = part["bounds"]
    assert all(math.isfinite(x) for x in bounds) and any(
        bounds[i + 3] > bounds[i] for i in range(3)
    ), label
    block = part["block"]
    offset = [0, 0, 0]
    reveal = 0
    section_angle = 0
    section_pivot = [0, 0, 0]
    if part["name"] in ("bearing_top", "bearing_shaft"):
        assert part["model"] == "createaddition:moddedmc/parts/bearing/" + (
            "top" if part["name"] == "bearing_top" else "shaft_half"
        ), label
        close(part["overlay_angle"], 0, label + " stationary housing")
        turns = {"servo_motor": SERVO_TURNS, "pei_transfer": PEI_TURNS,
                 "pei_redstone": REDSTONE_TURNS}[scene]
        degrees = turn_degrees(tick, turns)
        if part["name"] == "bearing_top":
            close(part["progress"], degrees / 360, label + " bearing turns")
            half = math.radians(degrees) / 2
            q = [0, math.sin(half), 0, math.cos(half)]
        else:
            # The bearing has no driven shaft speed in these two released scenes.
            close(part["progress"], 0, label + " stationary input shaft")
            q = [math.sqrt(.5), 0, 0, math.sqrt(.5)]
        close(part["scale"], 1, label + " scale")
    elif scene == "electric_pump_flow":
        close(part["overlay_angle"], 0, label + " stationary housing")
        assert part["sprite"] == "createaddition:block/electric_pump/block", label
        lower = part["name"] == "lower"
        active = tick > 120
        assert part["active"] == active, label
        phase = 6 if lower else 0
        expected_scale = 1 + .1 * math.sin((frame["animation_time"] + phase) * .2) if active else 1
        close(part["scale"], expected_scale, label + " pulse")
        sign = -1 if tick > 316 else 1
        offset = [sign * (.25 if lower else -.25), 0, 0]
        q = [0, 0, sign * math.sqrt(.5), math.sqrt(.5)]
    elif scene == "servo_motor":
        reveal = 1 - ease((tick - (180 if block[0] == 1 else 185)) / 15)
        assert part["sprite"] == ("minecraft:block/lever" if part["name"] == "handle"
                                  else "create:block/analog_lever"), label
        progress = lever_progress(block[0], tick)
        close(part["progress"], progress, label + " chase")
        close(part["scale"], 1, label + " scale")
        angle = math.pi * progress / 2
        if part["name"] == "handle":
            offset = [0, -.4375 * (1 - math.cos(angle)), .4375 * math.sin(angle)]
            q = [math.sin(angle / 2), 0, 0, math.cos(angle / 2)]
            assert part.get("tint") is None, label
        else:
            # Catnip Color.mixColors(int,int,float) truncates each channel.
            expected = (int(44 + 161 * progress) << 16) | (int(3 - 3 * progress) << 8)
            actual = part["tint"]
            assert abs((actual >> 16) - (expected >> 16)) <= 1, label
            assert abs(((actual >> 8) & 255) - ((expected >> 8) & 255)) <= 1, label
            assert actual & 255 == 0, label
            q = [0, 0, 0, 1]
    elif scene in ("pei_transfer", "pei_redstone"):
        # The virtual block entity holds Timer at 4, including after Timer=9.
        # The redstone event does not reset the virtual timer.
        active = scene == "pei_redstone" or tick > 303
        extension = .5 if active else 0
        close(part["progress"], int(active), label + " connection")
        close(part["extension"], extension, label + " extension")
        assert part["active"] == active, label
        middle = part["name"] == "middle"
        length = .375 + extension / 2 if middle else extension
        if scene == "pei_transfer":
            east = block[0] == 2
            offset = [length if east else -length, 0, 0]
            q = [.5, .5, -.5, .5] if east else [.5, -.5, .5, .5]
            if not east and tick >= 248:
                section_angle = math.radians(turn_degrees(tick, PEI_TURNS[1:]))
                section_pivot = [5.5, 1.5, 2.5]
        else:
            up = block[1] == 1
            offset = [0, length if up else -length, 0]
            q = [0, 0, 0, 1] if up else [1, 0, 0, 0]
            if not up and tick >= 50:
                # Source storyboard rotates the upper section around this pivot.
                section_angle = math.radians(turn_degrees(tick, REDSTONE_TURNS))
                section_pivot = [3.5, 2, 3.5]
    else:
        raise AssertionError(f"Unexpected scene {scene}")
    vector(part["offset"], offset, label + " local offset")
    quaternion(part["local_rotation"], q, label + " local rotation")
    center = [b + .5 + d for b, d in zip(block, offset)]
    center[1] += reveal
    if section_angle:
        rel = [v - p for v, p in zip(center, section_pivot)]
        center = [p + v for p, v in zip(section_pivot, rotate_y(rel, section_angle))]
    vector(part["position"], center, label + " submitted position")
    world_rotation = multiply_quaternions(
        [0, math.sin(section_angle / 2), 0, math.cos(section_angle / 2)], q
    )
    quaternion(part["rotation"], world_rotation, label + " submitted rotation")


def check_section(frame):
    scene = frame["scene"].split(":")[-1]
    if scene != "servo_motor":
        return
    # The mounted observer must follow cumulative servo turns, not only
    # the last instruction. The stationary housing must remain unrotated.
    blocks = {tuple(block["block"]): block for block in frame["blocks"]}
    observer = blocks[(2, 2, 1)]
    degrees = turn_degrees(frame["tick"], SERVO_TURNS)
    half = math.radians(degrees) / 2
    quaternion(observer["rotation"], [0, math.sin(half), 0, math.cos(half)],
               f"servo mounted section @{frame['tick']}")
    vector(observer["center"], [2.5, 2.5, 1.5], "servo observer pivot")
    quaternion(blocks[(2, 1, 1)]["rotation"], [0, 0, 0, 1], "servo fixed housing")


def main():
    raw = pathlib.Path(sys.argv[1]).read_bytes()
    report = json.loads(raw.decode("utf-16") if raw[:2] in (b"\xff\xfe", b"\xfe\xff")
                        else raw.decode("utf-8-sig"))
    assert report["status"] == "PASS", report.get("error")
    frames = [s["result"] for s in report["steps"] if s["step"].startswith("client assert_ponder_parts ")]
    assert len(frames) >= 14, f"Only {len(frames)} animation frames"
    for frame in frames:
        close(frame["tick"], int(frame["tick"]), "paused scene tick")
        for part in frame["parts"]:
            check_part(frame, part)
        check_section(frame)
    print(f"PASS: {len(frames)} completed animation frames, "
          f"{sum(len(f['parts']) for f in frames)} submitted baked parts match source formulas")


if __name__ == "__main__":
    main()
