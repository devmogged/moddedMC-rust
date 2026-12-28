"""Reviewed Alex's Mobs 1.22.9 multipart living rigs.

The original models, textures and renderer sources remain private inputs.
"""
import copy
import json
import os
from pathlib import Path
import re
import tempfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

JAVA = "src/main/java/com/github/alexthe666/alexsmobs/"
PREFIX = "assets/alexsmobs/"
ENTITY = PREFIX + "textures/entity/"
JAVA_BLOBS = {'client/model/ModelBoneSerpentHead': '5170aedd4f37abf6d4bf8dd0a306290212c110e6', 'client/model/ModelBoneSerpentBody': 'f1983ea6847c3214055e3482368522d311166d4a', 'client/model/ModelBoneSerpentTail': 'd01f28d5d07354a6253cfe90ce7887f83352e248', 'client/render/RenderBoneSerpent': '76848676b9e9ad9553ffea2b21bfd6dfb0c7a444', 'client/render/RenderBoneSerpentPart': '319b42451cabf8453dea37a820059de98d58469b', 'client/model/ModelVoidWorm': 'ba533c1ed44c78cf1809f5e77f56943adf94f62c', 'client/model/ModelVoidWormBody': 'e71f6be5314ae80ec9d79ebde65ee0d680392fe5', 'client/model/ModelVoidWormTail': '94b96abc2d0f2f78c06b996d4fa42aacbfe00f05', 'client/render/RenderVoidWormHead': '6567380e50a4c599911a1407eae80a184fbdd910', 'client/render/RenderVoidWormBody': '23a9634e974b99a7c531611aa3656f9f85cc3c9c', 'client/render/layer/LayerVoidWormGlow': '2bf783b7d9dc3148ac07118ac775488a717026a3', 'client/model/ModelAnaconda': '2810cb8a955095c4b566fecf1c35dab1e39ed61b', 'client/render/RenderAnaconda': '21e502c5fd2375626aa865d9b790d4000ef1ee73', 'client/render/RenderAnacondaPart': 'ebd1c135ffa2f64c4e8029e33af56f1a1948c7f0', 'entity/util/AnacondaPartIndex': 'c8d557d63b105b3abd639ed249e9b45ec1d30ade', 'entity/EntityBoneSerpent': '69cdfbdfb04eb865815e8bed458f76c31fde1ac6', 'entity/EntityBoneSerpentPart': 'a64c71e0c399f483b3d4a35a91b6e07f2c4189df', 'entity/EntityVoidWorm': '929702208b123c275fdac203977ac222985691cc', 'entity/EntityVoidWormPart': '9183762a0871f5ba9698ac07f4597afdb58c5f78', 'entity/EntityAnaconda': '5dc2d1ba9012d2a75ba16350156a4f323dfb1a17', 'entity/EntityAnacondaPart': '99d87f34795eebdec1ef41e82d047acf0ce33a8b'}
TEXTURE_BLOBS = {'bone_serpent_head': '6dad8f9c42e7460bd157b2c1dacffe41a611509a', 'bone_serpent_mid': '328cc5931ea35c38604255ae40dfb63d107bf3d9', 'bone_serpent_tail': 'eacd01569469c616e1ed77849fe53258fc15e7fe', 'void_worm/void_worm_head': '7901052749984a21eb3b1be5ffee6a5a35e555d9', 'void_worm/void_worm_head_glow': '7df1d46d04ed5fcc6312f948b80dda3c121a2b6c', 'void_worm/void_worm_body': '54a7cd7b5dd2042d0b9f7e4a3df05606a6257276', 'void_worm/void_worm_body_hurt': '60dd14851556f3e9bcfc8fb6a18b3d15b350b0a6', 'void_worm/void_worm_body_glow': 'a193a47969eb7f4748d4dcac417bc9c7cc167442', 'void_worm/void_worm_tail': '6bf857a15b56e6afb73b059dd3712a237c728b66', 'void_worm/void_worm_tail_hurt': '67092c28b82b29446cd52cec4767b00cc23820cd', 'void_worm/void_worm_tail_glow': '8f73a99b1fbaacad57ae7d3934834966828215bf', 'anaconda': '34995b41392e2e95f7a9fdc2ce08f05b16d2af4b', 'anaconda_shedding': '26f8fcf00662ee89361b747ef2ac588d66ddc080', 'anaconda_yellow': '78688d4b74abaafa1a0ab1360783c9211498c0a6', 'anaconda_yellow_shedding': '7018f0c53e9e8439f834fd3a5e179a72e72857d4'}
META_BLOBS = {'void_worm/void_worm_head_glow': 'ad9deaf006dce7e2cbafcdbf82395ad104807c2d', 'void_worm/void_worm_body_glow': 'ad9deaf006dce7e2cbafcdbf82395ad104807c2d', 'void_worm/void_worm_tail_glow': 'a6536b908d067a4263594fe64cb7684401cf3ace'}

WORM = "void_worm/void_worm_"
SNAKE = ("anaconda", "anaconda_shedding", "anaconda_yellow",
         "anaconda_yellow_shedding")
RIGS = {
    "bone_serpent": (
        (("", "BoneSerpentHead"),),
        ("BoneSerpent",),
        ("bone_serpent_head",),
    ),
    "bone_serpent_part": (
        (("body", "BoneSerpentBody"), ("tail", "BoneSerpentTail")),
        ("BoneSerpentPart",),
        ("bone_serpent_mid", "bone_serpent_tail"),
    ),
    "void_worm": (
        (("", "VoidWorm"),),
        ("VoidWormHead",),
        (WORM + "head", WORM + "head_glow"),
    ),
    "void_worm_part": (
        (("body", "VoidWormBody"), ("tail", "VoidWormTail")),
        ("VoidWormBody",),
        tuple(WORM + role + suffix for role in ("body", "tail")
              for suffix in ("", "_hurt", "_glow")),
    ),
    "anaconda": (
        (("head", "Anaconda"),),
        ("Anaconda",),
        SNAKE,
    ),
    "anaconda_part": (
        tuple((role, "Anaconda") for role in ("neck", "body", "tail")),
        ("AnacondaPart", "Anaconda"),
        SNAKE,
    ),
}


def source_paths(kind):
    models, renderers, textures = RIGS[kind]
    keys = {"client/model/Model" + cls for _, cls in models}
    keys.update("client/render/Render" + cls for cls in renderers)
    if kind.startswith("anaconda"):
        keys.add("entity/util/AnacondaPartIndex")
    if kind.startswith("void_worm"):
        keys.add("client/render/layer/LayerVoidWormGlow")
    return sorted(keys), textures


def source_specs():
    # Also expose the individual texture receipts to source-pack assemblers.
    result = {}
    for kind, (models, renderers, textures) in RIGS.items():
        cls = models[0][1]
        result[kind] = {
            "class": cls,
            "model": JAVA_BLOBS["client/model/Model" + cls],
            "renderer": JAVA_BLOBS["client/render/Render" + renderers[0]],
            "shadow": 1.0 if kind.startswith("void_worm") else 0.3,
            "textures": tuple((stem.rsplit("/", 1)[-1], stem, TEXTURE_BLOBS[stem])
                              for stem in textures),
        }
    return result


def confined(root, relative, limit):
    path = (root / relative).resolve(strict=True)
    if not path.is_relative_to(root) or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"invalid reviewed serpent input: {relative}")
    return path


def reviewed_sources(root, kind, checked_java):
    keys, _ = source_paths(kind)
    return {
        key: checked_java(confined(root, JAVA + key + ".java", 1 << 20),
                          JAVA_BLOBS[key])
        for key in keys
    }


def normalize_constructor(source, cls, role):
    """Reduce only the reviewed constructor overloads to the shared extractor grammar."""
    if cls == "Anaconda":
        match = re.search(
            r"public ModelAnaconda\(AnacondaPartIndex index\)\s*\{"
            r"(.*?)switch\s*\(index\)\s*\{(.*?)\}\s*"
            r"(root\.addChild\(part\);\s*this\.updateDefaultPose\(\);)\s*\}",
            source, re.S,
        )
        if not match:
            raise ValueError("unrecognized Anaconda constructor")
        cases = dict(re.findall(r"case\s+(\w+)\s*->\s*\{([^{}]*)\}", match[2]))
        if set(cases) != {"HEAD", "NECK", "BODY", "TAIL"}:
            raise ValueError("incomplete Anaconda model cases")
        body = match[1] + cases[role.upper()] + match[3]
        body = re.sub(r'new AdvancedModelBox\(this, "\s+jaw"\)',
                      'new AdvancedModelBox(this, "jaw")', body)
        return "public ModelAnaconda() {" + body + "}"
    if cls.startswith("VoidWorm"):
        signature = "public Model" + cls + "(float f)"
        if source.count(signature) != 1:
            raise ValueError("unrecognized Void Worm inflation parameter")
        source = source.replace(signature, "public Model" + cls + "()")
        # RenderVoidWormHead and RenderVoidWormBody instantiate the base at zero.
        source = re.sub(r",\s*f\s*-\s*0\.1F\s*,", ", -0.1F,", source)
        source = re.sub(r",\s*f\s*,", ", 0F,", source)
    return source


def texture(stem):
    return "alexsmobs:textures/entity/" + stem + ".png"


def anchor(name):
    return {"name": name, "pivot": [0, 24, 0], "rotation": [0, 0, 0], "cubes": []}


def combine(models):
    """One descriptor uses one texture size. Preserve local UVs and world dimensions."""
    target = max(model["texture_size"][0] for _, model in models)
    parts = []
    hidden = []
    groups = {}
    for role, model in models:
        width, height = model["texture_size"]
        if width != height or target % width:
            raise ValueError("unsupported mixed serpent atlas sizes")
        ratio = target // width
        prefix = role + "_"
        root = prefix + "anchor"
        parts.append(anchor(root))
        hidden.append(root)
        groups[role] = []
        for original in model["parts"]:
            part = copy.deepcopy(original)
            part["name"] = prefix + original["name"]
            if "parent" in original:
                part["parent"] = prefix + original["parent"]
            else:
                part["parent"] = root
                part["pivot"][1] -= 24
            part["pivot"] = [v * ratio for v in part["pivot"]]
            for cube in part["cubes"]:
                for field in ("uv", "size", "origin"):
                    cube[field] = [v * ratio for v in cube[field]]
                cube["inflate"] *= ratio
            if part["cubes"]:
                groups[role].append(part["name"])
            parts.append(part)
    return parts, hidden, groups, [target, target]


def glow_copies(data, groups):
    """Attach glow cubes to their original animated joints without duplicating motion."""
    originals = {p["name"]: p for p in data["parts"]}
    data["base_parts"] = list(originals)
    data["materials"] = {}
    for role, names in groups.items():
        copies = []
        for name in names:
            glow = name + "_glow"
            data["parts"].append({
                "name": glow, "parent": name, "pivot": [0, 0, 0],
                "rotation": [0, 0, 0],
                "cubes": copy.deepcopy(originals[name]["cubes"]),
            })
            copies.append(glow)
        data["materials"][role + "_glow"] = {
            "mode": "emissive", "texture": texture(WORM + role + "_glow"),
            "parts": copies,
        }
        if role != "head":
            data.setdefault("variant_hidden", {})[role + "_hurt"] = copies


def descriptor(kind, sources, model_data):
    roles, _, stems = RIGS[kind]
    models = []
    for role, cls in roles:
        source = sources["client/model/Model" + cls]
        model = model_data(normalize_constructor(source, cls, role), cls, stems)
        models.append((role, model))
    data = models[0][1]
    data["scale"] = 1.0
    data["shadow_radius"] = 1.0 if kind.startswith("void_worm") else 0.3
    if kind.endswith("_part"):
        parts, hidden, groups, size = combine(models)
        data.update(parts=parts, hidden=hidden, texture_size=size, keyframes={})
    if kind == "bone_serpent":
        data["cycles"] = [
            dict(part="jaw", axis="pitch", clock=clock, frequency=freq,
                 amplitude=amplitude, phase=-1.2, bias=0, inverted=False)
            for clock, freq, amplitude in (("entity", 0.05, 0.06),
                                            ("stride", 0.35, 0.09))
        ]
    elif kind == "bone_serpent_part":
        data["variant_textures"] = {
            "body": texture("bone_serpent_mid"),
            "tail": texture("bone_serpent_tail"),
        }
    elif kind == "void_worm":
        glow_copies(data, {"head": [p["name"] for p in data["parts"] if p["cubes"]]})
    elif kind == "void_worm_part":
        data["variant_textures"] = {
            label: texture(WORM + label)
            for label in ("body", "body_hurt", "tail", "tail_hurt")
        }
        glow_copies(data, groups)
    elif kind.startswith("anaconda"):
        data["variant_textures"] = dict(zip(
            ("green", "shedding", "yellow", "yellow_shedding"),
            map(texture, SNAKE), strict=True,
        ))
    names = [p["name"] for p in data["parts"]]
    if len(names) != len(set(names)):
        raise ValueError("duplicate serpent joint")
    return data


def emit(kind, root, output, model_data, checked_java, git_blob_id,
         load_texture, all_assets):
    sources = reviewed_sources(root, kind, checked_java)
    data = descriptor(kind, sources, model_data)
    _, stems = source_paths(kind)
    for stem in stems:
        path = ENTITY + stem + ".png"
        raw = load_texture(path)
        if git_blob_id(raw) != TEXTURE_BLOBS[stem]:
            raise ValueError(f"wrong release texture: {path}")
        if all_assets:
            output.getinfo(path)
        elif path in output.NameToInfo:
            if output.read(path) != raw:
                raise ValueError(f"conflicting serpent texture: {path}")
        else:
            output.writestr(path, raw, compress_type=ZIP_STORED)
    target = PREFIX + "moddedmc/mob_models/" + kind + ".json"
    if target in output.NameToInfo:
        raise ValueError(f"duplicate source rig: {target}")
    output.writestr(target, json.dumps(data, separators=(",", ":"), allow_nan=False))


def stage_variants(source, output, names, source_root, all_assets,
                   model_data, checked_java, git_blob_id, read_asset):
    root = source_root.resolve(strict=True)
    for kind in RIGS:
        keys, stems = source_paths(kind)
        models = [key for key in keys if key.startswith("client/model/")]
        if not any((root / (JAVA + key + ".java")).exists() for key in models) and not any(
                ENTITY + stem + ".png" in names for stem in stems):
            continue
        emit(kind, root, output, model_data, checked_java, git_blob_id,
             lambda name: read_asset(source, name), all_assets)


def stage_source(root, destination, kind, model_data, checked_java, git_blob_id):
    root = root.resolve(strict=True)
    keys, stems = source_paths(kind)
    paths = [confined(root, JAVA + key + ".java", 1 << 20) for key in keys]
    images = {
        ENTITY + stem + ".png": confined(
            root, "src/main/resources/" + ENTITY + stem + ".png", 8 << 20)
        for stem in stems
    }
    if destination.resolve() in (*paths, *images.values()):
        raise ValueError("output must not replace supplied source or texture")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False,
                                     prefix=destination.name + ".") as tmp:
        scratch = Path(tmp.name)
    try:
        with ZipFile(scratch, "w", compression=ZIP_DEFLATED) as output:
            emit(kind, root, output, model_data, checked_java, git_blob_id,
                 lambda name: images[name].read_bytes(), False)
        os.replace(scratch, destination)
    finally:
        scratch.unlink(missing_ok=True)
