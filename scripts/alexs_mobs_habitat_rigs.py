"""Source-verified habitat rigs for Alex's Mobs 1.22.9, commit 4733c6f9.

Only numeric descriptors are produced. The supplied Java is never executed.
"""
from functools import wraps
import json
import math
import re
from zipfile import ZIP_STORED

RECORDS = {'warped_toad': ('WarpedToad',
                 '1a4f3a4261f25dd0806c4d1b710911a80c4e1b9b',
                 '2ba70d4c7120e25e0bc228ce010968097e7292fd',
                 '4c2c30cd66698dd09e12f151fd7986081abe549e',
                 0.85,
                 1.25,
                 17,
                 21,
                 (('base', 'warped_toad', '0c7d59fe5bf9104ba033ca79871befc026f16ba8'),
                  ('blink', 'warped_toad_blink', '4c0b99a5047f2eb9874fcf1eda943cc6a50d2ad8'),
                  ('pepe', 'warped_toad_pepe', '9a1ef90d72547ec3ab2e9fbb9a2ef14cda82fd88'),
                  ('pepe_blink', 'warped_toad_pepe_blink', 'd2fb5476ed40f7b8b259f4987afdc4dfffc1aa70'),
                  ('glow', 'warped_toad_glow', '435496c5ce1834be407fdbb8e3ddc8cc806d5580'),
                  ('glow_blink', 'warped_toad_glow_blink', '837bdd9aa585837be44c424f900d988487c60c0d')),
                 (('LayerWarpedToadGlow', '251ff4608591be0d8ecd939f8a4a18c48bca0675'),)),
 'spectre': ('Spectre',
             '12245b6ecc79d68e865b03a079866b4a55146c86',
             '9622a5a2c57c9cdda3899cdded35eb195cbeb886',
             '1adbc7982cbb648f302097ff208246342b3d6153',
             0.5,
             1.3,
             8,
             5,
             (('base', 'spectre_bone', 'f7a8043261e22b1dea5ef6da7c6efa8e97a36351'),
              ('membrane', 'spectre', '8cb6e6d1603e834b5911dfdb07bb5f545cea4122'),
              ('glow', 'spectre_glow', '39f77138c451e76372053972caf1bb7ddd542a82'),
              ('lead', 'spectre_lead', '7f003ac218c02d26383b5ebfadf96b73730f6b52')),
             ()),
 'froststalker': ('Froststalker',
                  '1b77fda4c055a3b94dbd646bdf442cd0421dcd71',
                  '8f43b5051a4d3dd94e46d5cdbc31787d7dc72189',
                  '33f86e0c18a3f19c51ed4cb75b469b8d90821fd2',
                  0.4,
                  1.0,
                  14,
                  20,
                  (('base', 'froststalker', '2a5fac05ccc4ec0dcb6c8816ff55fc24e5eb37fd'),
                   ('nospikes', 'froststalker_nospikes', '91714eb631e8c4b37ec5b0f610c8787f8643ff68')),
                  ()),
 'tusklin': ('Tusklin',
             '37b817bc13fb5eb86286e88a36134f197f3ec04f',
             '204dfaf64970067e56a544e67a311c08ca99b535',
             '7b9c8d4445d65355e6ee5fc3b804c66043c7d739',
             1.0,
             1.0,
             14,
             16,
             (('base', 'tusklin', '81b898cbe31c66bdd3487f42fb4e07f10e51c43f'),
              ('saddle', 'tusklin_saddle', '2dd90e28ca57ca41a2ea2edebc89135b79865f84'),
              ('hooves', 'tusklin_hooves', '7a12b2edce14bbdddeab70e714d15e17748ef3bf')),
             (('LayerTusklinGear', '212b92cd89b0a67c0153091c4b8c01cf62ae1917'),)),
 'laviathan': ('Laviathan',
               '2345cfd291a6ac0f511b0e8edfe36e3db3edba07',
               'c3cb7d4373b1f71930ae3c62510c3a38a0395228',
               'bff88507860c48c9e33a6faa4f7a3993a77423a6',
               4.0,
               1.0,
               17,
               34,
               (('base', 'laviathan', 'c3dc43ee88eb5c7149d97334df1a60c0e4bad993'),
                ('glow', 'laviathan_glow', '0894c7ff0cbc7a487a349ce8bdd022f2e1883206'),
                ('obsidian', 'laviathan_obsidian', '6bcdb22f1134a42b3be31f38fbfa8f52677208df'),
                ('gear', 'laviathan_gear', '7630a038b5ae01f5701c062a73ff1469501655fa'),
                ('helmet', 'laviathan_helmet', 'fb6c8588f80e630253eb99a209c172d97bb0bf88')),
               ()),
 'cosmaw': ('Cosmaw',
            '96464fec524c29230de84bed8cd85dd32b54f271',
            '2a1043ff70f487cd3f0111a70ed80b86500342e3',
            '7339c9c6154bc61c08dac6609c06f7789380cf9d',
            0.9,
            1.0,
            18,
            20,
            (('base', 'cosmaw', 'a2e85f1a30850149a70ae53a5faed045f1f9830f'),
             ('glow', 'cosmaw_glow', '7c592f95c94857371a604e259dddf6c75e3db93b')),
            ())}


def manifest():
    return {
        kind: {
            "class": cls,
            "model": model,
            "renderer": renderer,
            "entity": entity,
            "shadow": shadow,
            "scale": scale,
            "part_count": part_count,
            "cube_count": cube_count,
            "textures": textures,
            "layers": layers,
        }
        for kind, (cls, model, renderer, entity, shadow, scale,
                   part_count, cube_count, textures, layers) in RECORDS.items()
    }


RIGS = manifest()


def expand_holds(source):
    """Express Citadel's static keyframe with a repeated target transform."""
    pattern = re.compile(
        r"animator\.startKeyframe\(\d+\);"
        r"(?P<body>(?:\s*animator\.(?:move|rotate)\([^;]+\);)*"
        r"\s*animator\.endKeyframe\(\);)"
        r"\s*animator\.setStaticKeyframe\((?P<ticks>\d+)\);"
    )

    def expand(match):
        first = match[0].split("animator.setStaticKeyframe", 1)[0]
        return first + "animator.startKeyframe(" + match["ticks"] + ");" + match["body"]

    result = pattern.sub(expand, source)
    if "animator.setStaticKeyframe(" in result:
        raise ValueError("unsupported static animation boundary")
    return result


def progress_targets(source, vector, names):
    # All admitted progress branches in the reviewed models use an endpoint
    # of five. Expressions outside this small numeric grammar are rejected.
    pattern = re.compile(
        r"progress(Rotation|Position)Prev\((\w+),\s*(\w+)Progress,"
        r"\s*([^;]+?),\s*5[fF]\);"
    )
    targets = {}
    for match in pattern.finditer(source):
        operation, part, progress, arguments = match.groups()
        if part not in names:
            raise ValueError(f"unknown progress joint {part}")
        targets.setdefault(progress, []).append({
            "operation": "rotate" if operation == "Rotation" else "move",
            "part": part,
            "value": vector(arguments),
        })
    return targets


def cycles(kind, names):
    rows = []

    def add(part, axis, frequency, amplitude, phase=0, bias=0,
            inverted=False, clock="entity"):
        if part not in names:
            raise ValueError(f"missing cycle joint {part}")
        # RigCycle requires a nonnegative amplitude. Negating the whole
        # channel also negates its signed bias.
        if amplitude < 0:
            amplitude = -amplitude
            inverted = not inverted
            bias = -bias
        rows.append(dict(part=part, axis=axis, clock=clock,
                         frequency=frequency, amplitude=amplitude,
                         phase=phase, bias=bias, inverted=inverted))

    def stride(part, axis, frequency, amplitude, phase=0, bias=0, inverted=False):
        add(part, axis, frequency, amplitude, phase, bias, inverted, "stride")

    if kind == "warped_toad":
        stride("body", "roll", 1.2, .175)
        stride("body", "yaw", 1.2, .175, 1)
        stride("left_arm", "pitch", 1.2, .5, -2.5, -.3)
        stride("right_arm", "pitch", 1.2, .5, -2.5, .3, True)
        stride("right_leg", "pitch", 1.2, .5, -2.5, .1)
        stride("left_leg", "pitch", 1.2, .5, -2.5, -.1, True)
    elif kind == "spectre":
        add("spine", "yaw", .2, .03)
        add("tail", "yaw", .2, .42, 3, 0, True)
        add("wing_left", "roll", .2, .51, 7, 0, True)
        add("wing_right", "roll", .2, .51, 7)
        add("root", "pitch", .2, .09, 7.3, 0, True)
    elif kind == "froststalker":
        add("neck", "pitch", .04, .08, 1, -.01)
        add("head", "pitch", .04, .08, 1, -.01, True)
        for i, part in enumerate(("tail1", "tail2")):
            add(part, "yaw", .1, .12, -i * math.pi / 2)
            stride(part, "yaw", .7, .4, -i * 3 * math.pi / 4)
        stride("legleft", "pitch", .7, .74, 3)
        stride("legright", "pitch", .7, .74, 3, 0, True)
        stride("armleft", "pitch", .7, .74, 2, 0, True)
        stride("armright", "pitch", .7, .74, 2)
        stride("neck", "roll", .7, .2, 4)
        stride("head", "roll", .7, .2, 4, 0, True)
    elif kind == "tusklin":
        add("head", "pitch", .05, .1, 1, -.01, True)
        add("ear_right", "roll", .0875, .1, 0, -.01)
        add("ear_left", "roll", .0875, .1, 0, -.01, True)
        for part, invert in (("leg_left", False), ("leg_right", True),
                             ("arm_left", True), ("arm_right", False)):
            stride(part, "pitch", 1, 1.48, 0, 0, invert)
        for part, frequency, amplitude in (
                ("body", 1, 3.2), ("head", .6, 1.6),
                ("ear_left", 1, .6), ("ear_right", 1, .6)):
            stride(part, "bounce_y", frequency, amplitude)
    elif kind == "laviathan":
        for i, part in enumerate(("neck", "neck2", "head")):
            add(part, "pitch", .04, .06, i * 1.5 * math.pi)
        add("tail", "pitch", .04, .12, 1.3, -.2)
        add("bottom_jaw", "pitch", .08, .12, 1, .1)
        stride("body", "bounce_y", .45, 1.5)
        for part, bias, inverted in (
                ("leftLeg", .2, True), ("rightLeg", .2, False),
                ("leftArm", -.25, False), ("rightArm", -.25, True)):
            stride(part, "yaw", .9, .5, 2, bias, inverted)
    elif kind == "cosmaw":
        for part, amplitude, phase, bias, inverted in (
                ("body", .02, -1, .05, False),
                ("tail", -.03, -1, .05, True),
                ("eyesBase", .02, -1, .05, True),
                ("lowerJaw", .04, 1, -.05, True),
                ("topJaw", .04, 1, .05, True),
                ("mouthArm1", .08, 2, .05, False),
                ("mouthArm2", .12, 2, .05, True),
                ("leftArm", .06, -2, -.05, False),
                ("rightArm", .06, -2, -.05, False),
                ("leftLeg", .06, -3, -.05, False),
                ("rightLeg", .06, -3, -.05, False)):
            add(part, "pitch", .1, amplitude, phase, bias, inverted)
        add("leftFin", "yaw", .1, .044, -2, .05)
        add("rightFin", "yaw", .1, .044, -2, .05, True)
        stride("tail", "yaw", .7, .2, -1)
        stride("tailFin", "yaw", .7, .1, -1)
        stride("leftFin", "roll", .7, .28, -2, .05)
        stride("rightFin", "roll", .7, .28, -2, .05, True)
        for part in ("leftArm", "rightArm"):
            stride(part, "pitch", .7, .12, -2, -.05)
    else:
        raise ValueError(f"unknown habitat rig {kind}")

    channels = {(r["part"], r["axis"], r["clock"]) for r in rows}
    if len(channels) != len(rows) or len(rows) > 64:
        raise ValueError("invalid habitat cycle set")
    return rows


def material(data, role, texture, mode, enabled=None):
    """Allow independent layers without baking or redistributing new PNGs.

    Conditional geometry is a zero-offset child of each authored joint.
    It inherits the joint's animation and is excluded from the base pass.
    """
    by_name = {part["name"]: part for part in data["parts"]}
    originals = data.setdefault("base_parts", list(by_name))
    joints = [by_name[name] for name in originals if by_name[name]["cubes"]]
    if not joints:
        raise ValueError("empty material geometry")
    if enabled is None:
        selected = [joint["name"] for joint in joints]
    else:
        selected = []
        for joint in joints:
            name = role + "__" + joint["name"]
            if name in by_name:
                raise ValueError("duplicate material joint")
            selected.append(name)
            data["parts"].append({
                "name": name, "parent": joint["name"],
                "pivot": [0, 0, 0], "rotation": [0, 0, 0],
                "cubes": joint["cubes"],
            })
        for variant in data["variant_textures"]:
            if variant not in enabled:
                data.setdefault("variant_hidden", {}).setdefault(variant, []).extend(selected)
    data.setdefault("materials", {})[role] = {
        "texture": texture, "mode": mode, "parts": selected,
    }


def bind(kind, data, source, vector):
    rig = RIGS[kind]
    parts = {part["name"]: part for part in data["parts"]}
    if (len(parts) != rig["part_count"]
            or sum(len(part["cubes"]) for part in parts.values()) != rig["cube_count"]
            or [part["name"] for part in parts.values() if "parent" not in part] != ["root"]):
        raise ValueError(f"unexpected authored hierarchy for {kind}")
    textures = {
        role: path for (role, _, _), path in zip(
            rig["textures"], data["textures"], strict=True)
    }
    data["shadow_radius"] = rig["shadow"]
    data["scale"] = rig["scale"]
    data["cycles"] = cycles(kind, parts.keys())
    frames = data["keyframes"]
    targets = progress_targets(source, vector, parts.keys())

    def held(pose, *keys, ticks=5):
        transforms = [t for key in keys for t in targets[key]]
        if not transforms or pose in frames:
            raise ValueError(f"invalid held pose {pose}")
        frames[pose] = [{"ticks": ticks, "transforms": transforms}]
        data.setdefault("hold_final_poses", []).append(pose)

    def check_animation(name, duration):
        if sum(f["ticks"] for f in frames[name]) != duration:
            raise ValueError(f"wrong duration for {kind}/{name}")

    if kind == "warped_toad":
        data["variant_textures"] = {
            key: textures[key] for key in ("base", "blink", "pepe", "pepe_blink")
        }
        material(data, "glow", textures["glow"], "emissive", {"base"})
        material(data, "glow_blink", textures["glow_blink"], "emissive", {"blink"})
        held("sit", "sit")
        held("swim", "swim")
        held("jump", "jump", ticks=10)
        held("fall", "fall", ticks=10)
        # Attack eye displacement, head pitch and variable tongue extension
        # are sampled together in the lifecycle callback.
    elif kind == "spectre":
        data["variant_textures"] = {"base": textures["base"], "leashed": textures["base"]}
        material(data, "glow", textures["glow"], "emissive")
        material(data, "membrane", textures["membrane"], "translucent")
        material(data, "lead", textures["lead"], "cutout", {"leashed"})
    elif kind == "froststalker":
        for name, duration in (("bite", 13), ("speak", 11), ("slash_l", 12),
                               ("slash_r", 12), ("shove", 12)):
            check_animation(name, duration)
        frames["attack_left"] = frames.pop("slash_l")
        frames["attack_right"] = frames.pop("slash_r")
        data["variant_textures"] = {
            "base": textures["base"], "nospikes": textures["nospikes"],
            "calf": textures["base"], "calf_nospikes": textures["nospikes"],
        }
        data["variant_hidden"] = {"calf": ["horn"], "calf_nospikes": ["horn"]}
        data["baby_bone_scales"] = {"head": [1.5] * 3}
        held("quadruped", "quad")
        held("bipedal", "biped")
        for arm in ("armleft", "armright"):
            frames["bipedal"][0]["transforms"].append({
                "operation": "move", "part": arm, "value": [0, -2.5, 0],
            })
        held("tackling", "tackle")
        # Seven sampled ticks approximate the 0.9-radian shake cycle.
        shake = []
        for tick in range(7):
            angle = .9 * tick
            moves = []
            for part, axis, amp, phase in (
                    ("body", 2, .4, 0), ("neck", 2, .4, 1),
                    ("head", 2, -.4, 2), ("body", 1, .2, 1),
                    ("legleft", 2, -.4, 0), ("legright", 2, -.4, 0),
                    ("tail1", 1, .4, 0), ("tail2", 1, .4, 0)):
                value = [0, 0, 0]
                value[axis] = amp * math.cos(angle + phase)
                moves.append({"operation": "rotate", "part": part, "value": value})
            shake.append({"ticks": 1, "transforms": moves})
        frames["spike_shaking"] = shake
        data["loop_poses"] = ["spike_shaking"]
    elif kind == "tusklin":
        # The two gore animations have 20 authored ticks in a 25-tick
        # entity animation. Their remaining ticks are the default pose.
        for name, duration in (("rut", 26), ("gore_l", 20), ("gore_r", 20),
                               ("fling", 15), ("buck", 15)):
            check_animation(name, duration)
        data["variant_textures"] = {
            key: textures["base"]
            for key in ("base", "saddle", "shoes", "both", "calf")
        }
        data["variant_hidden"] = {"calf": ["tusk_left", "tusk_right"]}
        material(data, "saddle", textures["saddle"], "cutout", {"saddle", "both"})
        material(data, "hooves", textures["hooves"], "cutout", {"shoes", "both"})
        data["baby_bone_scales"] = {
            "head": [1.6] * 3, "ear_left": [2.2] * 3, "ear_right": [2.2] * 3,
            **{key: [1, 1.4, 1] for key in
               ("arm_left", "arm_right", "leg_left", "leg_right")},
        }
    elif kind == "laviathan":
        variants = {}
        for surface in ("base", "obsidian"):
            for suffix in ("", "_gear", "_helmet", "_both"):
                variants[surface + suffix] = textures[surface]
        data["variant_textures"] = variants
        material(data, "glow", textures["glow"], "emissive",
                 {name for name in variants if name.startswith("base")})
        material(data, "gear", textures["gear"], "cutout",
                 {name for name in variants if name.endswith(("_gear", "_both"))})
        material(data, "helmet", textures["helmet"], "cutout",
                 {name for name in variants if name.endswith(("_helmet", "_both"))})
        data["baby_bone_scales"] = {"head": [1.45] * 3}
        held("land", "onLand")
        # At full swim progress the authored rest rotation replaces the
        # land posture. Add the four idle flipper rotations on this pose.
        flippers = []
        for tick in range(0, 157, 4):
            moves = []
            for part, sign in (("leftLeg", 1), ("rightLeg", -1),
                               ("leftArm", 1), ("rightArm", -1)):
                roll = sign * (.3 * math.cos(.04 * tick + 1) + .2)
                moves.append({"operation": "rotate", "part": part, "value": [0, 0, roll]})
            flippers.append({"ticks": min(4, 157 - tick), "transforms": moves})
        frames["swim"] = flippers
        data["loop_poses"] = ["swim"]
    elif kind == "cosmaw":
        data["variant_textures"] = {"base": textures["base"]}
        material(data, "glow", textures["glow"], "emissive")
        # Renderer translation is applied before the usual model-pixel
        # origin shift, on the inverted model Y axis.
        parts["root"]["pivot"][1] -= 8
        data["baby_bone_scales"] = {"eyesBase": [1.5] * 3}
        held("eat", "open")
        held("clutch", "open", "clutch")
        held("attack", "open", "bite", ticks=3)

    if len(data["parts"]) > 256:
        raise ValueError("material expansion exceeded the companion part limit")
    return data


def install(original, variants, reviewed, model_data, vector, checked_java, git_blob_id):
    """Extend the two existing registries without replacing other workers' entries."""
    for registry in (variants, reviewed):
        collision = RIGS.keys() & registry.keys()
        if collision:
            raise ValueError(f"duplicate habitat registration {sorted(collision)}")
    variants.update(RIGS)
    reviewed.update(RIGS)

    @wraps(original)
    def emit(kind, rig, output, model, renderer, textures, load_texture,
             all_assets, *, extra_paths=None):
        if kind not in RIGS:
            return original(kind, rig, output, model, renderer, textures,
                            load_texture, all_assets, extra_paths=extra_paths)
        if rig != RIGS[kind]:
            raise ValueError(f"unreviewed habitat specification {kind}")
        cls = rig["class"]
        source = checked_java(model, rig["model"])
        checked_java(renderer, rig["renderer"])
        package = model.parents[2].resolve(strict=True)

        def check_extra(relative, digest):
            path = (package / relative).resolve(strict=True)
            if not path.is_relative_to(package):
                raise ValueError("habitat source escapes the supplied package")
            checked_java(path, digest)

        check_extra(f"entity/Entity{cls}.java", rig["entity"])
        for layer, digest in rig["layers"]:
            check_extra(f"client/render/layer/{layer}.java", digest)

        stems = tuple(stem for _, stem, _ in rig["textures"])
        data = model_data(expand_holds(source), cls, stems)
        bind(kind, data, source, vector)
        target = f"assets/alexsmobs/moddedmc/mob_models/{kind}.json"
        if target in output.namelist():
            raise ValueError(f"duplicate habitat descriptor {target}")
        pending = []
        for path, (_, stem, digest) in zip(textures, rig["textures"], strict=True):
            if path != f"assets/alexsmobs/textures/entity/{stem}.png":
                raise ValueError(f"wrong habitat resource path {path}")
            raw = load_texture(path)
            if git_blob_id(raw) != digest:
                raise ValueError(f"wrong release texture {path}")
            if all_assets:
                output.getinfo(path)
            elif path in output.namelist():
                raise ValueError(f"duplicate habitat texture {path}")
            else:
                pending.append((path, raw))
        descriptor = json.dumps(data, separators=(",", ":"), allow_nan=False)
        for path, raw in pending:
            output.writestr(path, raw, compress_type=ZIP_STORED)
        output.writestr(target, descriptor)

    return emit
