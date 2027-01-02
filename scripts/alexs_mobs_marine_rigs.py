"""Reviewed Alex's Mobs 1.22.9 marine and amphibious presentation data.

Geometry remains private and is extracted from the operator's verified source.
"""

import math
import re


RIGS = {'orca': {'class': 'Orca',
          'model': '1f0a062e34d45ecb88a08ccba14df54ecacb9844',
          'renderer': '30fa3f247128d291c4c1095cb03bba1336f96ff3',
          'shadow': 1.0,
          'scale': 1.3,
          'geometry': (10, 11),
          'layers': {},
          'textures': (('ne', 'orca_ne', '30f7b9b7df624d50493f422bf48e0e45dcb00365'),
                       ('nw', 'orca_nw', '15571a806ba9c2df1fa4f623c1784d0e8b0447e6'),
                       ('se', 'orca_se', 'a162904e2db3d93844212edd117b68c799f329ea'),
                       ('sw', 'orca_sw', 'f1437df722b5caf3ee253b93e943888829e9b648'))},
 'cachalot_whale': {'class': 'CachalotWhale',
                    'model': '3cdfda647676c4fdcf2fab07a5596292734c08cf',
                    'renderer': 'c58f24aa9ea86b6d2bfbbe3ecf2065e713e06092',
                    'shadow': 4.2,
                    'scale': 1.0,
                    'geometry': (11, 10),
                    'layers': {'LayerCachalotWhaleCapturedSquid': '0c3a39576d2fba65264a7861149c7535052de8ed'},
                    'textures': (('base',
                                  'cachalot/cachalot_whale',
                                  'f6e7e436c4f19e71c7c76ff4a3a2aa3d995367a2'),
                                 ('sleeping',
                                  'cachalot/cachalot_whale_sleeping',
                                  'cd8aa04c638e039d828c81b0947503d26adcf491'),
                                 ('albino',
                                  'cachalot/cachalot_whale_albino',
                                  '436bd66cf29245b8efc643496d8d48f0ac52187d'),
                                 ('albino_sleeping',
                                  'cachalot/cachalot_whale_albino_sleeping',
                                  '0dadffa64d68941c02cf521282cb92551658973e'))},
 'seal': {'class': 'Seal',
          'model': 'b46234b029197288235096331c193a64f0717196',
          'renderer': '8917fb5220506989a735edba653b8108d838b46d',
          'shadow': 0.45,
          'scale': 1.0,
          'geometry': (10, 12),
          'layers': {'LayerSealItem': '330503b195e182a32fdc9dd0cb97b929ea153f0f'},
          'textures': (('brown_0', 'seal/seal_brown_0', '610ccd6dd0d54e57172329731851bed4d5f5482e'),
                       ('brown_1', 'seal/seal_brown_1', '8fde12fbf899a0b1c9b1448ac331b835470184b6'),
                       ('arctic_0',
                        'seal/seal_arctic_0',
                        'fa8f37591ee3d8d1770375e3984b0f5ce222b935'),
                       ('arctic_1',
                        'seal/seal_arctic_1',
                        '2b0ed36b4ee2b730484083495de99c4327b0881e'),
                       ('arctic_baby',
                        'seal/seal_arctic_baby',
                        '9898da35afb269f726b11156312a6391c59d1b94'),
                       ('crying', 'seal/seal_crying', 'edfbd5f085b7d6b0123ddb77b7e1c9a9a9946b2e'),
                       ('tongue', 'seal/seal_tongue', '3a0b3752e8d72de60fe17cbef0bc57e19a9a3e83'))},
 'mimic_octopus': {'class': 'MimicOctopus',
                   'model': '05dd6db45bd6f7d92e573ac72efb125341372943',
                   'renderer': '31cecf736a690651f50cba7af385fa21c6f0e85d',
                   'shadow': 0.4,
                   'scale': 0.9,
                   'geometry': (19, 22),
                   'layers': {},
                   'textures': (('base',
                                 'mimic_octopus',
                                 '7c37d996083f2c76266b8ccc9c12b2db02bef1a3'),
                                ('overlay',
                                 'mimic_octopus_overlay',
                                 '78fa325b2aba046fce4981988edf2f728f8cdde3'),
                                ('creeper',
                                 'mimic_octopus_creeper',
                                 '5cccb22dfdbd8154bdb62d8ca0014bb30c63e4b5'),
                                ('guardian',
                                 'mimic_octopus_guardian',
                                 '6327a1537fb4e656239d73b4f2d6b4ed25e0e89a'),
                                ('pufferfish',
                                 'mimic_octopus_pufferfish',
                                 '7ed5a15e118e7ca2a01a92cdaa909a65dfd4e980'),
                                ('mimicube',
                                 'mimic_octopus_mimicube',
                                 'a2286892897d3227ec258dbe2abc4ce54777cfea'),
                                ('eyes',
                                 'mimic_octopus_eyes',
                                 '76c62e725ea27a399e97c279ad57653a6ff94c49'))},
 'giant_squid': {'class': 'GiantSquid',
                 'model': 'e22bf3cdb2c819d64592a1b51bcff89771f975f5',
                 'renderer': '7df4ea09e089f1eec9efc348fdaf8bf77e3aa375',
                 'shadow': 1.0,
                 'scale': 1.0,
                 'geometry': (39, 36),
                 'layers': {},
                 'textures': (('base', 'giant_squid', '3557fb712e7bad63e7c15bb9dda733429b72d0f9'),
                              ('blue',
                               'giant_squid_blue',
                               '5e92007765c14c74ced530152f56e5d33ce1b859'),
                              ('depressurized',
                               'giant_squid_depressurized',
                               '8b1857c151e36e2f626df3b2d62b9fa53a15fdb6'))},
 'hammerhead_shark': {'class': 'HammerheadShark',
                      'model': 'a2737cb8a10e9ff3662e895a0240b12ad8d6692c',
                      'renderer': '15c10619960c59b5945bf5e5fada8c3a8fc567d1',
                      'shadow': 0.8,
                      'scale': 1.0,
                      'geometry': (15, 13),
                      'layers': {},
                      'textures': (('base',
                                    'hammerhead_shark',
                                    '005370537156e37cf2b3649728682c49b3c07faf'),)},
 'mungus': {'class': 'Mungus',
            'model': '2907c9e53e5b23a4bb903fdfe4df874b984b1c16',
            'renderer': 'a4ed707a0c7eccf627bc3e3831fcb45553f71b3a',
            'shadow': 0.5,
            'scale': 1.0,
            'geometry': (8, 7),
            'layers': {},
            'textures': (('base', 'mungus', '3149ebfa84ab452cc76cb6a2ba3b751e948b9e75'),
                         ('beam', 'mungus_beam', '46fea29538e38f9ccf86a17900c9bcd787942706'),
                         ('beam_overlay',
                          'mungus_beam_overlay',
                          '62580fdac319d90c13f2053385186ef36c704890'),
                         ('sack', 'mungus_sack', '468fd1e4fcd5fdc19b3106b390e1fa9a09b78b96'),
                         ('shoes', 'mungus_shoes', '87d11cc8546b7210b258e7cd741bfb179c41091d'))},
 'platypus': {'class': 'Platypus',
              'model': 'e8d7abafb53c869a6046e12074001e9efba4ec89',
              'renderer': 'c2fbb5fb13d65ade0c7db5e77f2df4fd5d3422ee',
              'shadow': 0.45,
              'scale': 0.9,
              'geometry': (10, 10),
              'layers': {},
              'textures': (('base', 'platypus', '5f3801848a40dfa42a35f625993f697b06744d9e'),
                           ('perry', 'platypus_perry', 'c73bbf1af826c9ac8277bef96fb718e5c93c0cbe'),
                           ('fedora',
                            'platypus_fedora',
                            'b570f9c0d61fc5a057a83aca8b3b79c3e028a44c'))}}

BABIES = {
    "orca": {"root": 0.35},
    "cachalot_whale": {"root": 0.5, "head": 1.25},
    "seal": {"root": 0.5, "head": 1.65},
    "mungus": {"root": 0.5, "eye": 1.5, "nose": 1.5},
    "platypus": {"root": 0.5, "head": 1.65},
}

TEXTURES = {
    "orca": ("ne", "nw", "se", "sw"),
    "cachalot_whale": ("sleeping", "albino", "albino_sleeping"),
    "seal": ("brown_0", "brown_1", "arctic_0", "arctic_1", "arctic_baby"),
    "giant_squid": ("blue",),
    "platypus": ("perry",),
}

OVERLAYS = {
    "seal": ("crying",),
    "mimic_octopus": ("creeper", "guardian", "pufferfish", "mimicube"),
    "giant_squid": ("depressurized",),
    "mungus": ("beam_overlay", "shoes"),
    "platypus": ("fedora",),
}


def layer_files(kind, renderer):
    root = renderer.parent.resolve(strict=True)
    for name, digest in RIGS[kind]["layers"].items():
        path = (root / "layer" / (name + ".java")).resolve(strict=True)
        if not path.is_relative_to(root):
            raise ValueError("reviewed layer escapes renderer directory")
        yield path, digest


def prepare(kind, text, renderer, checked_java):
    for path, digest in layer_files(kind, renderer):
        checked_java(path, digest)
    if kind == "mungus":
        # RenderMungus constructs ModelMungus(0).
        if text.count("public ModelMungus(float f)") != 1:
            raise ValueError("unexpected Mungus constructor")
        text = text.replace("public ModelMungus(float f)", "public ModelMungus()")
        text, count = re.subn(r", f, (true|false)\);", r", 0, \1);", text)
        if count != 7:
            raise ValueError("unexpected Mungus inflation arguments")
    if kind == "orca":
        # The shared extractor does not support Citadel's static hold.
        # Restore the held transforms after its normal keyframe extraction.
        hold = "animator.setStaticKeyframe(3);"
        if text.count(hold) != 1:
            raise ValueError("unexpected Orca animation hold")
        text = text.replace(hold, "")
    return text


def cycles(kind, names):
    rows = []

    def add(part, axis, frequency, amplitude, phase=0, bias=0,
            inverted=False, clock="stride"):
        rows.append({
            "part": part, "axis": axis, "clock": clock,
            "frequency": frequency, "amplitude": amplitude,
            "phase": phase, "bias": bias, "inverted": inverted,
        })

    def chain(parts, axis, frequency, amplitude, offset):
        # Citadel chain phase is the offset multiplied by pi / (2 * length).
        for index, part in enumerate(parts):
            add(part, axis, frequency, amplitude,
                index * offset * math.pi / (2 * len(parts)))

    if kind == "orca":
        add("body", "pitch", .2, .08, inverted=True)
        chain(("tail1", "tail2", "tailend"), "pitch", .2, .4, .2)
        for side in ("left", "right"):
            add("fin_" + side, "yaw", .2, .08, inverted=True)
            add("fin_" + side, "roll", .2, .56, 3, 0, side == "left")
    elif kind == "cachalot_whale":
        add("jaw", "pitch", .08, .06, 1, -.01, True, "entity")
        add("head", "pitch", .2, .04, 2)
        chain(("tail1", "tail2", "tail3"), "pitch", .2, .32, -2)
        for side in ("left", "right"):
            arm = "arm_" + side
            add(arm, "roll", .08, .2, 2.5, -.4, side == "left", "entity")
            add(arm, "yaw", .2, .08, inverted=True)
            add(arm, "roll", .2, .56, 2.5, 0, side == "left")
    elif kind == "seal":
        chain(("head", "body", "tail"), "pitch", .5, .5, -3)
        for side in ("left", "right"):
            add(side + "Arm", "roll", .5, 1.25, 3, 0, side == "right")
            add(side + "Leg", "pitch", .5, .5, -4)
    elif kind == "mimic_octopus":
        for side in ("left", "right"):
            add(side + "EyeSpike", "pitch", .5, .32, -2, .1, True)
            for suffix in ("FrontArm1", "FrontArm2", "BackArm1", "BackArm2"):
                add(side + suffix, "yaw", .5, .56, 0, -.1, side == "left")
    elif kind == "giant_squid":
        # Preserve the companion's 64-channel bound. Include both clocks
        # on the tentacles and swimming motion on the paired long arms.
        for side in ("left", "right"):
            left = side == "left"
            add(side + "_membrane", "yaw", .2, .4, 2, 0, left)
            for region in ("Front", "Back", "FrontMid", "BackMid"):
                part = side + "_" + region + "Tentacle"
                end = "right_tentacleEnd" if part == "right_FrontTentacle" else part + "End"
                for clock, speed, degree, bias in (
                    ("entity", .05, .02, .05),
                    ("stride", .2, .4, .5),
                ):
                    add(part, "pitch", speed, degree, 0, bias, True, clock)
                    if "Mid" in region:
                        invert = left == region.startswith("Front")
                        add(part, "yaw", speed, degree, 0, -1.5 * bias, invert, clock)
                    else:
                        add(part, "roll", speed, degree, 0, .7 * bias, left, clock)
                    add(end, "pitch", speed, degree, -2, 0, True, clock)
            for index, suffix in enumerate(("", "2", "3", "4")):
                add(side + "_arm" + suffix, "pitch", .2,
                    .08 if index == 3 else .04, -2 * index,
                    .1 if index == 0 else 0, index != 1)
    elif kind == "hammerhead_shark":
        chain(("main_body", "tail1", "tail2", "tail3"), "yaw", .4, .45, -2)
        add("topfin", "pitch", .4, .05, 1, .2, True)
        add("head", "yaw", .4, .1, 2, 0, True)
        for side in ("L", "R"):
            add("tail_fin" + side, "pitch", .4, .1, 2, .2, True)
            add("tail_fin" + side, "yaw", .4, .05, 3, -.1, side == "R")
            add("fin" + side, "roll", .4, .3, 1, .1, side == "R")
    elif kind == "mungus":
        add("hair", "pitch", .1, .1, 1, -.1, False, "entity")
        add("nose", "roll", .1, .1, clock="entity")
        add("leg_right", "pitch", .7, .66, 1, 0, True)
        add("leg_left", "pitch", .7, .66, 1)
        add("body", "roll", .7, .24, .5)
        add("nose", "roll", .7, .12, 1)
        add("body", "bounce_y", .7, 1.8)
    elif kind == "platypus":
        add("tail", "yaw", .15, .2, clock="entity")
        add("body", "yaw", 1, .39, 3)
        add("head", "yaw", 1, .26, 3, 0, True)
        add("tail", "pitch", 1, .39, 3, .1)
        for part, reverse, yaw, roll in (
            ("arm_left", True, .15, .25),
            ("arm_right", True, -.15, -.25),
            ("leg_left", False, -.15, -.15),
            ("leg_right", False, .15, .15),
        ):
            add(part, "yaw", 1, .65, 1, yaw, reverse)
            add(part, "roll", 1, .65, 0, roll, reverse)

    channels = {(r["part"], r["axis"], r["clock"]) for r in rows}
    if not rows or len(rows) > 64 or len(channels) != len(rows):
        raise ValueError(f"invalid cycle count or duplicate channels for {kind}")
    missing = {row["part"] for row in rows} - names
    if missing:
        raise ValueError(f"missing {kind} cycle joints: {sorted(missing)}")
    return rows


def progress(text, name, vector, count):
    # Only literal progressRotationPrev and progressPositionPrev expressions
    # are admitted. No Java expression is evaluated.
    pattern = (
        r"progress(Rotation|Position)Prev\((\w+),\s*"
        + re.escape(name)
        + r"Progress,\s*([^;\n]+),\s*(?:5|10)[Ff]\);"
    )
    result = []
    for op, part, values in re.findall(pattern, text):
        result.append({
            "operation": "rotate" if op == "Rotation" else "move",
            "part": part,
            "value": vector(values),
        })
    if len(result) != count:
        raise ValueError(f"unexpected {name} progress transform count: {len(result)}")
    return result


def poses(kind, data, text, vector):
    names = {p["name"] for p in data["parts"]}

    def hold(label, ticks, transforms):
        if not transforms or any(t["part"] not in names for t in transforms):
            raise ValueError(f"absent pose joint in {kind}/{label}")
        data["keyframes"][label] = [{"ticks": ticks, "transforms": transforms}]
        data.setdefault("hold_final_poses", []).append(label)

    if kind == "orca":
        frames = data["keyframes"]["tailswing"]
        if [frame["ticks"] for frame in frames] != [5, 12]:
            raise ValueError("unexpected Orca tail swing timeline")
        frames.insert(1, {"ticks": 3, "transforms": list(frames[0]["transforms"])})
    elif kind == "cachalot_whale":
        hold("beached", 10, progress(text, "beached", vector, 13))
        hold("sleep", 10, [
            {"operation": "rotate", "part": "body", "value": [-math.pi / 2, 0, 0]},
        ])
        hold("charge", 10, [
            {"operation": "rotate", "part": "jaw", "value": [math.pi / 6, 0, 0]},
        ])
    elif kind == "seal":
        hold("dig", 5, progress(text, "digging", vector, 8))
        blocks = re.split(r"if \(baskType == \d\) \{", text)
        if len(blocks) != 6:
            raise ValueError("unexpected Seal bask branches")
        for i, count in enumerate((11, 11, 8, 8, 8)):
            hold(f"bask_{i}", 5,
                 progress(blocks[i + 1].split("}", 1)[0], "bask", vector, count))
    elif kind == "mimic_octopus":
        hold("sitting", 5, progress(text, "sit", vector, 9))
        water = text.split("public void animateForMimicWater", 1)[1]
        common, rest = water.split("if (state ==", 1)
        swim = progress(common, "swim", vector, 11)
        # The six absolute progressPosition calls converge on FrontArm1.
        pivots = {p["name"]: p["pivot"] for p in data["parts"]}
        for side, dx in (("left", -1), ("right", 1)):
            base = pivots[side + "FrontArm1"]
            target = [base[0] + dx, base[1] - 1, base[2] + 1]
            for suffix in ("FrontArm2", "BackArm1", "BackArm2"):
                part = side + suffix
                swim.append({
                    "operation": "move", "part": part,
                    "value": [a - b for a, b in zip(target, pivots[part], strict=True)],
                })
        hold("swim", 10, swim)
        guardian = rest.split("} else {", 1)[0]
        hold("guardian", 10, swim + progress(guardian, "swim", vector, 18))
        ground = text.split("public void animateForMimicGround", 1)[1]
        hold("creeper_ground", 10,
             progress(ground.split("}else", 1)[0], "ground", vector, 28))
    elif kind == "giant_squid":
        hold("land", 5, progress(text, "dry", vector, 26))
        hold("grab", 20, progress(text, "grab", vector, 14))
    elif kind == "platypus":
        hold("swim", 5, progress(text, "swim", vector, 6))
        hold("dig", 5, progress(text, "dig", vector, 8))


def bind(kind, data, text, vector):
    rig = RIGS[kind]
    parts = data["parts"]
    names = {p["name"] for p in parts}
    actual = (len(parts), sum(len(p["cubes"]) for p in parts))
    if actual != rig["geometry"] or len(names) != len(parts):
        raise ValueError(f"unexpected {kind} release geometry: {actual}")
    if [p["name"] for p in parts if "parent" not in p] != ["root"]:
        raise ValueError(f"unexpected {kind} root")
    textures = {
        label: path
        for (label, _, _), path in zip(rig["textures"], data["textures"], strict=True)
    }
    data["scale"] = rig["scale"]
    data["shadow_radius"] = rig["shadow"]
    data["variant_textures"] = {
        key: textures[key] for key in TEXTURES.get(kind, ())
    }
    if kind == "giant_squid":
        data["variant_textures"]["blue_depressurized"] = textures["blue"]
    if kind in OVERLAYS:
        data["overlay_textures"] = {
            key: textures[key] for key in OVERLAYS[kind]
        }
        if kind in ("seal", "platypus"):
            data["overlay_mode"] = "cutout"
    if kind in BABIES:
        if not BABIES[kind].keys() <= names:
            raise ValueError(f"missing {kind} juvenile joints")
        data["baby_bone_scales"] = {
            part: [factor] * 3 for part, factor in BABIES[kind].items()
        }
    if kind in ("mimic_octopus", "mungus"):
        material = "eyes" if kind == "mimic_octopus" else "sack"
        data["materials"] = {
            material: {
                "texture": textures[material],
                "mode": "translucent" if material == "eyes" else "emissive",
                "parts": [p["name"] for p in parts if p["cubes"]],
            },
        }
    if kind == "giant_squid":
        # setupAnim applies pitch - 90 degrees before the procedural arm motion.
        # Bake the neutral pitch and its opposite pupil pivot rotation.
        for p in parts:
            if p["name"] == "head":
                p["rotation"][0] -= math.pi / 2
            elif p["name"] in ("left_pupil_pivot", "right_pupil_pivot"):
                p["rotation"][0] += math.pi / 2
    data["cycles"] = cycles(kind, names)
    poses(kind, data, text, vector)
