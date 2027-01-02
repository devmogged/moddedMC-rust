"""Pinned Alex's Mobs 1.22.9 source rigs and motion profiles."""
from pathlib import Path
from zipfile import ZIP_STORED
import copy
import hashlib
import json
import math
import re
import stat

REVISION = "4733c6f994a3aaa266168045c3dba7d69018d471"
JAVA = "src/main/java/com/github/alexthe666/alexsmobs/client/"
RES = "src/main/resources/"
PREFIX = "assets/alexsmobs/"
TEX = PREFIX + "textures/entity/"
MODEL = PREFIX + "moddedmc/mob_models/"

# class -> Git blob, texture width, number of joints, number of cuboids
MODELS = {
    "BananaSlug": ("baaa84167158e66d1b05bdc27ce9169fe9124338", 64, 6, 5),
    "LeafcutterAnt": ("c1a90ac48e844bafa510028a7186f640a6b9a1b6", 32, 15, 13),
    "LeafcutterAntQueen": ("3847bf189aba3d30469adde681f761d3e9ad2208", 128, 13, 12),
    "TarantulaHawk": ("8a70b52df90f3bca6cb6852ff76a7b72daea9a1c", 128, 17, 16),
    "TarantulaHawkBaby": ("39c27e167c7b34fb56f6598989820e8cbe323fae", 64, 3, 2),
    "WarpedMosco": ("7de33c39e563b76807bb6e12154b5215d65ff4b1", 128, 31, 27),
    "Enderiophage": ("6a93078162324e10c8bd8a5cd9f85329ee3f8df4", 128, 19, 12),
    "Mimicube": ("1d22351cfbc43749c28f874f38facb9c2079a8a7", 64, 6, 5),
    "CombJelly": ("6fd5a0823371172f0ee656fc54416bcf73b440cb", 64, 3, 2),
    "Endergrade": ("b2941658d2b0f137b5a84cda5fc702bc978c4026", 64, 12, 11),
    "Flutter": ("d382f91d414b290c84036140f746a9b3f1c32f85", 64, 12, 11),
    "FlutterPotted": ("6ab5fb5660a0247e7c0c9e42626094557f7f119e", 64, 11, 11),
}

RENDERERS = {
    "BananaSlug": "383d0c103303408abc7bcad3e960322349e4aba6",
    "LeafcutterAnt": "924df2762382ffd2ebb879267f153928059ee2d6",
    "TarantulaHawk": "1a224d96476bd9f6ce8a98b58d7bd8b61767946e",
    "WarpedMosco": "2a7145fa69310c6f6a9cdb7bb97642425ccb8766",
    "Enderiophage": "005e5416cdf6b1a41d339c6a6dcd0a0670533c86",
    "Mimicube": "60960765eb600f491ca48bbeb9cf0027dc4f8ac7",
    "CombJelly": "4ea1d0ae2717fce7d4fdad0dc8fced22f896327d",
    "Endergrade": "a7c07962643270baef6acc34f42c9d53bdf0741c",
    "Flutter": "4cf54147d3b1a2b8af23cf080d0d4a923c2a6849",
}

LAYERS = {
    "layer/LayerLeafcutterAntLeaf": "b19210fa71439f348a620285179a317839dc19ba",
    "layer/LayerEndergradeSaddle": "1cf588e65d4e39e98c9e20b8525a73b249e485f6",
    "layer/LayerMimicubeTexture": "f80f0cd2957fd0cc6de1dd2be74549e74255c009",
    "layer/LayerMimicubeHeldItem": "f8120b4b828ed9722a93d38d55e0f49c01976cd1",
    "layer/LayerMimicubeHelmet": "db382db583d59861910f67db04f602dbe40ebcc5",
    "layer/LayerBasicGlow": "9a5c2239c01db80ee5de3eda6b087a7e5bfc89cf",
    "AMRenderTypes": "6c6bc4311e031093b7b9f336278afa0c9711f03d",
}

TEXTURES = {
    "banana_slug/banana_slug_0": "a68a5d181282c28c85422963dd78f9a5cc6ee96a",
    "banana_slug/banana_slug_1": "0de431008a49fac491f75d2a9bb4bf4362f0b990",
    "banana_slug/banana_slug_2": "e49830c21337821d5e1fab7369caabfca18c8b04",
    "banana_slug/banana_slug_3": "a7916e214a188cc3aed2ecf16fc15c7e097d2c7c",
    "banana_slug/banana_slug_slime": "134b82c4c23b2e1e070d477920d3869684bcd6d8",
    "leafcutter_ant": "031b510bbf9a6775efbe2bb8432a269ac4bfb133",
    "leafcutter_ant_queen": "88f367df6faa19c9db0a635c761ef775df8edfd4",
    "leafcutter_ant_angry": "baa5d0f17e5bfdaee63871b5ed9035f8649b402e",
    "leafcutter_ant_queen_angry": "6c41bff49790e96c030ca7057ca59278f9742260",
    "leafcutter_ant_leaf_0": "fbc69a132cd809fd2e5521242bb3a63a0931ca41",
    "leafcutter_ant_leaf_1": "956be2835b2be3ad5627ce3e6d71c7b5452af726",
    "leafcutter_ant_leaf_2": "d85d08c65c2f8ac4366c444dbbbd5767b3daf539",
    "tarantula_hawk": "91c35f455787a17d930c84f740a04c47f0406655",
    "tarantula_hawk_angry": "62cf26303df893f9c3b09dd9ad10915ba007af8e",
    "tarantula_hawk_nether": "f776502350dbe2486dd7c24c8c500bd7b117d539",
    "tarantula_hawk_nether_angry": "91db6e5083756ec0707dfdea1e4577c01bdfd6db",
    "tarantula_hawk_baby": "b863750a987aa4d9aa61b068b88867abdf5d44ac",
    "warped_mosco": "a0465c7012ac569b6303f0c938b759a3c489d21a",
    "warped_mosco_glow": "b8432fdb56f1b007f59ee84fc255e4048da16fde",
    "enderiophage": "a8e6884ea0c5c6588a59c05fbc6a3b411399ac05",
    "enderiophage_glow": "5dee0c4cb50478b88ed3c355d387b8821baabd73",
    "enderiophage_overworld": "57b8afb2b63149d158ceff1b6abc1aa6fc157568",
    "enderiophage_overworld_glow": "51a9f40ea5ac73427fdb9e61487527250af3edd8",
    "enderiophage_nether": "a4d4a22d702983d0f05c145cf6ffb073c51cf2d3",
    "enderiophage_nether_glow": "fb11d35ea38c737dc41778832a7f4face35f335c",
    "mimicube": "bdca0bb414b26f0e64c6de6227e7737cfe50f909",
    "mimicube_outer": "a6401dead75210d3402e48c4536773ffef4a5487",
    "comb_jelly_blue": "24b6cbf468f47f5dcca26d24187ea583d577849c",
    "comb_jelly_green": "0fd82ed143008816a2a9462d4be8190a6c97f346",
    "comb_jelly_red": "c3f95be464d64017be0a162ea90ad5d65d94f2de",
    "comb_jelly_overlay": "c57cc4ed01190232709dbe82b1db6be09c3c1cc7",
    "rainbow_jelly_overlays/glint_rainbow": "1c3f70a683fc3f809d660fcb8de4e557042677d3",
    "endergrade": "37535c1a8db922de6f762c936efcbd569be9a9d1",
    "endergrade_saddle": "ce2c4fc4a2ea8dd1666ec9925a3b743d3e42f183",
    "flutter": "a4a3cbb466d99229ef7a11bb06c892074c97ab7a",
    "flutter_eyes": "519845874679ba252d043bf4ae56da2fdb6fa83d",
}

# Primary class, additional model, shadow, model scale, variants, layers,
# auxiliary textures. The first variant supplies the default texture.
PROFILES = {
    "banana_slug": (
        "BananaSlug", None, .2, .9,
        {str(i): f"banana_slug/banana_slug_{i}" for i in range(4)},
        (), ("banana_slug/banana_slug_slime",)),
    "leafcutter_ant": (
        "LeafcutterAnt", "LeafcutterAntQueen", .25, 1.,
        {"worker": "leafcutter_ant", "queen": "leafcutter_ant_queen",
         "angry": "leafcutter_ant_angry",
         "queen_angry": "leafcutter_ant_queen_angry"},
        ("layer/LayerLeafcutterAntLeaf",),
        tuple(f"leafcutter_ant_leaf_{i}" for i in range(3))),
    "tarantula_hawk": (
        "TarantulaHawk", "TarantulaHawkBaby", .5, 1.,
        {"adult": "tarantula_hawk", "angry": "tarantula_hawk_angry",
         "nether": "tarantula_hawk_nether",
         "nether_angry": "tarantula_hawk_nether_angry",
         "baby": "tarantula_hawk_baby"}, (), ()),
    "warped_mosco": (
        "WarpedMosco", None, 1., 1.,
        {"base": "warped_mosco"}, (), ("warped_mosco_glow",)),
    "enderiophage": (
        "Enderiophage", None, .5, .8,
        {"end": "enderiophage", "overworld": "enderiophage_overworld",
         "nether": "enderiophage_nether"}, ("AMRenderTypes",),
        ("enderiophage_glow", "enderiophage_overworld_glow",
         "enderiophage_nether_glow")),
    "mimicube": (
        "Mimicube", None, .5, 1., {"base": "mimicube"},
        ("layer/LayerMimicubeTexture", "layer/LayerMimicubeHeldItem",
         "layer/LayerMimicubeHelmet"), ("mimicube_outer",)),
    "comb_jelly": (
        "CombJelly", None, .3, 1.,
        {c: "comb_jelly_" + c for c in ("blue", "green", "red")},
        ("AMRenderTypes",),
        ("comb_jelly_overlay", "rainbow_jelly_overlays/glint_rainbow")),
    "endergrade": (
        "Endergrade", None, .6, 1.2, {"base": "endergrade"},
        ("layer/LayerEndergradeSaddle",), ("endergrade_saddle",)),
    "flutter": (
        "Flutter", "FlutterPotted", .25, 1.,
        {"base": "flutter", "potted": "flutter"},
        ("layer/LayerBasicGlow",), ("flutter_eyes",)),
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def blob(data):
    return hashlib.sha1(
        b"blob " + str(len(data)).encode() + b"\0" + data,
        usedforsecurity=False).hexdigest()


def stems(kind):
    profile = PROFILES[kind]
    return tuple(dict.fromkeys((*profile[4].values(), *profile[6])))


def inputs(kind=None):
    result = {}
    for k in ([kind] if kind is not None else PROFILES):
        cls, alt, _, _, _, layers, _ = PROFILES[k]
        for name in (cls, alt):
            if name:
                result[JAVA + "model/Model" + name + ".java"] = MODELS[name][0]
        result[JAVA + "render/Render" + cls + ".java"] = RENDERERS[cls]
        for layer in layers:
            result[JAVA + "render/" + layer + ".java"] = LAYERS[layer]
        for stem in stems(k):
            result[RES + TEX + stem + ".png"] = TEXTURES[stem]
    return result


def checked(root, relative, digest):
    root = Path(root).resolve(strict=True)
    path = (root / relative).resolve(strict=True)
    require(path.is_relative_to(root), f"source escape: {relative}")
    limit = (8 << 20) if relative.endswith(".png") else (1 << 20)
    info = path.stat()
    require(stat.S_ISREG(info.st_mode) and info.st_size <= limit,
            f"invalid input: {relative}")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    require(len(data) <= limit, f"oversized input: {relative}")
    if relative.endswith(".java"):
        data = data.replace(b"\r\n", b"\n")
    require(blob(data) == digest, f"wrong release blob: {relative}")
    return data


def resource(stem):
    return "alexsmobs:textures/entity/" + stem + ".png"


def normalize_mosco(source):
    """Expand only the reviewed finite loop, helper and static frame calls."""
    helper = re.search(
        r"private void suckPose\(\)\s*\{([^{}]+)\}", source)
    require(helper is not None, "missing Mosco suckPose")
    loop = re.compile(r"for\s*\(int i = 0; i < 5; i\+\+\)\s*\{([^{}]+)\}")
    matches = list(loop.finditer(source))
    require(len(matches) == 1, "unexpected Mosco loop")
    match = matches[0]
    body = match[1]
    require(body.count("i % 2 == 0 ? -1 : 0") == 1
            and body.count("i % 2 == 0 ? 4 : 0") == 1,
            "unexpected Mosco alternating move")
    expanded = "".join(
        body.replace("i % 2 == 0 ? -1 : 0", "-1" if i % 2 == 0 else "0")
            .replace("i % 2 == 0 ? 4 : 0", "4" if i % 2 == 0 else "0")
        for i in range(5))
    source = source[:match.start()] + expanded + source[match.end():]
    require(source.count("suckPose();") == 6, "Mosco helper count")
    source = source.replace("suckPose();", helper[1])
    hold = re.compile(
        r"(animator\.startKeyframe\(\d+\);)"
        r"((?:(?!animator\.endKeyframe\(\);).)*?)"
        r"(animator\.endKeyframe\(\);)\s*"
        r"animator\.setStaticKeyframe\((\d+)\);", re.S)

    def repeat(m):
        return (m[1] + m[2] + m[3] +
                f"\nanimator.startKeyframe({m[4]});" + m[2] + m[3])

    source, count = hold.subn(repeat, source)
    require(count == 4 and "setStaticKeyframe(" not in source,
            "unexpected Mosco static frame count")
    return source


def extract(model_data, source, cls, texture_names, inflation=0.):
    digest, size, joints, cubes = MODELS[cls]
    require(blob(source.encode()) == digest, f"unverified model: {cls}")
    if cls == "CombJelly":
        require(inflation in (0., .05), "unsupported jelly inflation")
        require(source.count("public ModelCombJelly(float f)") == 1,
                "unexpected Comb Jelly constructor")
        source = source.replace("public ModelCombJelly(float f)",
                                "public ModelCombJelly()")
        source, n = re.subn(r", f, false\);",
                            f", {inflation}, false);", source)
        require(n == 2, "unexpected Comb Jelly cuboid count")
    if cls == "WarpedMosco":
        source = normalize_mosco(source)
    data = model_data(source, cls, texture_names)
    parts = data["parts"]
    require(data["texture_size"] == [size, size], f"{cls} texture size")
    require(len(parts) == joints and sum(len(p["cubes"]) for p in parts) == cubes,
            f"{cls} incomplete geometry")
    require([p["name"] for p in parts if "parent" not in p] == ["root"],
            f"{cls} invalid root")
    if cls.startswith("LeafcutterAnt"):
        require([f["ticks"] for f in data["keyframes"]["bite"]] == [5, 5, 3],
                "ant bite frames")
    if cls == "WarpedMosco":
        expected = {"punch_r": 25, "punch_l": 25, "slam": 35,
                    "suck": 60, "spit": 50}
        actual = {k: sum(f["ticks"] for f in frames)
                  for k, frames in data["keyframes"].items()}
        require(actual == expected, f"unexpected Mosco frames: {actual}")
    return data


def cycles(cls):
    """Citadel rotation channels representable by Companion RigCycle."""
    result = []

    def add(part, axis, frequency, amplitude, phase=0., bias=0.,
            inverted=False, clock="entity"):
        # Citadel inversion applies to both rotation and weight.
        if amplitude < 0:
            amplitude = -amplitude
            inverted = not inverted
            bias = -bias
        result.append(dict(part=part, axis=axis, clock=clock,
                           frequency=frequency, amplitude=amplitude,
                           phase=phase, bias=bias, inverted=inverted))

    def stride(part, axis, freq, amp, phase=0., bias=0., inv=False):
        add(part, axis, freq, amp, phase, bias, inv, "stride")

    if cls == "BananaSlug":
        for side in ("left", "right"):
            name = side + "Antenna"
            add(name, "yaw", .25, .05, 1, .1, side == "left")
            add(name, "pitch", .25, .125, 3, .1, True)
        stride("tail", "yaw", 1, .2, 3, 0, True)
    elif cls in ("LeafcutterAnt", "LeafcutterAntQueen"):
        queen = cls.endswith("Queen")
        for side in ("left", "right"):
            name = "antenna_" + side
            add(name, "yaw", .25, .25, 1, .1, side == "left")
            add(name, "pitch", .25, .0625, -1, -.05)
        front = "legront" if queen else "legfront"
        for name, amp, phase, weight, roll_phase, roll_weight in (
            ("legback_right", 1.2, 0, .2, -1.5, .4),
            (front + "_right", 1, 0, -.3, -1.5, .4),
            ("legmid_left", 1, 0, 0, -1.5, -.4),
            ("legback_left", -1.2, 2, -.2, .5, -.4),
            (front + "_left", -1, 2, .3, 3.5, -.4),
            ("legmid_right", -1, 2, 0, .5, .4),
        ):
            stride(name, "yaw", 1, amp, phase, weight)
            stride(name, "roll", 1, .8, roll_phase, roll_weight)
        stride("abdomen", "yaw", 1, .4 if queen else .2, 3)
    elif cls == "TarantulaHawk":
        for side in ("left", "right"):
            right = side == "right"
            add("antenna_" + side, "roll", .25, .25, 1, 0, right)
            add("antenna_" + side, "pitch", .25, .5, -1, 0, right)
            add("fang_" + side, "roll", .25, -.125 if right else .125, -1)
        add("abdomen", "pitch", .25, .1, 0, .1, True)
    elif cls == "TarantulaHawkBaby":
        add("head", "pitch", .25, .075, -1)
        stride("head", "pitch", 1, .075, -1)
    elif cls == "WarpedMosco":
        for side in ("left", "right"):
            for joint in ("antenna", "shoulder", "hand"):
                add(joint + "_" + side, "pitch", .1, .1,
                    1 if joint == "hand" else 0, -.1)
            add("shoulder_" + side, "roll", .1, .05, 0, -.1,
                side == "right")
            for pos in ("front", "back"):
                back = pos == "back"
                add("leg" + pos + "_" + side, "pitch", .1, .1, 1, -.1, back)
                add("knee" + pos + "_" + side, "pitch", .1, .1, 1, -.1,
                    not back)
        add("head", "pitch", .1, .025, -1, .05)
        add("chest", "pitch", .1, .015, -2, .05)
    elif cls == "Enderiophage":
        for side in ("left", "right"):
            left = side == "left"
            for pos in ("front", "mid", "back"):
                name = "tail" + pos + "_" + side
                add(name, "roll", .25, .1, -2, .5, left)
                if pos != "mid":
                    add(name, "pitch", .25, .1, -2, .25, pos == "front")
    elif cls == "Mimicube":
        add("innerbody", "roll", .13, .05, 2)
    elif cls == "Endergrade":
        stride("tail", "yaw", 1.7, .35)
    elif cls in ("Flutter", "FlutterPotted"):
        for name in ("front_petal", "back_petal"):
            add(name, "pitch", .25, .1, 1, .1, True)
        add("right_petal", "roll", .25, .1, 1, .1)
        add("left_petal", "roll", .25, .1, 1, .1, True)
    elif cls != "CombJelly":
        raise ValueError(f"unreviewed cycles: {cls}")
    return result


def rescale_geometry(data, factor):
    """Normalize pixel grids while preserving the original PNG and root pivot.

    The native root sample supplies the reciprocal scale. Local translations,
    cube inflation and UV pixel offsets must follow the same conversion.
    """
    if factor == 1:
        return
    for part in data["parts"]:
        if "parent" in part:
            part["pivot"] = [v * factor for v in part["pivot"]]
        for cube in part["cubes"]:
            for field in ("uv", "origin", "size"):
                cube[field] = [v * factor for v in cube[field]]
            cube["inflate"] *= factor
    for frames in data["keyframes"].values():
        for frame in frames:
            for tr in frame["transforms"]:
                if tr["operation"] == "move":
                    tr["value"] = [v * factor for v in tr["value"]]
    data["texture_size"] = [n * factor for n in data["texture_size"]]


def merge(data, other, prefix):
    require(data["texture_size"] == other["texture_size"],
            "mixed texture grids")
    other = copy.deepcopy(other)
    for p in other["parts"]:
        p["name"] = prefix + p["name"]
        if "parent" in p:
            p["parent"] = prefix + p["parent"]
    for row in other.get("cycles", []):
        row["part"] = prefix + row["part"]
    data["parts"].extend(other["parts"])
    data["cycles"].extend(other.get("cycles", []))
    for key, frames in other["keyframes"].items():
        require(key in data["keyframes"], "unpaired alternate animation")
        base = data["keyframes"][key]
        require(len(base) == len(frames), "alternate animation length")
        for a, b in zip(base, frames, strict=True):
            require(a["ticks"] == b["ticks"], "alternate animation timing")
            for tr in b["transforms"]:
                tr["part"] = prefix + tr["part"]
            a["transforms"].extend(b["transforms"])


def validate(data):
    names = [p["name"] for p in data["parts"]]
    require(len(set(names)) == len(names) <= 256, "invalid joint count")
    require(all(re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", n) for n in names),
            "invalid joint identifier")
    require(set(data.get("hidden", [])) <= set(names), "unknown hidden joint")
    require(sum(len(p["cubes"]) for p in data["parts"]) <= 2048,
            "cuboid limit")
    channels = set()
    for row in data["cycles"]:
        key = row["part"], row["axis"], row["clock"]
        require(key not in channels and key[0] in names, f"invalid cycle {key}")
        require(key[1] in ("pitch", "yaw", "roll", "bounce_y")
                and key[2] in ("stride", "entity"), "invalid cycle mode")
        require(0 <= row["frequency"] <= 32 and 0 <= row["amplitude"] <= 16
                and abs(row["phase"]) <= 32 and abs(row["bias"]) <= 16,
                "cycle bounds")
        channels.add(key)
    require(len(channels) <= 64, "cycle limit")
    for field in ("variant_textures", "overlay_textures"):
        require(set(data.get(field, {}).values()) <= set(data["textures"]),
                "unlisted texture")
    for layer in data.get("materials", {}).values():
        require(layer["texture"] in data["textures"]
                and set(layer["parts"]) <= set(names) and layer["parts"],
                "invalid material")
    for frames in data["keyframes"].values():
        for frame in frames:
            require(1 <= frame["ticks"] <= 1200, "bad frame duration")
            require(all(t["part"] in names for t in frame["transforms"]),
                    "unknown frame joint")
    json.dumps(data, allow_nan=False)


def descriptor(kind, model_data, sources):
    cls, alt, shadow, scale, variants, _, _ = PROFILES[kind]
    texture_names = stems(kind)

    def read_model(name, inflation=0.):
        source = sources[JAVA + "model/Model" + name + ".java"]
        result = extract(model_data, source, name, texture_names, inflation)
        result["cycles"] = cycles(name)
        return result

    data = read_model(cls)
    data.update(shadow_radius=shadow, scale=scale,
                variant_textures={k: resource(v) for k, v in variants.items()})

    if alt:
        other = read_model(alt)
        if kind == "leafcutter_ant":
            rescale_geometry(data, 4)
            prefix = "queen_"
        elif kind == "tarantula_hawk":
            rescale_geometry(other, 2)
            prefix = "baby_"
        else:
            prefix = "potted_"
        merge(data, other, prefix)
        # Both roots are explicitly selected by one native part sample.
        # No second body is visible before the first authoritative sample.
        data["hidden"] = ["root", prefix + "root"]

    def material(label, stem, mode, parts=None):
        if parts is None:
            parts = [p["name"] for p in data["parts"]]
        data.setdefault("materials", {})[label] = {
            "texture": resource(stem), "mode": mode, "parts": parts}

    if kind == "leafcutter_ant":
        data["hidden"].append("leaf")
        data["overlay_mode"] = "cutout"
        data["overlay_textures"] = {
            f"leaf_{i}": resource(f"leafcutter_ant_leaf_{i}") for i in range(3)}
        data["baby_bone_scales"] = {
            "head": [1.5] * 3, "queen_head": [1.5] * 3}
    elif kind == "banana_slug":
        data["overlay_textures"] = {
            "slime": resource("banana_slug/banana_slug_slime")}
        data["overlay_mode"] = "translucent"
    elif kind == "warped_mosco":
        material("glow", "warped_mosco_glow", "emissive")
    elif kind == "enderiophage":
        data["overlay_textures"] = {
            label: resource(stem + "_glow") for label, stem in variants.items()}
        data["overlay_mode"] = "translucent"
        body = next(p for p in data["parts"] if p["name"] == "body")
        body["pivot"][1] += 8
    elif kind == "mimicube":
        material("outer", "mimicube_outer", "translucent")
    elif kind == "comb_jelly":
        data["base_parts"] = [p["name"] for p in data["parts"]]
        stripe = read_model(cls, .05)
        merge(data, stripe, "stripe_")
        material("stripes", "comb_jelly_overlay", "cutout",
                 ["stripe_body", "stripe_inner_body"])
        # RigCycle does not implement Citadel's non-bouncing bob or scale.
        # Sample the reviewed water cycle at integer ticks for the existing
        # loop_poses mechanism. Its period is rounded to 63 game ticks.
        frames = []
        for tick in range(1, 64):
            angle = tick * math.tau / 63
            width = .95 + math.sin(angle) * .1
            height = .95 + math.cos(angle) * .1
            transforms = []
            for part in ("body", "stripe_body"):
                transforms.extend((
                    {"operation": "scale", "part": part,
                     "value": [width, height, width]},
                    {"operation": "move", "part": part,
                     "value": [0, math.sin(angle) - 1, 0]},
                ))
            frames.append({"ticks": 1, "transforms": transforms})
        data["keyframes"]["swim"] = frames
        data["loop_poses"] = ["swim"]
    elif kind == "endergrade":
        data["overlay_mode"] = "cutout"
        data["overlay_textures"] = {"saddled": resource("endergrade_saddle")}
        data["baby_bone_scales"] = {"head": [1.75] * 3}
    elif kind == "flutter":
        material("eyes", "flutter_eyes", "emissive")
    validate(data)
    return data


def prepare(kind, root, model_data, load_texture=None):
    sources, pixels = {}, {}
    for relative, digest in inputs(kind).items():
        if relative.endswith(".java"):
            sources[relative] = checked(root, relative, digest).decode("utf-8")
        else:
            path = relative.removeprefix(RES)
            raw = (checked(root, relative, digest) if load_texture is None
                   else load_texture(path))
            require(len(raw) <= 8 << 20 and blob(raw) == digest,
                    f"wrong release texture: {path}")
            require(raw.startswith(b"\x89PNG\r\n\x1a\n"), f"invalid PNG: {path}")
            pixels[path] = raw
    return descriptor(kind, model_data, sources), pixels


def stage_invertebrates(source, output, names, source_root, all_assets,
                        model_data, read_asset):
    """Called directly inside the existing stage_variant_rigs transaction."""
    root = Path(source_root).resolve(strict=True)
    pending = {}
    existing = set(output.namelist())
    for kind, profile in PROFILES.items():
        primary, alt = profile[:2]
        triggers = [JAVA + "model/Model" + primary + ".java",
                    JAVA + "render/Render" + primary + ".java"]
        if alt:
            triggers.append(JAVA + "model/Model" + alt + ".java")
        if (not any((root / path).exists() for path in triggers)
                and not any(TEX + s + ".png" in names for s in stems(kind))):
            # Preserve existing narrow synthetic staging fixtures.
            continue
        data, pixels = prepare(kind, root, model_data,
                               lambda path: read_asset(source, path))
        target = MODEL + kind + ".json"
        require(target not in existing and target not in pending,
                f"duplicate source rig: {target}")
        pending[target] = json.dumps(data, separators=(",", ":"),
                                     allow_nan=False).encode()
        for path, raw in pixels.items():
            if all_assets:
                require(path in existing, f"missing staged texture: {path}")
                output.getinfo(path)
            else:
                require(path not in existing, f"duplicate staged texture: {path}")
                require(path not in pending or pending[path] == raw,
                        f"conflicting texture: {path}")
                pending[path] = raw
    for path, raw in pending.items():
        if path.endswith(".png"):
            output.writestr(path, raw, compress_type=ZIP_STORED)
        else:
            output.writestr(path, raw)
