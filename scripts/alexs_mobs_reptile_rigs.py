"""Reviewed Alex’s Mobs 1.22.9 reptile and amphibian rigs."""
import json
import math
import re
from zipfile import ZIP_STORED

UPSTREAM = "4733c6f994a3aaa266168045c3dba7d69018d471"
PROFILES = {'crocodile': {'class': 'Crocodile',
               'model': 'f66a3800947533cc8e7a0720c5d984e314be5b3d',
               'renderer': '504fc1e9b97bbc7569bac3fd8ec71bc346bf8e1b',
               'shadow': 0.8,
               'scale': 0.9,
               'bones': 21,
               'cubes': 26,
               'textures': (('base', 'crocodile_0', '5ef43dfb707f77d723e5defd7196f06921e00cc4'),
                            ('desert', 'crocodile_1', 'd1f5d31cb7d586a8d1211ed5a4e7d72cede276d9'),
                            ('crown',
                             'crocodile_crown',
                             'aae4524410f0983ef15f18f687014e3ca5a29408'))},
 'alligator_snapping_turtle': {'class': 'AlligatorSnappingTurtle',
                               'model': '0e5bdf5591dd3a205dfb2455ae7aff2d0966a734',
                               'renderer': 'be21941dedcf921e15214c1811aa0f73a295904e',
                               'shadow': 0.75,
                               'scale': 1.0,
                               'bones': 14,
                               'cubes': 13,
                               'textures': (('base',
                                             'alligator_snapping_turtle',
                                             '80cd865515feb761fc4cfc0c5a5f24192e473eb3'),
                                            ('moss',
                                             'alligator_snapping_turtle_moss',
                                             '491706d4fa963c1c8bcfa91f4ee370d0a5d37e93'))},
 'komodo_dragon': {'class': 'KomodoDragon',
                   'model': 'e106ba6c9f82e24c5ac1c01beed7b8e34b1248b6',
                   'renderer': '3229ccdbe27d36e311a13af7456b15e1f28ed8f0',
                   'shadow': 0.6,
                   'scale': 1.0,
                   'bones': 15,
                   'cubes': 14,
                   'textures': (('base',
                                 'komodo_dragon',
                                 '2e79e76a393386fbf63578cdce859deab0a08b46'),
                                ('saddle',
                                 'komodo_dragon_saddle',
                                 '91575e3899dad96693be92ba44a18842403cf333'),
                                ('maid',
                                 'komodo_dragon_maid',
                                 '112859a5bbaf1f220cbcd8589435fe96ab1b6767'))},
 'terrapin': {'class': 'Terrapin',
              'model': '07c9b3e65c23fb0a96837366ebec1f5a8c055a24',
              'renderer': '6c9eb81ca829aa5a91ed202109192b0dee738f9c',
              'shadow': 0.3,
              'scale': 1.0,
              'bones': 13,
              'cubes': 12,
              'textures': (('green',
                            'terrapin/terrapin_green',
                            'ff6a1a02394a0d40a1abee3149955810dfc137f6'),
                           ('black',
                            'terrapin/terrapin_black',
                            'fed38adb1acc7dfe8254ddfaffa5d2cb9329b225'),
                           ('brown',
                            'terrapin/terrapin_brown',
                            '5a351daa6cdca837fee5d6c43743cfc8683919ee'),
                           ('koopa',
                            'terrapin/terrapin_koopa',
                            '362a0f4ea6c4c29be7986310d013d3f49aff5541'),
                           ('painted',
                            'terrapin/terrapin_painted',
                            '1248d20d8141a4d1b8cd9eeb1eff618a1f68100a'),
                           ('red_eared',
                            'terrapin/terrapin_red_eared',
                            '3973c31d47331350a215d695799e9b26913aa601'),
                           ('overlay',
                            'terrapin/overlay/terrapin_with_overlays',
                            'c90ab931bb66897cc9229b926de3b9c3b686fbb5'))},
 'caiman': {'class': 'Caiman',
            'model': '834e631513df655a7e3026079c9da12ec3f857d7',
            'renderer': '64e6b0682af2f787c6b148f1494cfad29363711a',
            'shadow': 0.4,
            'scale': 1.0,
            'bones': 16,
            'cubes': 21,
            'textures': (('base', 'caiman', 'f151e18c37615c80edd3c3dd23a7538c4408e73c'),)},
 'rain_frog': {'class': 'RainFrog',
               'model': '6c82dab5f3514e98052ff6c9cb77081631af94cd',
               'renderer': 'a175710e7213ec307db4e47e6450ffb3121dc3cb',
               'shadow': 0.2,
               'scale': 0.9,
               'bones': 9,
               'cubes': 10,
               'textures': (('0', 'rain_frog_0', '9fa7d02a9e5de156b50ca45e0582559ae5bb1cc5'),
                            ('1', 'rain_frog_1', '8e597c1b5ca5d5510b4de9f57837f1d19ee13bbd'),
                            ('2', 'rain_frog_2', '3382f6646e77551551eab9b4a1d093b12cd1f29b'))},
 'guster': {'class': 'Guster',
            'model': 'b70637fe7f25852d24a15dcfe491a69714de0613',
            'renderer': 'f960d3304935679560c1a0a6ec48a147108c598a',
            'shadow': 0.25,
            'scale': 1.0,
            'bones': 9,
            'cubes': 7,
            'textures': (('base', 'guster', '91d95e714cccdef1cc8459ac967520da1b354c8c'),
                         ('red', 'guster_red', 'daabd9cc9bcfd32dd310b0a29dbeb328adad5c22'),
                         ('soul', 'guster_soul', '79960c7c66143859ce532327a72a9866ea75357f'),
                         ('silly', 'guster_silly', '9f1648a17ae1b3aeeb2b6856b339ca5b32e8d893'),
                         ('eyes', 'guster_eye', 'f6ff1d0113075cd2704da2216c61a0b86dc7c27b'),
                         ('soul_eyes',
                          'guster_eye_soul',
                          '03f76150141e74b18365144277dbf59beb41954d'))},
 'mudskipper': {'class': 'Mudskipper',
                'model': '8833f70e12b8be804d380502bc5b1103ec7ade73',
                'renderer': '7bf2ee5df057ff2b58946f6110307efff83f707f',
                'shadow': 0.25,
                'scale': 1.0,
                'bones': 8,
                'cubes': 8,
                'textures': (('base', 'mudskipper', 'e401323d31a181fbd553053c4bf757c14319a969'),
                             ('spit',
                              'mudskipper_spit',
                              '0c1aace4818d514bf7c38ef03e073196819bb6f3'))}}

OVERLAYS = {
    "crocodile": {"crown"},
    "alligator_snapping_turtle": {"moss"},
    "komodo_dragon": {"maid", "saddle"},
    "guster": {"eyes", "soul_eyes"},
}

BABY = {
    "crocodile": {"head": 1.5},
    "alligator_snapping_turtle": {"head": 1.5},
    "komodo_dragon": {"head": 1.75},
    "terrapin": {"head": 1.35},
    "caiman": {"head": 1.25},
    "rain_frog": {"left_eye": 1.25, "right_eye": 1.25},
    "mudskipper": {"head": 1.45},
}

# The reviewed ordinary adult land branch. Citadel's signed bias is inside
# inversion. The Companion uses radians and the native limb-swing clock.
CONSTANTS = {
    "crocodile": (.7, .7, 0, 0),
    "alligator_snapping_turtle": (1, .75, .05, .25),
    "komodo_dragon": (.5, .7, .7, .7),
    "terrapin": (.3, .7, .15, .7),
    "caiman": (1, 1, .05, .1),
    "rain_frog": (2.3, 1, 0, 0),
    "mudskipper": (1, .7, 0, 0),
}

EXPECTED_CYCLES = {
    "crocodile": 6,
    "alligator_snapping_turtle": 8,
    "komodo_dragon": 19,
    "terrapin": 11,
    "caiman": 21,
    "rain_frog": 6,
    "guster": 1,
    "mudskipper": 7,
}

FIELDS = ("part", "axis", "clock", "frequency", "amplitude",
          "phase", "bias", "inverted")

PREFIX = "assets/alexsmobs/"


def register(source_rigs, variant_rigs, legacy_rigs):
    for collection in (source_rigs, variant_rigs, legacy_rigs):
        conflicts = set(collection).intersection(PROFILES)
        if conflicts:
            raise ValueError(f"duplicate reviewed reptile ownership: {sorted(conflicts)}")
    source_rigs.update(PROFILES)


def normalize(kind, source):
    # This is called only after checked_java has verified the original blob.
    # Do not execute Java, use eval, or broaden the shared parser.
    if kind == "caiman":
        source, count = re.subn(
            r'\b(\w+) = new AdvancedModelBox\(this\);',
            r'\1 = new AdvancedModelBox(this, "\1");', source)
        if count != 16:
            raise ValueError("unexpected Caiman box declarations")
    elif kind == "komodo_dragon":
        marker = "public ModelKomodoDragon(float scale)"
        if source.count(marker) != 1:
            raise ValueError("unexpected Komodo constructor")
        source = source.replace(marker, "public ModelKomodoDragon()")
        match = re.search(r"public ModelKomodoDragon\(\)\s*\{([^{}]+)\}", source)
        if match is None:
            raise ValueError("missing Komodo constructor body")
        body, count = re.subn(
            r",\s*scale,\s*(true|false)\)", r", 0, \1)", match[1])
        if count != 14:
            raise ValueError("unexpected Komodo base inflation count")
        body = body.replace("this.setRotationAngle(", "setRotationAngle(")
        source = source[:match.start(1)] + body + source[match.end(1):]
    elif kind == "crocodile":
        for before, after in (
            ("animator.setStaticKeyframe(1);", ""),
            ("int rolls = 3;", ""),
            ("Maths.rad(-360 * rolls)", "Maths.rad(-1080)"),
        ):
            if source.count(before) != 1:
                raise ValueError(f"unexpected Crocodile animation: {before}")
            source = source.replace(before, after)
    return source


def scalar(token, constants):
    value = 1.0
    for factor in token.split("*"):
        factor = factor.strip()
        if factor in constants:
            value *= constants[factor]
        elif re.fullmatch(r"[+-]?(?:\d+(?:\.\d*)?|\.\d+)[fFdD]?", factor):
            value *= float(factor.rstrip("fFdD"))
        else:
            raise ValueError(f"unsupported reviewed factor: {factor}")
    if not math.isfinite(value):
        raise ValueError("nonfinite factor")
    return value


def cycles(kind, source, names):
    if kind == "guster":
        # sin(t * .2) * .1 on the independent middle ring.
        rows = [("tornadomid", "roll", "entity", .2, .1,
                 -math.pi / 2, 0, False)]
    else:
        constants = dict(zip(
            ("walkSpeed", "walkDegree", "idleSpeed", "idleDegree"),
            CONSTANTS[kind], strict=True))
        if "public void setupAnim(" not in source:
            raise ValueError("missing reviewed setupAnim")
        setup = source.split("public void setupAnim(", 1)[1]
        rows = []
        seen = {}
        for method, arguments in re.findall(
                r"this\.(walk|swing|flap)\(([^;]+)\);", setup):
            args = [v.strip() for v in arguments.split(",")]
            if len(args) != 8:
                raise ValueError(f"unexpected {method} arity")
            part, speed, degree, invert, phase, bias, time, weight = args
            if (time == "ageInTicks" and weight in ("1", "1F")
                    and kind != "crocodile"):
                clock = "entity"
            elif (time == "limbSwing"
                  and weight in ("limbSwingAmount", "walkAmount", "walkSwingAmount")
                  and speed.startswith("walkSpeed")):
                clock = "stride"
            else:
                continue
            if invert not in ("true", "false"):
                raise ValueError("unexpected inversion")
            axis = {"walk": "pitch", "swing": "yaw", "flap": "roll"}[method]
            amplitude = scalar(degree, constants)
            signed_bias = scalar(bias, constants)
            inverted = invert == "true"
            if amplitude < 0:
                amplitude = -amplitude
                signed_bias = -signed_bias
                inverted = not inverted
            row = (part, axis, clock, scalar(speed, constants), amplitude,
                   scalar(phase, constants), signed_bias, inverted)
            key = row[:3]
            if key in seen:
                if (kind == "terrapin" and key == ("tail", "roll", "stride")
                        and seen[key] == row):
                    continue
                raise ValueError(f"duplicate reviewed cycle {key}")
            seen[key] = row
            rows.append(row)
    if len(rows) != EXPECTED_CYCLES[kind]:
        raise ValueError(f"{kind}: unexpected cycle count {len(rows)}")
    for part, axis, clock, frequency, amplitude, phase, bias, inverse in rows:
        if (part not in names or not 0 <= frequency <= 32
                or not 0 <= amplitude <= 16 or abs(phase) > 32
                or abs(bias) > 16 or not isinstance(inverse, bool)):
            raise ValueError(f"invalid reviewed channel {part}")
    return [dict(zip(FIELDS, row, strict=True)) for row in rows]


def move(part, x=0, y=0, z=0):
    return {"part": part, "operation": "move", "value": [x, y, z]}


def turn(part, x=0, y=0, z=0):
    return {"part": part, "operation": "rotate",
            "value": [math.radians(v) for v in (x, y, z)]}


def scale(part, x, y, z):
    return {"part": part, "operation": "scale", "value": [x, y, z]}


def poses(kind, data):
    anim = data["keyframes"]
    held = []

    def hold(name, ticks, *transforms):
        if name in anim:
            raise ValueError(f"duplicate pose {name}")
        anim[name] = [{"ticks": ticks, "transforms": list(transforms)}]
        held.append(name)

    if kind == "crocodile":
        lunge = anim.get("lunge", [])
        if [f["ticks"] for f in lunge] != [2, 5, 5, 10]:
            raise ValueError("unexpected Crocodile lunge timeline")
        lunge.insert(1, {"ticks": 1, "transforms": list(lunge[0]["transforms"])})
        if [f["ticks"] for f in anim.get("deathroll", [])] != [30]:
            raise ValueError("unexpected Crocodile death roll")
        hold("basking", 10,
             move("body", 0, 3, -3), move("tail1", 0, 0, -3),
             turn("body", 0, -7), turn("neck", 0, -10),
             turn("head", -60, -10), turn("jaw", 60),
             turn("tail1", 0, 30), turn("tail2", 0, 20),
             turn("tail3", 0, 30),
             *(move(p, 0, -3) for p in
               ("left_arm", "right_arm", "left_leg", "right_leg")),
             turn("left_arm", 0, 0, -30), turn("right_arm", 0, 0, 30),
             turn("left_hand", 0, 0, 30), turn("right_hand", 0, 0, -30),
             turn("left_leg", 0, 0, -30), turn("right_leg", 0, 0, 30),
             turn("left_foot", 0, 0, 30), turn("right_foot", 0, 0, -30))
    elif kind == "alligator_snapping_turtle":
        hold("open_mouth", 5, turn("neck", -10), turn("head", -35),
             turn("jaw", 65), move("jaw", 0, -1))
        hold("snap", 5, scale("neck", .75, .75, 3.5),
             move("head", 0, 0, -7.25), turn("head", 10), turn("jaw", -10))
    elif kind == "komodo_dragon":
        hold("sit", 5, move("body", 0, 1), turn("body", -25),
             turn("head", 8), turn("tail1", 35, 15),
             move("right_leg", 0, 3), move("left_leg", 0, 3),
             move("left_arm", 0, 1.5), move("right_arm", 0, 1.5),
             turn("right_leg", 25, -25, 70), turn("left_leg", 25, 25, -70),
             turn("right_arm", 25, -15), turn("left_arm", 25, 15))
    elif kind == "terrapin":
        retreat = [
            move("body", 0, 1), move("head", 0, 1, 3),
            move("tail", 0, -.1, -4),
            move("left_arm", -3, -.1, 3), move("right_arm", 3, -.1, 3),
            move("left_leg", -3, -.1, -2), move("right_leg", 3, -.1, -2),
            turn("left_arm", 0, 0, -90), turn("right_arm", 0, 0, 90),
            turn("left_leg", 0, 0, -90), turn("right_leg", 0, 0, 90),
        ]
        hold("retreat", 5, *retreat)
        hold("spin", 5, *retreat)
    elif kind == "caiman":
        hold("hold", 5, move("head", 0, 0, 2), move("bottomJaw", 0, 1),
             turn("topJaw", -15), turn("bottomJaw", 25))
        hold("sit", 5, turn("head", 10, -20), turn("body", 0, 10),
             move("tail1", -1, 0, -1), turn("tail1", 0, 40),
             turn("tail2", 0, 40), turn("tail3", 0, 50))
        hold("swim", 5, turn("rightArm", 75, 0, 60),
             turn("leftArm", 75, 0, -60), turn("rightLeg", 75, 0, 60),
             turn("leftLeg", 75, 0, -60))
    elif kind == "rain_frog":
        # Original neutral tongue is retracted by three model pixels.
        next(p for p in data["parts"] if p["name"] == "tongue")["pivot"][2] += 3
        hold("burrowed", 5, move("body", 0, 5))
        hold("attack", 5, move("tongue", 0, 0, -3),
             move("body", 0, 0, -2), turn("body", -10),
             *(turn(p, 10) for p in ("left_arm", "right_arm", "left_leg", "right_leg")),
             move("left_leg", 0, -1), move("right_leg", 0, -1))
        hold("stance", 5, move("body", 0, -2), scale("body", 1.125, 1.375, 1.125),
             *(move(p, 0, 2) for p in ("left_arm", "right_arm", "left_leg", "right_leg")),
             move("left_eye", 0, -1), move("right_eye", 0, -1))
        hold("dancing", 5, move("body", 0, -2),
             move("left_leg", 0, .7), move("right_leg", 0, .7))
    elif kind == "mudskipper":
        next(p for p in data["parts"] if p["name"] == "dorsalFin")["pivot"][1] += 2
        hold("display", 5, move("dorsalFin", 0, -2), turn("dorsalFin", -10),
             turn("head", -10), turn("tail", 20), turn("tailFin", 10),
             turn("rightFin", -10), turn("leftFin", -10),
             move("head", 0, -.5), move("leftFin", 0, -.5), move("rightFin", 0, -.5))
        hold("sit", 5, turn("head", 0, -10), turn("tail", 0, 30),
             turn("tailFin", 0, 10), turn("leftFin", 0, -20),
             turn("rightFin", 0, -20), move("rightFin", .5),
             move("leftFin", 0, 0, 1))
    elif kind == "guster":
        # Closed orbit and eye-height samples. The continuous unwrapped
        # yaw terms require a separate angular clock in the Companion.
        frames = []
        for i in range(1, 64):
            t = math.tau * i / 63
            frames.append({"ticks": 1, "transforms": [
                move("tornado", 2 * math.cos(3*t), 0, 2 * math.sin(3*t)),
                move("root", 0, 3 * (math.sin(t) - 1)),
                move("eyes", 0, -3.2 * (math.sin(t) - 1), -2 - math.cos(t)),
                move("eye_left", 0, .9 * math.sin(t - 2)),
                move("eye_right", 0, .9 * math.sin(t + 2)),
            ]})
        anim["vortex"] = frames
        data["loop_poses"] = ["vortex"]
    if held:
        data["hold_final_poses"] = held


def build(kind, rig, source, model_data):
    stems = tuple(stem for _, stem, _ in rig["textures"])
    data = model_data(normalize(kind, source), rig["class"], stems)
    names = {p["name"] for p in data["parts"]}
    roots = [p["name"] for p in data["parts"] if "parent" not in p]
    cubes = sum(len(p["cubes"]) for p in data["parts"])
    if (roots != ["root"] or len(names) != rig["bones"]
            or len(data["parts"]) != rig["bones"] or cubes != rig["cubes"]):
        raise ValueError(f"{kind}: reviewed source hierarchy mismatch")
    data["shadow_radius"] = rig["shadow"]
    data["scale"] = rig["scale"]
    data["cycles"] = cycles(kind, source, names)
    labels = {label: path for (label, _, _), path in
              zip(rig["textures"], data["textures"], strict=True)}
    overlays = OVERLAYS.get(kind, set())
    data["variant_textures"] = {
        label: path for label, path in labels.items()
        if label != "base" and label not in overlays
    }
    if overlays:
        data["overlay_textures"] = {key: labels[key] for key in sorted(overlays)}
        data["overlay_mode"] = (
            "translucent" if kind == "alligator_snapping_turtle" else "cutout")
    if kind in BABY:
        if not BABY[kind].keys() <= names:
            raise ValueError(f"{kind}: missing juvenile bones")
        data["baby_bone_scales"] = {
            part: [factor] * 3 for part, factor in BABY[kind].items()}
    poses(kind, data)
    for frames in data["keyframes"].values():
        if not frames or sum(frame["ticks"] for frame in frames) > 12000:
            raise ValueError("invalid animation duration")
        for frame in frames:
            if not 1 <= frame["ticks"] <= 1200:
                raise ValueError("invalid frame duration")
            for transform in frame["transforms"]:
                if transform["part"] not in names:
                    raise ValueError(f"{kind}: missing animated bone")
    return data


def emit(kind, rig, output, model, renderer, textures, load_texture,
         all_assets, checked_java, model_data, git_blob_id):
    if kind not in PROFILES or rig is not PROFILES[kind]:
        raise ValueError("unexpected reptile profile")
    source = checked_java(model, rig["model"])
    checked_java(renderer, rig["renderer"])
    data = build(kind, rig, source, model_data)
    target = PREFIX + f"moddedmc/mob_models/{kind}.json"
    if target in output.NameToInfo:
        raise ValueError(f"duplicate source rig: {target}")
    checked = {}
    for path, (_, stem, digest) in zip(textures, rig["textures"], strict=True):
        if path != PREFIX + f"textures/entity/{stem}.png" or path in checked:
            raise ValueError(f"ambiguous reptile texture: {path}")
        raw = load_texture(path)
        if git_blob_id(raw) != digest:
            raise ValueError(f"wrong release texture: {path}")
        if all_assets:
            output.getinfo(path)
        elif path in output.NameToInfo:
            raise ValueError(f"duplicate reptile texture: {path}")
        checked[path] = raw
    payload = json.dumps(data, separators=(",", ":"), allow_nan=False)
    if not all_assets:
        for path, raw in checked.items():
            output.writestr(path, raw, compress_type=ZIP_STORED)
    output.writestr(target, payload)


def stage_archive(source, output, names, source_root, all_assets,
                  source_models, emit_variant_rig, read_asset):
    root = source_root.resolve(strict=True)
    for kind, rig in PROFILES.items():
        cls = rig["class"]
        model = root / source_models / f"Model{cls}.java"
        renderer = root / source_models.parent / "render" / f"Render{cls}.java"
        paths = [PREFIX + f"textures/entity/{stem}.png"
                 for _, stem, _ in rig["textures"]]
        if not (model.exists() or renderer.exists() or any(p in names for p in paths)):
            continue
        for path in (model, renderer):
            if not path.resolve(strict=True).is_relative_to(root):
                raise ValueError("reviewed source escapes supplied directory")
        emit_variant_rig(kind, rig, output, model, renderer, paths,
                         lambda p: read_asset(source, p), all_assets)
