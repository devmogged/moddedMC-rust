"""Reviewed ordinary idle and walk cycles for the original four rigs.

AlexsMobs 4733c6f994a3aaa266168045c3dba7d69018d471
Citadel 2.6.0 c33e6288d42ac59c0d51b0a6f8e4bfca6424eda1
AdvancedEntityModel dba9c7e441a9ffbed3fdfbc9e4d337bec432b70f
AdvancedModelBox ec93f673b9a340fea95150741a56acdd0661c24b
"""

from math import pi, radians

SINE_Y = True

# Model, renderer, renderer shadow radius.
PINS = {
    "gazelle": (
        "575fa6ff8847db22faa894283795ad31b95e533a",
        "c95f1ec2ba34d0b12b5ee04a8bee7aa1ffb1b6f8", 0.4),
    "rattlesnake": (
        "5692cb095ccb7636a7149b460b685ab3a2fb2cb1",
        "65ead000c85f19a93428fc9c6a81620c484c627a", 0.2),
    "roadrunner": (
        "94883d60ec7a1242a2faae8e46817b0dd060adb7",
        "b36432acd66c29ff56239cbde14c591a09705d8a", 0.3),
    "moose": (
        "8c173e45dffc1a7ed60ffd96bb08444d7b628da8",
        "80e90e3b6b69a24ce7230a341c03f94c9932bad5", 0.8),
}

# Only used when the private stager has no reviewed source-only
# registration for one of the three original desert rigs.
SOURCE_TEXTURES = {
    "gazelle": (
        ("base", "gazelle", "b2e3d78dfac065bd8fac49993b698241e56c8ec2"),
    ),
    "rattlesnake": (
        ("base", "rattlesnake", "d7b3165429394aed43b5b506659948580ebaad51"),
    ),
    "roadrunner": (
        ("base", "roadrunner", "427ba6685dc00cbb7e9d14c921c1ef1786d10c8f"),
        ("meep", "roadrunner_meep", "0b27e76788b1235b411238a07f0ed7a52f12f1c0"),
    ),
}


def register(reviewed):
    for kind, textures in SOURCE_TEXTURES.items():
        model, renderer, shadow = PINS[kind]
        spec = reviewed.setdefault(kind, {
            "class": kind.capitalize(),
            "model": model,
            "renderer": renderer,
            "shadow": shadow,
            "textures": textures,
        })
        if (spec["model"], spec["renderer"]) != (model, renderer):
            raise ValueError(f"conflicting original rig pins: {kind}")


def cycles(kind, parts, *, sine_y=SINE_Y):
    names = [p["name"] for p in parts]
    if len(names) != len(set(names)):
        raise ValueError("duplicate original rig bone")
    names = set(names)
    rows = []
    seen = set()

    def add(part, axis, clock, frequency, amplitude, phase=0, bias=0):
        # Caller expresses the final signed coefficient and constant.
        # Citadel and RigCycle invert the complete cosine-plus-bias.
        key = part, axis, clock
        if part not in names:
            raise ValueError(f"{kind}: absent bone {part}")
        if key in seen:
            raise ValueError(f"{kind}: duplicate channel {key}")
        seen.add(key)
        inverted = amplitude < 0
        rows.append({
            "part": part, "axis": axis, "clock": clock,
            "frequency": frequency, "amplitude": abs(amplitude),
            "phase": phase, "bias": -bias if inverted else bias,
            "inverted": inverted,
        })

    def idle(part, axis, f, a, phase=0, bias=0):
        add(part, axis, "entity", f, a, phase, bias)

    def walk(part, axis, f, a, phase=0, bias=0):
        add(part, axis, "stride", f, a, phase, bias)

    if kind == "gazelle":
        idle("neck", "pitch", .05, .1)
        idle("tail", "roll", .15, .1, 1)
        idle("head", "pitch", .05, -.1, .5)
        walk("body", "pitch", .7, -.02)
        walk("neck", "pitch", .7, -.2, 1)
        walk("head", "pitch", .7, .2, 1)
        for bone, sign in (
            ("frontlegR", -1), ("frontlegL", 1),
            ("backlegR", 1), ("backlegL", -1),
        ):
            walk(bone, "pitch", .7, sign * .48)

    elif kind == "rattlesnake":
        # Visibility remains conditional. Never expose the tongue permanently.
        idle("tongue", "pitch", 1, .5, 1)
        chain = ("neck1", "neck2", "body", "tail1", "tail2")
        offset = -5 * pi / (2 * len(chain))
        for index, bone in enumerate(chain):
            walk(bone, "yaw", 1, .4, index * offset)

    elif kind == "moose":
        idle("beard", "roll", .1, .4)
        idle("left_ear", "roll", .1, .1, 1, -.2)
        idle("right_ear", "roll", .1, -.1, 1, -.2)
        idle("neck", "pitch", .1, .1)
        idle("head", "pitch", .1, -.1, .5)
        walk("body", "pitch", .7, -.03)
        walk("neck", "pitch", .7, -.15, 1)
        walk("head", "pitch", .7, .15, 1)
        limbs = (
            ("right_arm", -1), ("left_arm", 1),
            ("right_leg", 1), ("left_leg", -1),
        )
        for bone, sign in limbs:
            walk(bone, "pitch", .7, sign * .66)
        if sine_y:
            for bone in ("body", *(bone for bone, _ in limbs)):
                walk(bone, "sine_y", .7, .6, 0, -.6)

    elif kind == "roadrunner":
        idle("tail", "yaw", .1, .4)
        idle("neck", "pitch", .1, .08, 0, -.1)

        # runProgress = 5 * limbSwingAmount, divisor = 5.
        # Merge progressRotationPrev into the stride bias.
        walk("body", "pitch", 0, 0, 0, radians(-5))
        walk("neck", "pitch", .9, .28, 1, radians(25) - .2)
        walk("tail", "pitch", .9, .4, 2, radians(-10))

        for side, sign in (("right", 1), ("left", -1)):
            leg = side + "_leg"
            knee = side + "_knee"
            foot = side + "_foot"
            wing = side + "_wing"
            walk(leg, "pitch", .9, sign * .48, 0, radians(-15))
            walk(knee, "pitch", .9, sign * .2)
            # foot = -(leg + knee + body) - pi/2.
            # The rest angle is corrected once by bind().
            walk(foot, "pitch", .9, -sign * .68, 0, radians(20))
            walk(wing, "pitch", 0, 0, 0, radians(-10))
            walk(wing, "yaw", 0, 0, 0, -sign * radians(30))
            walk(wing, "roll", .9, sign * .4, 2,
                 sign * (.1 + radians(40)))
            if sine_y:
                walk(leg, "sine_y", .9, -sign * .6, 2, -.6)

        if sine_y:
            walk("body", "sine_y", 1.8, .8, 0, -.8)
    else:
        raise ValueError(f"unreviewed original rig: {kind}")

    return rows


def bind(kind, data, text, renderer, git_blob_id, checked_java):
    if kind not in PINS:
        return

    model_id, renderer_id, shadow = PINS[kind]
    actual = git_blob_id(text.encode("utf-8"))

    # The legacy JAR stager accepts arbitrary source geometry, including
    # narrow synthetic fixtures. Do not attach release-specific motion to it.
    if actual != model_id:
        if renderer.is_file():
            supplied = renderer.read_bytes().replace(b"\r\n", b"\n")
            if git_blob_id(supplied) == renderer_id:
                raise ValueError(f"wrong release model: {kind}")
        return

    checked_java(renderer, renderer_id)
    if data.get("cycles"):
        raise ValueError(f"existing original cycles need reconciliation: {kind}")

    rows = cycles(kind, data["parts"])
    if kind == "roadrunner":
        bones = {p["name"]: p for p in data["parts"]}
        for side in ("left", "right"):
            bones[side + "_foot"]["rotation"][0] = (
                -pi / 2
                - bones[side + "_leg"]["rotation"][0]
                - bones[side + "_knee"]["rotation"][0]
                - bones["body"]["rotation"][0]
            )
        data["variant_textures"] = {"meep": data["textures"][1]}
        data["hidden"] = ["left_spin", "right_spin"]
    elif kind == "gazelle":
        data["scale"] = .8
    elif kind == "rattlesnake":
        data["hidden"] = ["tongue"]

    if kind in ("gazelle", "rattlesnake"):
        if data.get("variant_textures") == {"base": data["textures"][0]}:
            del data["variant_textures"]

    data["shadow_radius"] = shadow
    data["cycles"] = rows
