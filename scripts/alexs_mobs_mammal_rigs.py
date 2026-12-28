"""Reviewed 1.22.9 mammal descriptors for the existing Citadel extractor.

All model and material inputs are supplied externally and checked as Git
blobs. This module never executes Java, imports game code or downloads assets.
"""

import json
import math
import os
from pathlib import Path
import re
import stat
import tempfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile


RELEASE_COMMIT = "4733c6f994a3aaa266168045c3dba7d69018d471"
CALF_MODEL = "2ba649cdd3da302c2232762e81bfcbefefb112e5"

# Each texture row has a visual role, release entity-relative stem and blob ID.
# The first image is the ordinary adult material.
PROFILES = {
    "grizzly_bear": {
        "class": "GrizzlyBear",
        "model": "f7455193831a0d4742ea6c3395f5ca34550212db",
        "renderer": "1a8bcca69aad696bed3e643c57bdf36f946d2607",
        "shadow": .8, "parts": 13, "boxes": 15, "head": 1.75, "young": .35,
        "textures": (
            ("base", "grizzly_bear", "bdb4526b3644017983620ea6ff32f11c8d4b0eac"),
            ("snowy", "grizzly_bear_snowy", "9d8672769b8d5df4996b09f2aa2e745302e66809"),
            ("honeyed", "grizzly_bear_honey", "f8f0e532ea85b01764ac04b524e441eeac15bb5c"),
        ),
    },
    "bison": {
        "class": "Bison",
        "model": "8cff9b9a0674d7c254d63be9f50850c9e93b223f",
        "renderer": "37ac1395fcdafdb64dda9b13a5a3371f6e043b7c",
        "shadow": .8, "parts": 14, "boxes": 16,
        "textures": (
            ("base", "bison", "5d2c19a8cd2dc724c3acc1b9e7cbcd41c0c5b61a"),
            ("sheared", "bison_sheared", "a71c9d2a79788a0d5469eb0e2313bcbba094b48d"),
            ("calf", "bison_baby", "dba6c29b69ac859add87e8031ef5ee760268b42d"),
            ("snowy", "bison_snowy", "e49034fea1417685644ed8314d70a09442b690f4"),
            ("calf_snowy", "bison_baby_snowy", "fc26f623e5a595564e4bde998e9d3452c9956f24"),
        ),
    },
    "raccoon": {
        "class": "Raccoon",
        "model": "9a96abd21d5c065805f6f1118debe3d3fa59ace7",
        "renderer": "0905247b4cdb273df4ffd9fe5c49614b9afb9c28",
        "shadow": .4, "scale": .75, "parts": 11, "boxes": 10, "head": 1.65,
        "textures": (
            ("base", "raccoon", "ea994e0a5bb61c4c7ba316a3f2b93487e0e39ba1"),
            ("rigby", "raccoon_rigby", "432292ee4b37798007fd2c2c37caed51b40f9f17"),
        ),
    },
    "kangaroo": {
        "class": "Kangaroo",
        "model": "0fcd53e2a6dfd6daa4f3411adee978b3b5e1fab2",
        "renderer": "c5a6394cb36ded93a4249932c82e5042899f6cfa",
        "shadow": .5, "parts": 19, "boxes": 18, "head": 1.65,
        "textures": (
            ("base", "kangaroo", "3b332d644039bb99f9f4e19fed7028d4545f8b38"),
        ),
    },
    "anteater": {
        "class": "Anteater",
        "model": "519488af9a583bc342d0d34baff6b73140801fb6",
        "renderer": "d7e0d0a6c2efe0d6bd787bb61aac31ca4479fd9e",
        "shadow": .45, "parts": 15, "boxes": 16, "head": 1.35,
        "textures": (
            ("base", "anteater", "6175172879f8b8265ee0e4ecb6245b2f73b13270"),
            ("peter", "anteater_peter", "ef46dc6417962ac81d57393676b8ab807d42e18e"),
        ),
    },
    "snow_leopard": {
        "class": "SnowLeopard",
        "model": "85d9c77b1081bd8f615340cbd454f4dd5cc6bb3a",
        "renderer": "9115855381cbdc3ff5c91ce563d7e3c9ea2f49a4",
        "shadow": .4, "scale": .9, "parts": 13, "boxes": 15, "head": 1.45,
        "textures": (
            ("base", "snow_leopard", "18b5c83d514615e673be5fc6c3f21f28449b33f8"),
            ("sleeping", "snow_leopard_sleeping", "9febf12703e671ced3d49078e0ab3d393612d7b4"),
        ),
    },
    "elephant": {
        "class": "Elephant",
        "model": "9dae8783e6dced0db27ce788160a63497d1f6354",
        "renderer": "2c9b308d3e37a434582c9033840b65b73549dbc8",
        "shadow": 1.4, "parts": 19, "boxes": 21, "head": 1.5, "young": .35,
        "textures": (
            ("base", "elephant/elephant", "6175dc456e3c152cd5df5f33b055aa2ab22e01d7"),
            ("tusked", "elephant/elephant_tusks", "607c936d6404a55dba335b303c881255b1c49ebb"),
        ),
    },
    "tiger": {
        "class": "Tiger",
        "model": "b48d876778b02d4d035092f5e9d78237b0fcc06d",
        "renderer": "d48a19cb89faaa9e4f2882939c8c22782f2af664",
        "shadow": .6, "parts": 12, "boxes": 13, "head": 1.5,
        "textures": (
            ("base", "tiger/tiger", "879b31632ba3e6ad81c1b9f7e4f6f0c3508ec6d9"),
            ("angry", "tiger/tiger_angry", "504777212a53d6f60e2ddcf6a20a454428937387"),
            ("sleeping", "tiger/tiger_sleeping", "cb55b94bd584e1b1f10c3a46a2954a1155af083f"),
            ("white", "tiger/tiger_white", "7cc041dd78288a9f9afe63b87c8801b9179cb573"),
            ("white_angry", "tiger/tiger_white_angry", "9e535b55dbaf6e9d5ddc984829afa27bccb42f74"),
            ("white_sleeping", "tiger/tiger_white_sleeping", "0feb60fed0dc69d494117a1b1eb71734fdd838dd"),
        ),
    },
    "tasmanian_devil": {
        "class": "TasmanianDevil",
        "model": "9434911a76db26d609a3dbf9ccda659852239000",
        "renderer": "f28764a3f970325aa38d1ed87eb5538cad8276e3",
        "shadow": .3, "parts": 10, "boxes": 10, "head": 1.65,
        "textures": (
            ("base", "tasmanian_devil", "fde1a236f0841a185f3de289e7070a9186e983ba"),
            ("angry", "tasmanian_devil_angry", "cab50e65805b1a3b5aaffa4e521a485ec619c7de"),
        ),
    },
}

# One-based locations in the exact pinned setupAnim methods. Only the
# ordinary gait, unconditional idle rotations and true bouncing bob calls
# representable by RigCycle are admitted. Other branches stay unselected.
MOTION_LINES = {
    "GrizzlyBear": (265, 267, 270, 271, 272, 273, 284, 285),
    "Bison": (231, 232, 233, 234, 235, 236, 239, 240, 241, 242),
    "BisonBaby": (159, 160, 161, 162, 163, 164, 166, 167, 168),
    "Raccoon": (220, 221, 223, 224, 225, 226, 227),
    "Kangaroo": tuple(range(279, 287)),
    "Anteater": (202, 205, 206, 207, 208, 209, 210, 211),
    "SnowLeopard": (169, 171, 173, 175),
    "Elephant": tuple(range(360, 376)),
    "Tiger": (233, 234, 235, 255, 256, 257, 258, 259, 260, 261, 263, 265, 267),
    "TasmanianDevil": (155, 157, 159, 161, 163, 164, 165, 166, 167, 170, 171, 172),
}

# Ranges contain literal progress transforms only. The named pose selects
# the appropriate release branch. Use the original denominator as duration.
POSE_LINES = {
    "GrizzlyBear": {
        "sitting": ((216, 223),),
        "standing": ((253, 263),),
    },
    "Raccoon": {
        "sitting": ((148, 159),),
        "begging": ((141, 146), (161, 167), (183, 184)),
        "washing": ((192, 202),),
    },
    "Kangaroo": {
        "sit": ((256, 266),),
        "stand": ((267, 276),),
    },
    "Anteater": {"standing": ((174, 187),)},
    "SnowLeopard": {
        "sneaking": ((183, 195),),
        "tackling": ((196, 207),),
        "sitting": ((209, 217), (218, 220)),
        "sleeping": ((209, 217), (221, 231)),
    },
    "Elephant": {"sit": ((345, 359),)},
    "Tiger": {
        "sitting": ((271, 274), (276, 284)),
        "sleeping": ((286, 297),),
        "holding": ((312, 321),),
    },
    "TasmanianDevil": {
        "sitting": ((128, 139),),
        "basking": ((140, 153),),
    },
}

ALIASES = {
    "Kangaroo": {"eat_grass": "eat"},
    "Anteater": {"slash_l": "slash_left", "slash_r": "slash_right"},
    "SnowLeopard": {"attack_l": "attack_left", "attack_r": "attack_right"},
    "Elephant": {"charge_prepare": "charge"},
    "Tiger": {"paw_l": "attack_left", "paw_r": "attack_right", "leap": "leaping"},
}

ANIMATIONS = {
    "GrizzlyBear": {"maul", "swipe_l", "swipe_r", "sniff"},
    "Bison": {"prepare_charge", "eat", "attack"},
    "BisonBaby": {"eat"},
    "Raccoon": {"attack"},
    "Kangaroo": {"eat_grass", "kick", "punch_l", "punch_r"},
    "Anteater": {"slash_l", "slash_r"},
    "SnowLeopard": {"attack_l", "attack_r"},
    "Elephant": {"trumpet_0", "trumpet_1", "charge_prepare", "stomp",
                 "fling", "eat", "breakleaves"},
    "Tiger": {"paw_l", "paw_r", "tail_flick", "leap"},
    "TasmanianDevil": {"attack", "howl"},
}


def _exact(text, old, new, count=1):
    if text.count(old) != count:
        raise ValueError(f"unexpected reviewed Java construct: {old}")
    return text.replace(old, new)


def normalize(text, cls):
    """Normalize only known syntax before calling the shared model_data."""
    if cls == "Raccoon":
        text = _exact(text, "super();", "")
    if cls in ("SnowLeopard", "TasmanianDevil"):
        text, count = re.subn(
            r'(\w+) = new AdvancedModelBox\(this\);',
            r'\1 = new AdvancedModelBox(this, "\1");', text)
        if count != (13 if cls == "SnowLeopard" else 10):
            raise ValueError(f"unexpected unnamed joint count for {cls}")
    if cls == "SnowLeopard":
        text = _exact(text, "animator = new ModelAnimator();",
                      "animator = ModelAnimator.create();")
    if cls == "Elephant":
        # RenderElephant constructs ModelElephant(0).
        text = _exact(text, "public ModelElephant(float f)", "public ModelElephant()")
        text, count = re.subn(r', f, (true|false)\);', r', 0.0F, \1);', text)
        if count != 21:
            raise ValueError("unexpected elephant inflation arguments")
    if cls == "Anteater":
        # The native non-ant melee path raises the animal before slashing.
        # Use the standing endpoint of the two Java progress expressions.
        method = re.search(r"public void animate\([^)]*\)\s*\{([^{}]*)\}", text)
        if not method:
            raise ValueError("missing Anteater.animate")
        body = method[1]
        body, count = re.subn(
            r"(?m)^[ \t]*float (?:partialTick|standProgress|inverStandProgress) = [^;]+;",
            "", body)
        if count != 3:
            raise ValueError("unexpected Anteater animation inputs")
        body = _exact(body, "Maths.rad(-10) + Maths.rad(-70) * inverStandProgress",
                      "Maths.rad(-10)", 2)
        body = _exact(body, "Maths.rad(65) * standProgress", "Maths.rad(65)")
        body = _exact(body, "Maths.rad(-65) * standProgress", "Maths.rad(-65)")
        text = text[:method.start(1)] + body + text[method.end(1):]
    # Citadel resetKeyframe closes its own frame. Two models also issue
    # a redundant endKeyframe after that reset.
    text, redundant = re.subn(
        r"(animator\.resetKeyframe\(\d+\);)\s*animator\.endKeyframe\(\);",
        r"\1", text)
    if redundant != {"GrizzlyBear": 2, "TasmanianDevil": 1}.get(cls, 0):
        raise ValueError(f"unexpected reset boundaries for {cls}")
    # Holding a frame is equivalent to repeating its exact endpoint.
    pattern = re.compile(
        r"(animator\.startKeyframe\(\d+\);"
        r"((?:(?!animator\.endKeyframe\(\);).)*)"
        r"animator\.endKeyframe\(\);)\s*animator\.setStaticKeyframe\((\d+)\);",
        re.S)
    text, held = pattern.subn(
        lambda m: m[1] + "\nanimator.startKeyframe(" + m[3] + ");"
        + m[2] + "animator.endKeyframe();", text)
    expected = {"Kangaroo": 1, "Elephant": 6, "Tiger": 1, "TasmanianDevil": 1}
    if held != expected.get(cls, 0):
        raise ValueError(f"unexpected static keyframes for {cls}")
    return text


def _literal(expr, constants):
    # No eval, Java execution, arbitrary expressions or function calls.
    factors = expr.strip().split("*")
    if len(factors) > 2:
        raise ValueError(f"unsupported numeric product: {expr}")
    result = 1.0
    for item in factors:
        item = item.strip()
        sign = -1 if item.startswith("-") else 1
        token = item.removeprefix("-")
        if token in constants:
            value = constants[token]
        elif re.fullmatch(r"(?:\d+(?:\.\d*)?|\.\d+)[fFdD]?", token):
            value = float(token.rstrip("fFdD"))
        else:
            raise ValueError(f"unsupported numeric token: {token}")
        result *= sign * value
    if not math.isfinite(result):
        raise ValueError("nonfinite motion input")
    return result


def motion(text, cls, parts):
    lines = text.splitlines()
    constants = {}
    for key, value in re.findall(
        r"\bfloat (walkSpeed|walkDegree|idleSpeed|idleDegree)\s*=\s*([0-9.]+[Ff]?)\s*;",
        text,
    ):
        scalar = _literal(value, {})
        if key in constants and constants[key] != scalar:
            raise ValueError(f"ambiguous motion constant: {key}")
        constants[key] = scalar

    rows = []
    used = set()
    names = {p["name"] for p in parts}

    def add(part, axis, clock, freq, amp, phase, bias, inverted):
        key = part, axis, clock
        if part not in names or key in used:
            raise ValueError(f"missing or duplicate motion channel: {key}")
        if amp < 0:
            # Preserve the original signed bias when moving a negative
            # amplitude into the Companion's whole-channel inversion.
            amp, bias, inverted = -amp, -bias, not inverted
        if not (0 <= freq <= 32 and 0 <= amp <= 16 and abs(phase) <= 32
                and abs(bias) <= 16):
            raise ValueError(f"motion channel outside Companion bounds: {key}")
        if axis == "bounce_y" and (inverted or phase or bias):
            raise ValueError("unsupported bounce parameters")
        used.add(key)
        rows.append(dict(part=part, axis=axis, clock=clock, frequency=freq,
                         amplitude=amp, phase=phase, bias=bias, inverted=inverted))

    for line_number in MOTION_LINES[cls]:
        line = lines[line_number - 1].strip()
        match = re.fullmatch(r"this\.(walk|swing|flap|bob)\(([^;]+)\);", line)
        if not match:
            raise ValueError(f"{cls}:{line_number}: unsupported reviewed motion")
        operation, arguments = match.groups()
        args = [arg.strip() for arg in arguments.split(",")]
        if operation == "bob":
            if len(args) != 6 or args[3] != "true":
                raise ValueError("only Citadel negative bounce is supported")
            part, speed, degree, _, time, amount = args
            axis, phase, bias, inverted = "bounce_y", 0., 0., False
        else:
            if len(args) != 8 or args[3] not in ("true", "false"):
                raise ValueError("unexpected rotation call")
            part, speed, degree, inv, offset, weight, time, amount = args
            axis = {"walk": "pitch", "swing": "yaw", "flap": "roll"}[operation]
            phase, bias, inverted = _literal(offset, constants), _literal(weight, constants), inv == "true"
        clock = {("ageInTicks", "1"): "entity",
                 ("limbSwing", "limbSwingAmount"): "stride"}.get((time, amount))
        if not clock:
            raise ValueError(f"unsupported motion clock: {time}, {amount}")
        add(part, axis, clock, _literal(speed, constants), _literal(degree, constants),
            phase, bias, inverted)

    if cls == "SnowLeopard":
        # Source lines 167–168 sum two phase-offset head pitches.
        # cos(x) - cos(x+.5) = 2 sin(.25) cos(x+.25-pi/2).
        if not all("this.walk(head," in lines[i - 1] for i in (167, 168)):
            raise ValueError("missing Snow Leopard idle pair")
        add("head", "pitch", "entity", .03, .2 * math.sin(.25),
            .25 - math.pi / 2, 0., False)
    if not 1 <= len(rows) <= 64:
        raise ValueError("invalid number of motion channels")
    return rows


def progress(text, ranges, parts, vector, side=1):
    lines = text.splitlines()
    names = {p["name"] for p in parts}
    transforms = []
    durations = set()
    for first, last in ranges:
        for number in range(first, last + 1):
            line = lines[number - 1].strip()
            line = re.sub(r"tailAngle\s*\*\s*(-?\d+)",
                          lambda m: str(side * int(m[1])), line)
            line = re.sub(r"\btailAngle\b", str(side), line)
            match = re.fullmatch(
                r"progress(Rotation|Position)Prev\((\w+),\s*([^,]+),\s*(.+),\s*(\d+)[Ff]?\);",
                line)
            if not match or match[2] not in names:
                raise ValueError(f"unsupported progress transform at line {number}: {line}")
            durations.add(int(match[5]))
            transforms.append({
                "operation": "rotate" if match[1] == "Rotation" else "move",
                "part": match[2], "value": vector(match[4]),
            })
    if len(durations) != 1 or not transforms:
        raise ValueError("ambiguous progress duration")
    return {"ticks": durations.pop(), "transforms": transforms}


def original(text, cls, stems, model_data, vector, part_count, box_count):
    data = model_data(normalize(text, cls), cls, stems)
    parts = data["parts"]
    names = {part["name"] for part in parts}
    if (len(parts) != part_count or len(names) != part_count
            or sum(len(p["cubes"]) for p in parts) != box_count
            or [p["name"] for p in parts if "parent" not in p] != ["root"]
            or set(data["keyframes"]) != ANIMATIONS[cls]):
        raise ValueError(f"incomplete or unexpected {cls} geometry or animation")
    by_name = {part["name"]: part for part in parts}
    if by_name["root"]["pivot"] != [0, 24, 0]:
        raise ValueError(f"unexpected {cls} root pivot")
    data["cycles"] = motion(text, cls, parts)
    for old, new in ALIASES.get(cls, {}).items():
        if new in data["keyframes"]:
            raise ValueError(f"pose collision: {new}")
        data["keyframes"][new] = data["keyframes"].pop(old)

    if cls == "Raccoon":
        # These normalProgress transforms are always applied, including
        # during posed motion. The tail uses the stationary endpoint.
        normal = progress(text, ((168, 179),), parts, vector)
        for transform in normal["transforms"]:
            part = by_name[transform["part"]]
            key = "rotation" if transform["operation"] == "rotate" else "pivot"
            part[key] = [a + b for a, b in zip(part[key], transform["value"], strict=True)]
    if cls == "Anteater":
        # At feedProgress=0 the original tongue is retracted by 12 pixels.
        by_name["tongue1"]["pivot"][2] += 12

    held = []
    for pose, ranges in POSE_LINES.get(cls, {}).items():
        if pose in data["keyframes"]:
            raise ValueError(f"duplicate held pose: {pose}")
        data["keyframes"][pose] = [progress(text, ranges, parts, vector)]
        held.append(pose)
        if cls in ("Tiger", "SnowLeopard") and pose in ("sitting", "sleeping"):
            odd_ranges = ((299, 310),) if cls == "Tiger" and pose == "sleeping" else ranges
            odd = pose + "_odd"
            data["keyframes"][odd] = [progress(text, odd_ranges, parts, vector, -1)]
            held.append(odd)
    if cls == "TasmanianDevil":
        howl = data["keyframes"]["howl"]
        if [frame["ticks"] for frame in howl] != [10, 20, 5, 5]:
            raise ValueError("unexpected Tasmanian Devil howl timing")
        data["keyframes"]["howl_recover"] = [
            {"ticks": 1, "transforms": howl[2]["transforms"]},
            {"ticks": 5, "transforms": []},
        ]
    if cls == "GrizzlyBear":
        data["keyframes"]["eating"] = data["keyframes"]["sitting"]
        held.append("eating")
    if cls == "Anteater":
        # The melee goal uses the standing endpoint while attacking.
        stand = data["keyframes"]["standing"][0]["transforms"]
        for key in ("slash_left", "slash_right"):
            for frame in data["keyframes"][key]:
                frame["transforms"] = stand + frame["transforms"]
            held.append(key)
    if held:
        data["hold_final_poses"] = held
    return data


def combine_calf(adult, calf):
    """Preserve the separate calf's hierarchy, UV ratios and local geometry."""
    if adult["texture_size"] != [128, 128] or calf["texture_size"] != [64, 64]:
        raise ValueError("unexpected Bison atlas dimensions")
    if len(adult["cycles"]) + len(calf["cycles"]) > 64:
        raise ValueError("Bison cycle budget exceeded")
    for part in calf["parts"]:
        part["name"] = "calf_" + part["name"]
        if "parent" in part:
            part["parent"] = "calf_" + part["parent"]
            part["pivot"] = [2 * n for n in part["pivot"]]
        for box in part["cubes"]:
            for field in ("uv", "origin", "size"):
                box[field] = [2 * n for n in box[field]]
            box["inflate"] *= 2
        adult["parts"].append(part)
    for channel in calf["cycles"]:
        channel["part"] = "calf_" + channel["part"]
        if channel["axis"] == "bounce_y":
            channel["amplitude"] *= 2
        adult["cycles"].append(channel)
    for key, frames in calf["keyframes"].items():
        for frame in frames:
            for transform in frame["transforms"]:
                transform["part"] = "calf_" + transform["part"]
                if transform["operation"] == "move":
                    transform["value"] = [2 * n for n in transform["value"]]
        adult["keyframes"]["calf_" + key] = frames
    adult["baby_bone_scales"] = {"calf_root": [.5] * 3}
    adult["variant_hidden"] = {
        "base": ["calf_root"], "sheared": ["calf_root"], "calf": ["root"],
    }


def descriptor(kind, text, calf_text, model_data, vector):
    rig = PROFILES[kind]
    stems = tuple(stem for _, stem, _ in rig["textures"])
    data = original(text, rig["class"], stems, model_data, vector,
                    rig["parts"], rig["boxes"])
    paths = {
        label: path
        for (label, _, _), path in zip(rig["textures"], data["textures"], strict=True)
    }
    data["shadow_radius"] = rig["shadow"]
    if "scale" in rig:
        data["scale"] = rig["scale"]
    if kind != "bison":
        data["baby_bone_scales"] = {
            "root": [rig.get("young", .5)] * 3,
            "head": [rig["head"]] * 3,
        }

    overlays = set()
    if kind == "bison":
        if not calf_text:
            raise ValueError("the separate ModelBisonBaby source is required")
        calf = original(calf_text, "BisonBaby", ("bison_baby",),
                        model_data, vector, 11, 10)
        combine_calf(data, calf)
        overlays = {"snowy", "calf_snowy"}
    elif kind == "grizzly_bear":
        data["hidden"] = ["hat", "microphone"]
        overlays = {"snowy", "honeyed"}
    elif kind == "snow_leopard":
        data["hidden"] = ["bubble"]
    elif kind == "elephant":
        data["hidden"] = ["cabin", "left_chest", "right_chest"]
        data["variant_hidden"] = {
            "base": ["left_megatusk", "right_megatusk"],
            "tusked": ["left_tusk", "right_tusk"],
            "calf": ["left_megatusk", "right_megatusk", "left_tusk", "right_tusk"],
        }
        data["baby_bone_scales"].update({"tail": [1.5] * 3, "trunk1": [.75] * 3})

    if overlays:
        data["overlay_textures"] = {key: paths[key] for key in sorted(overlays)}
        data["overlay_mode"] = "cutout"
    data["variant_textures"] = {
        label: path for label, path in paths.items() if label not in overlays
    }
    if kind == "elephant":
        data["variant_textures"]["calf"] = paths["base"]
    names = {p["name"] for p in data["parts"]}
    required = set(data.get("hidden", ())) | set(data.get("baby_bone_scales", {}))
    for hidden in data.get("variant_hidden", {}).values():
        required.update(hidden)
    if not required <= names or len(names) != len(data["parts"]):
        raise ValueError(f"invalid final part references in {kind}")
    for frames in data["keyframes"].values():
        if not frames or not 0 < sum(f["ticks"] for f in frames) <= 12000:
            raise ValueError(f"invalid final frame duration in {kind}")
        for frame in frames:
            if not 1 <= frame["ticks"] <= 1200 or any(
                t["part"] not in names for t in frame["transforms"]
            ):
                raise ValueError(f"invalid final animation reference in {kind}")
    return data


def checked_input(root, relative, limit):
    root = root.resolve(strict=True)
    path = (root / relative).resolve(strict=True)
    if not path.is_relative_to(root):
        raise ValueError(f"release input escapes source root: {relative}")
    info = path.stat()
    if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
        raise ValueError(f"invalid or oversized release input: {relative}")
    return path


def stage_one(kind, root, output, api, archive=None, all_assets=False, destination=None):
    rig = PROFILES[kind]
    root = root.resolve(strict=True)
    cls = rig["class"]
    models = api["SOURCE_MODELS"]
    prefix = api["PREFIX"]
    model = checked_input(root, models / f"Model{cls}.java", 1 << 20)
    renderer = checked_input(root, models.parent / "render" / f"Render{cls}.java", 1 << 20)
    inputs = [model, renderer]
    text = api["checked_java"](model, rig["model"])
    api["checked_java"](renderer, rig["renderer"])
    calf_text = None
    if kind == "bison":
        calf = checked_input(root, models / "ModelBisonBaby.java", 1 << 20)
        inputs.append(calf)
        calf_text = api["checked_java"](calf, CALF_MODEL)
    data = descriptor(kind, text, calf_text, api["model_data"], api["vector"])
    target = prefix + f"moddedmc/mob_models/{kind}.json"
    pending = {}
    for _, stem, digest in rig["textures"]:
        name = prefix + f"textures/entity/{stem}.png"
        if archive is None:
            texture = checked_input(root, Path("src/main/resources") / name, api["MAX_ASSET"])
            inputs.append(texture)
            with texture.open("rb") as stream:
                raw = stream.read(api["MAX_ASSET"] + 1)
        else:
            raw = api["read_asset"](archive, name)
        if len(raw) > api["MAX_ASSET"] or api["git_blob_id"](raw) != digest:
            raise ValueError(f"wrong release texture: {name}")
        if name in pending:
            raise ValueError(f"duplicate mammal texture: {name}")
        pending[name] = raw
    if destination is not None and destination.resolve() in inputs:
        raise ValueError("output must not replace supplied mammal source or texture")
    existing = output.namelist()
    if target in existing:
        raise ValueError(f"duplicate mammal descriptor: {target}")
    for name, raw in pending.items():
        if all_assets:
            if existing.count(name) != 1 or output.read(name) != raw:
                raise ValueError(f"missing or altered staged mammal texture: {name}")
        elif name in existing:
            raise ValueError(f"duplicate staged mammal texture: {name}")
    encoded = json.dumps(data, separators=(",", ":"), allow_nan=False)
    if not all_assets:
        for name, raw in pending.items():
            output.writestr(name, raw, compress_type=ZIP_STORED)
    output.writestr(target, encoded)


def stage_archive(archive, output, names, root, all_assets, api):
    for kind, rig in PROFILES.items():
        cls = rig["class"]
        models = root / api["SOURCE_MODELS"]
        java = [models / f"Model{cls}.java",
                models.parent / "render" / f"Render{cls}.java"]
        if kind == "bison":
            java.append(models / "ModelBisonBaby.java")
        pngs = [api["PREFIX"] + f"textures/entity/{stem}.png"
                for _, stem, _ in rig["textures"]]
        # Preserve narrow synthetic fixtures, but reject every partial species.
        if not any(path.exists() or path.is_symlink() for path in java) and not any(
            path in names for path in pngs
        ):
            continue
        stage_one(kind, root, output, api, archive, all_assets)


def stage_only(root, destination, kind, api):
    if kind not in PROFILES:
        raise ValueError("unreviewed mammal")
    root = root.resolve(strict=True)
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(
        dir=destination.parent, prefix=destination.name + ".", delete=False
    ) as temp:
        scratch = Path(temp.name)
    try:
        with ZipFile(scratch, "w", compression=ZIP_DEFLATED) as output:
            stage_one(kind, root, output, api, destination=destination)
        os.replace(scratch, destination)
    finally:
        scratch.unlink(missing_ok=True)
