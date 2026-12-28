"""Reviewed Alex's Mobs 1.22.9 Citadel rigs. Original art stays in private packs."""

import re


def _rig(cls, model, renderer, shadow, scale, textures):
    return {
        "class": cls,
        "model": model,
        "renderer": renderer,
        "shadow": shadow,
        "scale": scale,
        "textures": tuple(textures),
    }


RIGS = {
    "capuchin_monkey": _rig(
        "CapuchinMonkey",
        "235861a3e1501943813f278a7af8ae9b359aa7ad",
        "2d6abd98516aced160ada49aae1ffd85ee6d0549",
        0.25, 0.8, (
            ("0", "capuchin_monkey_0", "9d5c627a1eb5195048850fb868312912da3b4b89"),
            ("1", "capuchin_monkey_1", "e58bb6e216848c8a738141f6251c51c44fc239de"),
            ("2", "capuchin_monkey_2", "18b891caf86bc32d4d02147e41320c4a14166e5d"),
            ("3", "capuchin_monkey_3", "c9c6aba345957438b56ede314fb72791145b47cd"),
        )),
    "gorilla": _rig(
        "Gorilla",
        "4d5b670cba21bb05a0406c97d607df482a401c13",
        "dcb7e28ed0f7e3efee09e0c72ceab32c857dc8bc",
        0.7, 1.0, (
            ("base", "gorilla", "7149d550bea81e16e3f4f27a91147b2e06d74b43"),
            ("silverback", "gorilla_silverback", "7a25a2b1fcc5bd2e331a06b6b271868d0216634d"),
            ("dk", "gorilla_dk", "b9fa625743b018ff141b782c85fc63d5d38557d6"),
            ("funky", "gorilla_funky", "0dd455817761ba26cc5f31f448e65b6e462049e0"),
        )),
    "gelada_monkey": _rig(
        "GeladaMonkey",
        "54cabc6ee5e44ca5bd72b23b83b492e7ecabca16",
        "d24c5e16b243a750487c2bd3c6a9e9ba455bdfaa",
        0.45, 1.0, (
            ("base", "gelada_monkey", "3f76b5707793a4fc74e0f4d858ef4590e5c0cb1f"),
            ("angry", "gelada_monkey_angry", "1fcb767c663a1a3a3f9faca4f7da0ff606128781"),
            ("leader", "gelada_monkey_leader", "b165978bd45ebd773b34763a16e5def8e492beff"),
            ("leader_angry", "gelada_monkey_leader_angry", "e070985ea645b0105dcf6e6b18e0ccb3e7df8f78"),
        )),
    "rhinoceros": _rig(
        "Rhinoceros",
        "83816c9b9651a571fda51e6da61c24d8c89ed2fa",
        "2bcd3953a75596c45894d411de0ae7667e3f85ff",
        0.9, 1.1, (
            ("base", "rhinoceros", "65aaaa266a9447b9410cd67e78ce33c819ae97f3"),
            ("angry", "rhinoceros_angry", "dd4a5358cd6ae0ce224331c76901a072ffeccdcd"),
            ("potion", "rhinoceros_potion", "902cbc6e12c8c1f897c7185cfec41815529797eb"),
        )),
    "dropbear": _rig(
        "DropBear",
        "1770ed074a96621d418330ce22ba11e9f0318ba8",
        "d94566284b608a794286d606878497d2730c989e",
        0.7, 1.0, (
            ("base", "dropbear", "c4dbcc6a642c32f87ef8296f8b73f32c4c48a8d7"),
            ("eyes", "dropbear_eyes", "66775f7a214dfeb6129e634c1ad47043984d5cca"),
        )),
    "farseer": _rig(
        "Farseer",
        "e3d4f00380db5841df8ecfd3877d6e07d2274fd2",
        "7917e2d284256cad1db1ddf2d8868f2c6e3d53a2",
        0.9, 1.0, (
            ("base", "farseer/farseer", "52ba547935d581b2a0bb1d7c1e6f8927a8657e3a"),
            ("angry", "farseer/farseer_angry", "c028617d15c96b722b010b09a7e60126ec30e0a1"),
            ("claws", "farseer/farseer_claws", "710ac298b651b3a1bb4959a8d3420656de63a2a9"),
            ("eye", "farseer/farseer_eye", "3cd7a4db0e635be4b96ac896abbc3ba4a9b14e44"),
            ("scars", "farseer/farseer_scars", "bde6c09809e6d9ebacc9798f7c5ddfed059a872b"),
            ("portal_0", "farseer/portal_0", "5193cddfbd1f291700db8d7bfb6e111484088bb1"),
            ("portal_1", "farseer/portal_1", "b72b60facc6d12f3da63752abe2220f4ff05dd08"),
            ("portal_2", "farseer/portal_2", "ff95c9d5fc41024c3d0b24df3a3f8cbc21d1dae1"),
            ("portal_3", "farseer/portal_3", "6fcbb1af93597d8f98dce0f92ff0975af2fa2b86"),
        )),
    "bunfungus": _rig(
        "Bunfungus",
        "e254d9b2f05b55f5cc57cbcfdae152bad99f8f4f",
        "c075da118e5865d3c44dc9ce72287d11f426febf",
        0.6, 1.0, (
            ("base", "bunfungus", "02d04520d04f70173e69cd14aaacf43c2c8d1f26"),
            ("sleeping", "bunfungus_sleeping", "70313197783e696ca78d9811dbebdd850591e97c"),
        )),
    "jerboa": _rig(
        "Jerboa",
        "3f037d6c0117af381f03c5e1a27de5d4fcc10d1c",
        "a9b39b4b853234072f435dd2591fb218d6efb0fa",
        0.1, 0.8, (
            ("base", "jerboa", "4e8948d730b03edce411aaa30efc412558cf2b3d"),
            ("sleeping", "jerboa_sleeping", "0474609396cccf9b33a6399ae2821a383a0d5a52"),
        )),
}

# Counts are for the original constructor, before additional material passes.
GEOMETRY = {
    "capuchin_monkey": (12, 10, 64),
    "gorilla": (10, 11, 128),
    "gelada_monkey": (11, 13, 128),
    "rhinoceros": (11, 12, 128),
    "dropbear": (14, 15, 128),
    "farseer": (37, 32, 128),
    "bunfungus": (18, 15, 256),
    "jerboa": (9, 8, 64),
}

ANIMATIONS = {
    "capuchin_monkey": {"throw": 11, "scratch": 17, "head_tilt": 19},
    "gorilla": {"breakblock_r": 18, "breakblock_l": 18, "pound_chest": 40, "attack": 18},
    "gelada_monkey": {"swipe_left": 13, "swipe_right": 13, "chest": 35, "groom": 35},
    "rhinoceros": {"flick_ears": 19, "eat_grass": 35, "fling": 15, "slash": 30},
    "dropbear": {"bite": 9, "swipe_l": 15, "swipe_r": 15, "jumpup": 20},
    "farseer": {"emerge": 50},
    "bunfungus": {"eat": 20, "belly": 12, "slam": 15},
    "jerboa": {},
}

HELD = {
    "capuchin_monkey": {"sit": "sitProgress", "ride": "rideProgress"},
    "gorilla": {"sit": "sitProgress", "ride": "rideProgress", "stand": "standProgress"},
    "gelada_monkey": {"sitting": "sitProgress"},
    "bunfungus": {
        "sleeping": "sleepProgress", "begging": "interestedProgress",
        "jumping": "jumpProgress", "falling": "fallProgress",
    },
    "jerboa": {
        "sleeping": "sleepProgress", "begging": "begProgress",
        "jumping": "jumpProgress", "rebound": "reboundProgress",
    },
    "farseer": {"angry": "angryProgress"},
}


def _once(text, pattern, replacement):
    text, count = re.subn(pattern, replacement, text, flags=re.S)
    if count != 1:
        raise ValueError(f"unexpected reviewed model structure: {pattern}")
    return text


def prepare(kind, source):
    """Normalize only the pinned Java constructs absent from the shared extractor."""
    if kind == "farseer":
        source = _once(source, r"public ModelFarseer\(float scale\)",
                       "public ModelFarseer()")
        source, count = re.subn(r",\s*scale,\s*(true|false)\)", r", 0.0F, \1)", source)
        if count != 32:
            raise ValueError("unexpected Farseer base inflation count")
    elif kind == "gelada_monkey":
        helper = re.search(r"private void standPose\(\)\s*\{([^{}]*)\}", source)
        if helper is None or source.count("standPose();") != 4:
            raise ValueError("unexpected Gelada standPose helper")
        source = source.replace("standPose();", helper[1])
    elif kind == "bunfungus":
        source = _once(
            source, r"animator\.resetKeyframe\(4\);\s*animator\.endKeyframe\(\);",
            "animator.resetKeyframe(4);")

    # Citadel's static keyframe holds the preceding transform without resetting.
    # Repeat its target so interpolation has equal endpoints throughout the hold.
    def hold(match):
        duration, transforms, ticks = match.groups()
        duration, ticks = int(duration), int(ticks)
        if duration == 0:
            if kind != "farseer" or ticks != 10:
                raise ValueError("unsupported instantaneous keyframe")
            duration, ticks = 1, 9
        return (
            f"animator.startKeyframe({duration});{transforms}animator.endKeyframe();"
            f"\nanimator.startKeyframe({ticks});{transforms}animator.endKeyframe();"
        )

    source = re.sub(
        r"animator\.startKeyframe\((\d+)\);"
        r"((?:(?!animator\.endKeyframe\(\);).)*)"
        r"animator\.endKeyframe\(\);\s*animator\.setStaticKeyframe\((\d+)\);",
        hold, source, flags=re.S)
    if "animator.setStaticKeyframe(" in source:
        raise ValueError("unhandled static keyframe")
    return source


def _progress(source, variable, vector, names):
    transforms = []
    duration = None
    pattern = (
        r"progress(Rotation|Position)Prev\((\w+),\s*" + re.escape(variable)
        + r",\s*([^;]+),\s*(\d+(?:\.\d+)?)[Ff]?\s*\);"
    )
    for operation, part, values, maximum in re.findall(pattern, source):
        ticks = float(maximum)
        if part not in names or not ticks.is_integer() or not 1 <= ticks <= 1200:
            raise ValueError(f"invalid reviewed progress channel: {variable}")
        if duration is not None and duration != int(ticks):
            raise ValueError(f"inconsistent progress duration: {variable}")
        duration = int(ticks)
        transforms.append({
            "operation": "rotate" if operation == "Rotation" else "move",
            "part": part, "value": vector(values),
        })
    if not transforms:
        raise ValueError(f"missing reviewed progress channel: {variable}")
    return {"ticks": duration, "transforms": transforms}


def _cycles(kind, source, names):
    # Only literal multiplication and narrowly named Java constants are accepted.
    # The companion has no conditional gait switch. Use the normal walk branch.
    constants = {
        key: float(value)
        for key, value in re.findall(
            r"float\s+(\w+(?:Speed|Degree))\s*=\s*(-?\d+(?:\.\d+)?)[Ff]?;",
            source)
    }
    if kind == "farseer":
        constants["idleDegree"] = 1.0

    def number(expression):
        result = 1.0
        for token in expression.split("*"):
            token = token.strip()
            sign = -1 if token.startswith("-") else 1
            token = token.removeprefix("-")
            if token in constants:
                value = constants[token]
            elif re.fullmatch(r"\d+(?:\.\d+)?[Ff]?", token):
                value = float(token.rstrip("Ff"))
            else:
                raise ValueError(f"unsupported reviewed cycle expression: {expression}")
            result *= sign * value
        return result

    rows = []
    seen = set()
    for method, args in re.findall(r"this\.(walk|flap|swing|bob)\(([^;]+)\);", source):
        fields = [arg.strip() for arg in args.split(",")]
        if method == "bob":
            part, speed, degree, inverted, time, amount = fields
            # BOUNCE_Y is the negative absolute sine, equivalent to bob(..., true).
            if inverted != "true" or number(degree) < 0:
                continue
            axis, inverted, phase, bias = "bounce_y", "false", "0", "0"
        else:
            part, speed, degree, inverted, phase, bias, time, amount = fields
            axis = {"walk": "pitch", "flap": "roll", "swing": "yaw"}[method]
        if speed.startswith(("runSpeed", "eatSpeed")):
            continue
        if time == "ageInTicks" and amount in ("1", "1F"):
            clock = "entity"
        elif time == "limbSwing" and amount == "limbSwingAmount":
            clock = "stride"
        else:
            continue
        if part not in names or inverted not in ("true", "false"):
            raise ValueError(f"invalid reviewed motion: {part}")
        key = part, axis, clock
        if key in seen:
            raise ValueError(f"duplicate reviewed motion: {key}")
        seen.add(key)
        amplitude, offset = number(degree), number(bias)
        inverse = inverted == "true"
        if amplitude < 0:
            amplitude, offset, inverse = -amplitude, -offset, not inverse
        rows.append({
            "part": part, "axis": axis, "clock": clock,
            "frequency": number(speed), "amplitude": amplitude,
            "phase": number(phase), "bias": offset, "inverted": inverse,
        })
    if not rows or len(rows) > 64:
        raise ValueError(f"invalid reviewed cycle count: {kind}")
    return rows


def _farseer_layers(data, textures):
    # A zero-offset child follows exactly the current transform of its source
    # joint, even when that joint is animated. Separate cube inflation matches
    # the two additional ModelFarseer constructors in RenderFarseer.
    original = list(data["parts"])
    data["base_parts"] = [part["name"] for part in original]
    data["materials"] = {}
    layers = {}
    for key, inflation in (("eye", 0.1), ("scars", 0.05)):
        parts = []
        for parent in original:
            if not parent["cubes"]:
                continue
            name = f"{key}_{parent['name']}"
            parts.append(name)
            data["parts"].append({
                "name": name, "parent": parent["name"],
                "pivot": [0, 0, 0], "rotation": [0, 0, 0],
                "cubes": [dict(cube, inflate=inflation) for cube in parent["cubes"]],
            })
        layers[key] = parts
        data["materials"][key] = {
            "texture": textures[key], "mode": "translucent", "parts": parts,
        }
    data["variant_hidden"] = {
        "normal": layers["eye"] + layers["scars"],
        "angry": layers["scars"],
        "scarred": layers["eye"],
        "angry_scarred": [],
    }
    data["variant_textures"] = {
        "normal": textures["base"], "angry": textures["angry"],
        "scarred": textures["base"], "angry_scarred": textures["angry"],
    }
    data["overlay_textures"] = {"claws": textures["claws"]}
    data["overlay_mode"] = "cutout"
    # Portal frames are packed for a future camera-facing pass. Applying them
    # to the mob's UV coordinates would incorrectly retexture its body.


def bind(kind, data, source, vector):
    rig = RIGS[kind]
    parts = data["parts"]
    names = {part["name"] for part in parts}
    count, cubes, size = GEOMETRY[kind]
    if (len(parts) != count or sum(len(p["cubes"]) for p in parts) != cubes
            or data["texture_size"] != [size, size]
            or [p["name"] for p in parts if "parent" not in p] != ["root"]):
        raise ValueError(f"reviewed constructor geometry changed: {kind}")
    if next(p["pivot"] for p in parts if p["name"] == "root") != [0, 24, 0]:
        raise ValueError(f"unexpected root pivot: {kind}")

    textures = {
        key: path for (key, _, _), path in zip(rig["textures"], data["textures"], strict=True)
    }
    data["scale"] = rig["scale"]
    data["shadow_radius"] = rig["shadow"]
    data["variant_textures"] = {
        label: path for label, path in textures.items()
        if label not in {"base", "potion", "eyes", "claws", "eye", "scars"}
        and not label.startswith("portal_")
    }

    frames = data["keyframes"]
    aliases = {
        "capuchin_monkey": {"headtilt": "head_tilt"},
        "gorilla": {"poundchest": "pound_chest"},
        "gelada_monkey": {"swipe_l": "swipe_left", "swipe_r": "swipe_right"},
    }
    for old, new in aliases.get(kind, {}).items():
        frames[new] = frames.pop(old)
    durations = {name: sum(frame["ticks"] for frame in seq) for name, seq in frames.items()}
    if durations != ANIMATIONS[kind]:
        raise ValueError(f"reviewed animation durations changed: {kind}: {durations}")
    if any(f["ticks"] <= 0 for seq in frames.values() for f in seq):
        raise ValueError("zero-duration native frame")

    for pose, variable in HELD.get(kind, {}).items():
        frames[pose] = [_progress(source, variable, vector, names)]
    if kind in HELD:
        data["hold_final_poses"] = list(HELD[kind])

    if kind == "gorilla":
        # EntityGorilla stands during its chest pound and attack.
        stand = frames["stand"][0]["transforms"]
        for pose in ("pound_chest", "attack"):
            elapsed = 0
            for frame in frames[pose]:
                elapsed += frame["ticks"]
                if pose == "attack":
                    weight = min(elapsed / 10, max(0, (20 - elapsed) / 10))
                else:
                    weight = min(elapsed / 10, 1)
                if weight:
                    frame["transforms"].extend(
                        dict(t, value=[v * weight for v in t["value"]]) for t in stand
                    )

    data["cycles"] = _cycles(kind, source, names)
    baby = {
        "capuchin_monkey": {"root": [0.5] * 3, "head": [1.75] * 3},
        "gorilla": {"root": [0.5] * 3, "head": [1.35] * 3},
        "gelada_monkey": {
            "root": [0.5] * 3, "head": [1.3] * 3, "neck": [1.25] * 3,
        },
        "rhinoceros": {
            "root": [0.5] * 3, "head": [1.35] * 3,
            **{part: [1, 1.3, 1] for part in ("leftArm", "rightArm", "leftLeg", "rightLeg")},
        },
        "jerboa": {"root": [0.65] * 3},
    }.get(kind)
    if baby:
        if not baby.keys() <= names:
            raise ValueError(f"missing baby bone: {kind}")
        data["baby_bone_scales"] = baby

    if kind == "rhinoceros":
        data["overlay_textures"] = {"potion": textures["potion"]}
        data["overlay_mode"] = "cutout"
    elif kind == "dropbear":
        data["materials"] = {
            "eyes": {"texture": textures["eyes"], "mode": "emissive",
                     "parts": [part["name"] for part in parts]},
        }
    elif kind == "farseer":
        _farseer_layers(data, textures)
