"""Stage release assets and optional model data from Alex's Mobs 1.22.9.

The resulting ZIP is local input to pack-mod.ps1 -AssetPack; do not publish it
unless the original asset license permits that distribution.
"""

# Alex's Mobs 1.22.9 cave rigs
from alexs_mobs_cave_rigs import CAVE_RIGS, stage_cave_only, stage_cave_rigs
import argparse
import alexs_mobs_original_cycles as original_four
import hashlib
import json
import math
import os
from pathlib import Path
import stat
import re
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED

import alexs_mobs_mammal_rigs as mammal_rigs
import alexs_mobs_primate_rigs as primate_rigs
from alexs_mobs_rig_cycles import lobster_cycles, mantis_shrimp_cycles
import alexs_mobs_serpent_rigs as serpent_rigs
import alexs_mobs_marine_rigs as marine_rigs
import alexs_mobs_reptile_rigs as reptile_rigs
import alexs_mobs_aerial_rigs as aerial
from alexs_mobs_aquatic_rigs import AQUATIC_RIGS, aquatic_source, bind_aquatic_rig
from alexs_mobs_ground_rigs import GROUND_RIGS, bind_ground_rig
from port_item_context import hand_or_sprite
from port_jar import language_bytes
from legacy_spawn_eggs import egg_assets, release_colors


NAMESPACE = "alexsmobs"
PREFIX = f"assets/{NAMESPACE}/"
RELEASE = "alexsmobs-1.22.9.jar"
MAX_ASSET = 8 * 1024 * 1024
SOUND_EVENTS = (
    "cosmic_cod_hurt",
    "gazelle_hurt",
    "roadrunner_idle",
    "roadrunner_hurt",
    "roadrunner_meep",
    "rattlesnake_loop",
    "rattlesnake_hurt",
    "rattlesnake_attack",
    "bison_idle",
    "bison_hurt",
    "gelada_monkey_idle",
    "gelada_monkey_hurt",
    "rocky_roller_idle",
    "rocky_roller_hurt",
    "rocky_roller_earthquake",
    "void_portal_open",
    "void_portal_close",
)
PORTAL_PARTICLE = ("particles/worm_portal.json", "textures/particle/worm_portal.png")
BANNER_TEXTURES = tuple(
    f"textures/entity/{surface}/{pattern}.png"
    for surface in ("banner", "shield")
    for pattern in ("australia_0", "australia_1", "bear", "brazil", "new_mexico")
)
SOURCE_RIGS = {
    "moose": ("Moose", ("moose", "moose_antlered", "moose_snowy", "moose_snowy_antlered")),
    "gazelle": ("Gazelle", ("gazelle",)),
    "roadrunner": ("Roadrunner", ("roadrunner", "roadrunner_meep")),
    "rattlesnake": ("Rattlesnake", ("rattlesnake",)),
}
SOURCE_MODELS = Path("src/main/java/com/github/alexthe666/alexsmobs/client/model")
# Git blob IDs in Alex's Mobs 1.22.9 (4733c6f9). The release only selects a texture
# here. The numbers and labels are the same ones sent by the native Lobster.
REVIEWED_VARIANT_RIGS = {
    **AQUATIC_RIGS,
    **GROUND_RIGS,
    "mantis_shrimp": {
        "class": "MantisShrimp",
        "model": "d1db32b85f8919bc946768fe36d679fe8c908d42",
        "renderer": "33010ddb7075ee0c580a038d9505c978d979d679",
        "shadow": 0.6,
        "textures": (
            ("0", "mantis_shrimp_0", "740a1a7f92cefca0c6c1e15c450d9ae01c814596"),
            ("1", "mantis_shrimp_1", "c1e45c42c887d9124c8931b521d0cfe5c788ecc2"),
            ("2", "mantis_shrimp_2", "0197af4c3162c352d200e8411ca6614ce0ba04d9"),
            ("3", "mantis_shrimp_3", "78b4c29ea3f25a4d8cfcfad6bb9a4f1b18c7ab34"),
        ),
    },
    "lobster": {
        "class": "Lobster", "model": "a3f2f7d64d3b2bfcff9ed65a02a73011a7894425",
        "renderer": "4354cc5d14ba2bc4d2d618c1092d4a33a595cb50", "shadow": 0.25,
        "textures": (
            ("red", "lobster_red", "ae2bb788902d3abcc018615cff5859c39337982f"),
            ("blue", "lobster_blue", "6374c572cc17ebfb3810d8ff50bd03f57c76f3ce"),
            ("yellow", "lobster_yellow", "41d333687984c55f6bc024475ee0d97c50d75f2f"),
            ("redblue", "lobster_redblue", "65fadb21e416bb465ab409fa5d00c4067867ccc6"),
            ("black", "lobster_black", "4c946dfec77c1fbc608195d46d0fb745f7bf06be"),
            ("white", "lobster_white", "a5564e6f9aad61e0af8564469e324193fa3fe1dc"),
        ),
    },
}
# The older JAR mode already stages the Moose via SOURCE_RIGS. Source-only mode
# verifies all six individual inputs without opening that JAR or unrelated files.
REVIEWED_SOURCE_RIGS = {
    **REVIEWED_VARIANT_RIGS,
    "moose": {
        "class": "Moose", "model": "8c173e45dffc1a7ed60ffd96bb08444d7b628da8",
        "renderer": "80e90e3b6b69a24ce7230a341c03f94c9932bad5",
        "textures": (
            ("base", "moose", "4bc81cd1c6e6d4fdf5f5dc34f989986823f8cbcb"),
            ("antlered", "moose_antlered", "542fefe939e594b59004d465dd127017b457e0fd"),
            ("snowy", "moose_snowy", "fd25da84eebbaf8270f990fe6844f394dd37d60f"),
            ("snowy_antlered", "moose_snowy_antlered", "36aef9566b6cb725d450ac6c5a08e4abd53dd9e6"),
        ),
    },
}
if primate_rigs.RIGS.keys() & (
        SOURCE_RIGS.keys() | REVIEWED_VARIANT_RIGS.keys() | REVIEWED_SOURCE_RIGS.keys()):
    raise ValueError("duplicate reviewed primate rig ownership")
REVIEWED_VARIANT_RIGS.update(primate_rigs.RIGS)
REVIEWED_SOURCE_RIGS.update(primate_rigs.RIGS)

RESOURCE_PATH = re.compile(r"[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*")


original_four.register(REVIEWED_SOURCE_RIGS)


if mammal_rigs.PROFILES.keys() & (
    SOURCE_RIGS.keys() | REVIEWED_VARIANT_RIGS.keys() | REVIEWED_SOURCE_RIGS.keys()
):
    raise ValueError("duplicate reviewed mammal ownership")
REVIEWED_SOURCE_RIGS.update(mammal_rigs.PROFILES)



for _marine_kind, _marine_rig in marine_rigs.RIGS.items():
    if _marine_kind in REVIEWED_SOURCE_RIGS or _marine_kind in REVIEWED_VARIANT_RIGS:
        raise ValueError(f"duplicate reviewed marine rig: {_marine_kind}")
    REVIEWED_VARIANT_RIGS[_marine_kind] = _marine_rig
    REVIEWED_SOURCE_RIGS[_marine_kind] = _marine_rig



# Multipart serpent descriptors use reviewed constructor branches.
REVIEWED_SOURCE_RIGS.update(serpent_rigs.source_specs())

def read_asset(source: ZipFile, path: str) -> bytes:
    entry = source.getinfo(path)
    if entry.is_dir() or entry.file_size > MAX_ASSET:
        raise ValueError(f"Invalid or oversized asset: {path}")
    with source.open(entry) as stream:
        data = stream.read(MAX_ASSET + 1)
    if len(data) > MAX_ASSET:
        raise ValueError(f"Oversized asset: {path}")
    return data


def git_blob_id(data):
    """Compare supplied files to the release Git objects without executing the model."""
    return hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data,
                        usedforsecurity=False).hexdigest()


def checked_java(path, digest):
    if not path.is_file() or path.stat().st_size > 1 << 20:
        raise ValueError(f"missing or oversized reviewed source: {path.name}")
    data = path.read_bytes().replace(b"\r\n", b"\n")
    if git_blob_id(data) != digest:
        raise ValueError(f"wrong release source: {path.name}")
    return data.decode("utf-8")


def bind_moose_coat(data, model_text):
    # The first texture is the plain base. Snow is a second material, not a replacement.
    _, antlered, snowy, snowy_antlered = data["textures"]
    data["shadow_radius"] = 0.8
    data["variant_textures"] = {"antlered": antlered}
    data["overlay_textures"] = {"snowy": snowy, "snowy_antlered": snowy_antlered}
    data["overlay_mode"] = "cutout"
    # Only the exact reviewed ModelMoose declares these calf proportions; other supplied
    # checkouts keep their previous geometry. Factor order is X/Y/Z, local to each joint.
    if git_blob_id(model_text.encode("utf-8")) == REVIEWED_SOURCE_RIGS["moose"]["model"]:
        bones = {"head": [1.35, 1.35, 1.35], **{
            key: [1, 1.45, 1] for key in ("left_arm", "right_arm", "left_leg", "right_leg")}}
        if not bones.keys() <= {part["name"] for part in data["parts"]}:
            raise ValueError("reviewed Moose calf joints missing")
        data["baby_bone_scales"] = bones
        data["baby_transform"] = {"scale": 0.35, "translation": [0, 2.25, 0.125]}


def emit_variant_rig(kind, rig, output, model, renderer, textures, load_texture, all_assets,
                     *, extra_paths=None):
    """Generate one descriptor from verified source roles without traversing unrelated assets."""
    if kind in reptile_rigs.PROFILES:
        return reptile_rigs.emit(
            kind, rig, output, model, renderer, textures, load_texture,
            all_assets, checked_java, model_data, git_blob_id)
    cls = rig["class"]
    text = checked_java(model, rig["model"])
    checked_java(renderer, rig["renderer"])
    if kind in marine_rigs.RIGS:
        text = marine_rigs.prepare(kind, text, renderer, checked_java)
    if kind in aerial.AERIAL_RIGS:
        aerial.verify_layer(kind, renderer, checked_java)
        text = aerial.normalize(kind, text)
    if kind in AQUATIC_RIGS:
        text = aquatic_source(kind, text)
    if kind in primate_rigs.RIGS:
        text = primate_rigs.prepare(kind, text)
    data = model_data(text, cls, tuple(stem for _, stem, _ in rig["textures"]))
    if kind == "lobster":
        data["cycles"] = lobster_cycles(data["parts"])
    elif kind == "mantis_shrimp":
        data["scale"] = 0.8
        data["cycles"] = mantis_shrimp_cycles(data["parts"])
        data["baby_transform"] = {"scale": 0.5, "translation": [0, 1.5, 0.125]}
        data["baby_bone_scales"] = {
            eye: [1.15, 1.15, 1.15] for eye in ("eye_left", "eye_right")
        }
    if kind == "moose":
        bind_moose_coat(data, text)
    else:
        data["shadow_radius"] = rig["shadow"]
        data["variant_textures"] = {
            label: path for (label, _, _), path in zip(rig["textures"], data["textures"], strict=True)
        }
    if kind in GROUND_RIGS:
        bind_ground_rig(kind, data, text)
    if kind in AQUATIC_RIGS:
        if extra_paths is None:
            extra_paths = [model.parent / f"Model{name}.java"
                           for _, name, _ in rig.get("additional_models", ())]
        bind_aquatic_rig(kind, data, text, extra_paths, checked_java, model_data, vector)
    if kind in aerial.AERIAL_RIGS:
        aerial.apply(kind, data, text)
    if kind in primate_rigs.RIGS:
        primate_rigs.bind(kind, data, text, vector)
    if kind in marine_rigs.RIGS:
        marine_rigs.bind(kind, data, text, vector)
    for path, (_, _, digest) in zip(textures, rig["textures"], strict=True):
        texture = load_texture(path)
        if git_blob_id(texture) != digest:
            raise ValueError(f"wrong release texture: {path}")
        if all_assets:
            output.getinfo(path)
        else:
            output.writestr(path, texture, compress_type=ZIP_STORED)
    original_four.bind(kind, data, text, renderer, git_blob_id, checked_java)
    target = PREFIX + f"moddedmc/mob_models/{kind}.json"
    if target in output.namelist():
        raise ValueError(f"duplicate source rig: {target}")
    output.writestr(target, json.dumps(data, separators=(",", ":")))



def stage_variant_rigs(source, output, names, source_root, all_assets):
    serpent_rigs.stage_variants(source, output, names, source_root, all_assets,
                                model_data, checked_java, git_blob_id, read_asset)
    stage_cave_rigs(source, output, names, source_root, all_assets,
                    model_data, checked_java, git_blob_id, read_asset)
    from alexs_mobs_invertebrate_rigs import stage_invertebrates
    stage_invertebrates(source, output, names, source_root, all_assets,
                        model_data, read_asset)
    for kind, rig in REVIEWED_VARIANT_RIGS.items():
        cls = rig["class"]
        model = source_root / SOURCE_MODELS / f"Model{cls}.java"
        renderer_cls = rig.get("renderer_class", cls)
        renderer = source_root / SOURCE_MODELS.parent / "render" / f"Render{renderer_cls}.java"
        textures = [PREFIX + f"textures/entity/{stem}.png" for _, stem, _ in rig["textures"]]
        # Old narrow staging fixtures without this species need not supply its sources.
        if not model.exists() and not renderer.exists() and not any(path in names for path in textures):
            continue
        emit_variant_rig(kind, rig, output, model, renderer, textures,
                         lambda path: read_asset(source, path), all_assets)



def stage_source_rig(source_root: Path, destination: Path, kind: str) -> None:
    """Read only the reviewed species' source files and PNGs, without requiring a JAR."""
    if kind in serpent_rigs.RIGS:
        return serpent_rigs.stage_source(source_root, destination, kind, model_data,
                                         checked_java, git_blob_id)
    if kind in CAVE_RIGS:
        return stage_cave_only(source_root, destination, kind, model_data,
                               checked_java, git_blob_id)
    if kind in mammal_rigs.PROFILES:
        return mammal_rigs.stage_only(source_root, destination, kind, globals())
    root = source_root.resolve(strict=True)
    if kind not in REVIEWED_SOURCE_RIGS:
        raise ValueError("unreviewed species")
    rig = REVIEWED_SOURCE_RIGS[kind]
    cls = rig["class"]

    def input_file(relative, limit):
        path = (root / relative).resolve(strict=True)
        if not path.is_relative_to(root):
            raise ValueError(f"source path escapes the supplied directory: {relative}")
        info = path.stat()
        if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
            raise ValueError(f"invalid or oversized source file: {relative}")
        return path

    model = input_file(SOURCE_MODELS / f"Model{cls}.java", 1 << 20)
    renderer_cls = rig.get("renderer_class", cls)
    renderer = input_file(SOURCE_MODELS.parent / "render" / f"Render{renderer_cls}.java", 1 << 20)
    extra_paths = [input_file(SOURCE_MODELS / f"Model{name}.java", 1 << 20)
                   for _, name, _ in rig.get("additional_models", ())]
    sources = {
        PREFIX + f"textures/entity/{stem}.png": input_file(
            f"src/main/resources/{PREFIX}textures/entity/{stem}.png", MAX_ASSET)
        for _, stem, _ in rig["textures"]
    }
    extra_inputs = []
    if kind in aerial.LAYERS:
        layer, _ = aerial.LAYERS[kind]
        extra_inputs.append(input_file(
            SOURCE_MODELS.parent / "render" / "layer" / f"{layer}.java",
            1 << 20,
        ))
    if kind in marine_rigs.RIGS:
        for layer, _ in marine_rigs.layer_files(kind, renderer):
            if not layer.is_relative_to(root) or layer == destination.resolve():
                raise ValueError("invalid marine layer or output path")
    if destination.resolve() in (model, renderer, *extra_paths, *sources.values(), *extra_inputs):
        raise ValueError("output must not replace supplied source or texture")

    def read_texture(name):
        with sources[name].open("rb") as stream:
            data = stream.read(MAX_ASSET + 1)
        if len(data) > MAX_ASSET:
            raise ValueError(f"oversized texture: {name}")
        return data

    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, prefix=destination.name + ".", delete=False) as tmp:
        staged = Path(tmp.name)
    try:
        with ZipFile(staged, "w", compression=ZIP_DEFLATED) as output:
            emit_variant_rig(kind, rig, output, model, renderer, tuple(sources), read_texture, False,
                             extra_paths=extra_paths)
        os.replace(staged, destination)
    finally:
        staged.unlink(missing_ok=True)


def sound_path(identifier: str) -> str:
    namespace, separator, name = identifier.partition(":")
    if (not separator or namespace != NAMESPACE
            or not RESOURCE_PATH.fullmatch(name)
            or any(part in (".", "..") for part in name.split("/"))):
        raise ValueError(f"Unexpected sound resource: {identifier}")
    return f"{PREFIX}sounds/{name}.ogg"


def number(value: str) -> float:
    value = value.strip()
    angle = re.fullmatch(r"Maths\.rad\(([^()]+)\)", value)
    if angle:
        return math.radians(number(angle[1]))
    result = float(value.rstrip("FfDd"))
    if not math.isfinite(result):
        raise ValueError("Nonfinite model coordinate")
    return result


def vector(args: str) -> list[float]:
    values = [number(arg) for arg in args.split(",")]
    if len(values) != 3:
        raise ValueError(f"Expected three model coordinates: {args}")
    return values


def keyframes(source: str, parts: dict) -> dict:
    method = re.search(r"public void animate\([^)]*\)\s*\{([^{}]*)\}", source)
    if method is None:
        return {}
    helper = re.search(r"private void eatPose\(\)\s*\{([^{}]*)\}", source)
    body = method[1]
    if "eatPose();" in body:
        if helper is None:
            raise ValueError("Missing eatPose helper")
        body = body.replace("eatPose();", helper[1])
    animations = {}
    frames = None
    current = None
    for statement in body.split(";"):
        statement = statement.strip()
        if not statement or statement in ("animator.update(entity)", "this.resetToDefaultPose()"):
            continue
        if match := re.fullmatch(r"animator.setAnimation\(\w+\.ANIMATION_(\w+)\)", statement):
            if current is not None or match[1].lower() in animations:
                raise ValueError("Invalid animation boundary")
            frames = animations[match[1].lower()] = []
        elif match := re.fullmatch(r"animator.startKeyframe\((\d+)\)", statement):
            if frames is None or current is not None:
                raise ValueError("Invalid keyframe boundary")
            current = {"ticks": int(match[1]), "transforms": []}
        elif match := re.fullmatch(r"animator\.(rotate|move)\((\w+),\s*(.*)\)", statement):
            if current is None or match[2] not in parts:
                raise ValueError("Invalid keyframe transform")
            current["transforms"].append({
                "operation": match[1], "part": match[2], "value": vector(match[3]),
            })
        elif statement == "animator.endKeyframe()":
            if current is None or frames is None:
                raise ValueError("Unopened keyframe")
            frames.append(current)
            current = None
        elif match := re.fullmatch(r"animator\.setStaticKeyframe\((\d+)\)", statement):
            if current is not None or not frames or int(match[1]) <= 0:
                raise ValueError("Invalid static keyframe")
            frames.append({"ticks": int(match[1]),
                           "transforms": list(frames[-1]["transforms"])})
        elif match := re.fullmatch(r"animator.resetKeyframe\((\d+)\)", statement):
            if current is not None or frames is None:
                raise ValueError("Invalid reset keyframe")
            frames.append({"ticks": int(match[1]), "transforms": []})
        else:
            raise ValueError(f"Unsupported animation statement: {statement}")
    if current is not None:
        raise ValueError("Unclosed keyframe")
    return animations


def model_data(source: str, class_name: str, textures: tuple[str, ...]) -> dict:
    # Keep Citadel's native model-pixel coordinates and radians. This avoids
    # baking a guessed Bedrock/GeckoLib axis convention into the source data.
    constructor = re.search(r"public Model" + class_name + r"\(\)\s*\{([^{}]+)\}", source)
    if not constructor:
        raise ValueError(f"Unsupported constructor: {class_name}")
    parts = {}
    dimensions = {}
    for statement in constructor[1].split(";"):
        statement = statement.strip()
        if not statement:
            continue
        if match := re.fullmatch(r"tex(Width|Height)\s*=\s*(\d+)", statement):
            dimensions[match[1].lower()] = int(match[2])
        elif match := re.fullmatch(r'(\w+) = new AdvancedModelBox\(this,\s*"(\w+)"\)', statement):
            name, label = match.groups()
            if name in parts or name != label:
                raise ValueError(f"Unsupported part identity: {statement}")
            parts[name] = {"name": name, "pivot": [0, 0, 0], "rotation": [0, 0, 0], "cubes": []}
        elif match := re.fullmatch(r"(\w+)\.(?:setPos|setRotationPoint)\((.*)\)", statement):
            parts[match[1]]["pivot"] = vector(match[2])
        elif match := re.fullmatch(r"(\w+)\.addChild\((\w+)\)", statement):
            if "parent" in parts[match[2]]:
                raise ValueError(f"Multiple parents: {match[2]}")
            parts[match[2]]["parent"] = parts[match[1]]["name"]
        elif match := re.fullmatch(r"setRotationAngle\((\w+),\s*(.*)\)", statement):
            parts[match[1]]["rotation"] = vector(match[2])
        elif match := re.fullmatch(r"(\w+)\.setTextureOffset\((\d+),\s*(\d+)\)\.addBox\((.*)\)", statement):
            args = [arg.strip() for arg in match[4].split(",")]
            if len(args) != 8 or args[7] not in ("true", "false"):
                raise ValueError(f"Unsupported cuboid: {statement}")
            parts[match[1]]["cubes"].append({
                "uv": [int(match[2]), int(match[3])],
                "origin": [number(arg) for arg in args[:3]],
                "size": [number(arg) for arg in args[3:6]],
                "inflate": number(args[6]),
                "mirror": args[7] == "true",
            })
        elif statement not in ("this.updateDefaultPose()", "animator = ModelAnimator.create()",
                               "this.animator = ModelAnimator.create()"):
            raise ValueError(f"Unsupported model statement: {statement}")
    if set(dimensions) != {"width", "height"} or not parts:
        raise ValueError(f"Incomplete model: {class_name}")
    for part in parts.values():
        visited = {part["name"]}
        parent = part.get("parent")
        while parent is not None:
            if parent in visited:
                raise ValueError("Cyclic model hierarchy")
            visited.add(parent)
            parent = parts[parent].get("parent")
    return {
        "version": 1, "coordinates": "citadel_model_pixels_radians",
        "texture_size": [dimensions["width"], dimensions["height"]],
        "textures": [f"{NAMESPACE}:textures/entity/{name}.png" for name in textures],
        "parts": list(parts.values()),
        "keyframes": keyframes(source, parts),
    }



# This reviewed branch selects one model for the four hand views, another in every other
# context. The remaining BEWLR branches require different state, geometry or animation.
ITEM_RENDERER_SHA = "9afd8e324c98219587fa5b223d12a5f8a1e1bf3f"
ITEM_RENDERER_PATH = Path("src/main/java/com/github/alexthe666/alexsmobs/client/render/AMItemstackRenderer.java")
REVIEWED_ITEM_ARCHIVE_SHA256 = "16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c"
CONTEXT_MODEL_BLOBS = {
    "falconry_glove": (
        # Use the unmodified CRLF bytes shipped in the 1.22.9 release JAR.
        "9c191f909e83815366b236ac83275de5d07a9437",
        "8a8b56adc5141b93d518c0fce4d8bade421d1e4e",
        "4d467556eaa0f0176a4e680a3b01a5588b1fa1e4",
    ),
}


# Habitat rigs share the reviewed source and archive staging paths.
from alexs_mobs_habitat_rigs import install as install_habitat_rigs

emit_variant_rig = install_habitat_rigs(
    emit_variant_rig, REVIEWED_VARIANT_RIGS, REVIEWED_SOURCE_RIGS,
    model_data, vector, checked_java, git_blob_id,
)


def verify_item_archive(source):
    names = set()
    for member in source.infolist():
        if member.orig_filename != member.filename or member.filename in names:
            raise ValueError("ambiguous release member name")
        names.add(member.filename)
    # Hash the handle actually used for the ZIP, not a pathname that can be replaced.
    stream = source.fp
    start = stream.tell()
    try:
        stream.seek(0)
        if hashlib.file_digest(stream, "sha256").hexdigest() != REVIEWED_ITEM_ARCHIVE_SHA256:
            raise ValueError("wrong release archive for the reviewed item selector")
    finally:
        stream.seek(start)


def verify_context_dependencies(source, selector):
    """Validate the authored models' concrete local parents and textures, not stock assets."""
    from port_art import item_models, location, references

    done, active = set(), set()

    def visit(path):
        if path in active:
            raise ValueError(f"cycle in item model dependencies: {path}")
        if path in done:
            return
        if len(active) + len(done) >= 64 or not path.startswith(PREFIX):
            raise ValueError(f"unsupported item model dependency: {path}")
        active.add(path)
        if path not in source.NameToInfo:
            raise ValueError(f"missing item model dependency: {path}")
        raw = read_asset(source, path)
        if path.endswith(".json"):
            model = json.loads(raw)
            if "overrides" in model or "loader" in model:
                raise ValueError(f"unhandled item model behavior: {path}")
            for target in references(model):
                visit(target)
            for element in model.get("elements", []):
                for face in element.get("faces", {}).values():
                    texture = face.get("texture")
                    if isinstance(texture, str) and not texture.startswith("#"):
                        if target := location(texture, "textures", ".png"):
                            visit(target)
        active.remove(path)
        done.add(path)
    # Traverse the generated descriptor with the same selector validator as the pack audit.
    for path in item_models(selector["model"]):
        visit(path)


def stage_context_models(source, output, source_root):
    """Only emit a selector when the supplied renderer and its three supplied models agree."""
    root = source_root.resolve(strict=True)
    renderer = (root / ITEM_RENDERER_PATH).resolve(strict=True)
    if not renderer.is_relative_to(root):
        raise ValueError("item renderer escapes supplied source")
    checked_java(renderer, ITEM_RENDERER_SHA)
    verify_item_archive(source)
    definitions = {}
    for name, receipts in CONTEXT_MODEL_BLOBS.items():
        held, sprite = name + "_hand", name + "_inventory"
        for stem, digest in zip((name, held, sprite), receipts, strict=True):
            path = PREFIX + f"models/item/{stem}.json"
            if git_blob_id(read_asset(source, path)) != digest:
                raise ValueError(f"wrong reviewed item model: {stem}")
        selector = hand_or_sprite(NAMESPACE, held, sprite)
        verify_context_dependencies(source, selector)
        key = PREFIX + f"moddedmc/item_definitions/{name}.json"
        if key in source.NameToInfo or key in output.NameToInfo:
            raise ValueError(f"duplicate reviewed item definition: {name}")
        definitions[key] = selector
        # The 3D glove does not inherit a flat item parent. Publish it as a
        # standalone reference too, so the host never supplies a fallback.
        hand_key = PREFIX + f"moddedmc/item_definitions/{held}.json"
        if hand_key in source.NameToInfo or hand_key in output.NameToInfo:
            raise ValueError(f"duplicate reviewed item definition: {held}")
        definitions[hand_key] = {"model": selector["model"]["cases"][0]["model"]}
    for key, value in definitions.items():
        output.writestr(key, json.dumps(value, separators=(",", ":")))


# The release selects the empty model one use before the item would break.
RAY_JAVA = (
    ("item/ItemStinkRay.java", "0fa4bfb46130ff2dc2dc3f654745da59c0b8f105"),
    ("item/AMItemRegistry.java", "9548cd7f3d89a273b9cadf08d7ca52b68bab73dd"),
)
RAY_MODELS = {
    "stink_ray": "9c191f909e83815366b236ac83275de5d07a9437",
    "stink_ray_hand_base": "b5ad1957f889f11c1704537c3c4d6938f9257813",
    "stink_ray_hand": "708078f77586317536a5ddf39f0c6210c2894a9a",
    "stink_ray_empty_hand": "b7ad21c6c51274434fac51067629bc13643c07ce",
    "stink_ray_inventory": "bf2dd01dc803a1e5dbefd117b1b274e82a8e8990",
    "stink_ray_empty_inventory": "af7f64bd643047e733c08da42d2884ef58a0f886",
}


def stage_stink_ray(source, output, source_root):
    """Called after stage_context_models validates the archive and renderer."""
    root = source_root.resolve(strict=True)
    for relative, receipt in RAY_JAVA:
        path = (root / ITEM_RENDERER_PATH.parents[2] / relative).resolve(strict=True)
        if not path.is_relative_to(root):
            raise ValueError("ray source escapes supplied source")
        checked_java(path, receipt)
    for name, digest in RAY_MODELS.items():
        data = read_asset(source, PREFIX + f"models/item/{name}.json")
        if git_blob_id(data) != digest:
            raise ValueError(f"wrong reviewed item model: {name}")

    def by_context(name):
        return hand_or_sprite(NAMESPACE, name + "_hand", name + "_inventory")["model"]

    full = by_context("stink_ray")
    empty = by_context("stink_ray_empty")
    definition = {"model": {
        "type": "minecraft:range_dispatch", "property": "minecraft:damage",
        "normalize": False, "scale": 1.0,
        "entries": [{"threshold": 4, "model": empty}],
        "fallback": full,
    }}
    verify_context_dependencies(source, definition)
    # stage_release_assets already includes both generated inventory sprites.
    definitions = {
        "stink_ray": definition,
        "stink_ray_hand": {"model": full["cases"][0]["model"]},
        "stink_ray_empty_hand": {"model": empty["cases"][0]["model"]},
    }
    for name, value in definitions.items():
        key = PREFIX + f"moddedmc/item_definitions/{name}.json"
        if key in source.NameToInfo or key in output.NameToInfo:
            raise ValueError(f"duplicate reviewed item definition: {name}")
        output.writestr(key, json.dumps(value, separators=(",", ":")))


SWORD_JAVA = (
    ("ClientProxy.java", "5ab752b9c5d1c63c97e95bef813837f271a0c413"),
    ("item/ItemSkelewagSword.java", "916b36c04533cd36c3164051d3ed63a31fbbd6b1"),
)
SWORD_MODELS = {
    "skelewag_sword": "3bf81f18feae156d165a8d3496bb1acc22059b99",
    "skelewag_sword_blocking": "3a25d770c44f42151480d09b9742e54b19d70c7d",
    "skelewag_sword_hand": "c7f66f391a24449c8db9bbec3b335cc8ec635ac6",
    "skelewag_sword_inventory": "4275b3f302fc5b2bf05cd043452721ace6a85cc9",
}


def sword_pose(outer, inner, left):
    # The outer item is mirrored in the left hand. The nested renderStatic
    # overload takes a display context but no left-hand flag. Undo that
    # extra reflection on the inner pose before the client mirrors the result.
    x, y, z = inner["rotation"]
    u, v, w = inner["translation"]
    if left:
        y, z, u = -y, -z, -u
    if "rotation" not in outer:
        return {"rotation": [x, y, z], "translation": [u, v, w]}

    def xyz(angles):
        radians = tuple(map(math.radians, angles))
        a, b, c = map(math.cos, radians)
        d, e, f = map(math.sin, radians)
        return ((b*c, -b*f, e), (a*f+d*e*c, a*c-d*e*f, -d*b),
                (d*f-a*e*c, d*c+a*e*f, a*b))

    def dot(row, column):
        return sum(a * b for a, b in zip(row, column, strict=True))

    # The pinned transforms are rigid and away from the XYZ singularity.
    # Compose the two rotations and rotate the hand offset about the item center.
    rotation = xyz(outer["rotation"])
    columns = tuple(zip(*xyz((x, y, z))))
    i, j, k = [[dot(row, col) for col in columns] for row in rotation]
    angles = math.atan2(-j[2], k[2]), math.asin(i[2]), math.atan2(-i[1], i[0])
    return {
        "rotation": [round(math.degrees(t), 6) for t in angles],
        "translation": [round(t + dot(row, (u, v, w)), 6)
                        for t, row in zip(outer["translation"], rotation, strict=True)],
    }


def stage_sword(source, output, source_root):
    """Runs after stage_context_models verifies the release archive and renderer."""
    root = source_root.resolve(strict=True)
    for relative, digest in SWORD_JAVA:
        path = (root / ITEM_RENDERER_PATH.parents[2] / relative).resolve(strict=True)
        if not path.is_relative_to(root):
            raise ValueError("sword source escapes supplied source")
        checked_java(path, digest)
    models = {}
    for name, digest in SWORD_MODELS.items():
        data = read_asset(source, PREFIX + f"models/item/{name}.json")
        if git_blob_id(data) != digest:
            raise ValueError(f"wrong reviewed item model: {name}")
        models[name] = json.loads(data)

    hand = "skelewag_sword_hand"
    selector = hand_or_sprite(NAMESPACE, hand, "skelewag_sword_inventory")
    verify_context_dependencies(source, selector)
    case = selector["model"]["cases"][0]
    files = {}

    def posed(name, parent):
        display = {ctx: sword_pose(models[parent]["display"][ctx],
                                   models[hand]["display"][ctx], ctx.endswith("_lefthand"))
                   for ctx in case["when"]}
        files[f"models/item/{name}.json"] = {
            "parent": "alexsmobs:item/" + hand,
            "display": display,
        }
        return {"type": "minecraft:model", "model": "alexsmobs:item/" + name}

    idle = posed("skelewag_sword_held", "skelewag_sword")
    raised = posed("skelewag_sword_raised", "skelewag_sword_blocking")
    case["model"] = {"type": "minecraft:condition", "property": "minecraft:using_item",
                     "on_true": raised, "on_false": idle}
    files["moddedmc/item_definitions/skelewag_sword.json"] = selector
    files["moddedmc/item_definitions/skelewag_sword_hand.json"] = {"model": idle}
    for path in files:
        if PREFIX + path in source.NameToInfo or PREFIX + path in output.NameToInfo:
            raise ValueError(f"duplicate reviewed sword asset: {path}")
    for path, value in files.items():
        output.writestr(PREFIX + path, json.dumps(value, separators=(",", ":")))


BOARD_JAVA = (
    ("ClientProxy.java", "5ab752b9c5d1c63c97e95bef813837f271a0c413"),
    ("item/ItemStraddleboard.java", "4fd76549699a0544aac7f632353247445604ebe5"),
)
# The shipped JSON has CRLF line endings. Check the actual JAR bytes.
BOARD_MODEL = "2ccd1d334087777f5b24355f16a2adec280a319d"


def stage_board(source, output, source_root):
    root = source_root.resolve(strict=True)
    java = ITEM_RENDERER_PATH.parents[2]
    for relative, receipt in BOARD_JAVA:
        path = (root / java / relative).resolve(strict=True)
        if not path.is_relative_to(root):
            raise ValueError("board source escapes supplied source")
        checked_java(path, receipt)

    path = PREFIX + "models/item/straddleboard.json"
    if git_blob_id(read_asset(source, path)) != BOARD_MODEL:
        raise ValueError("wrong reviewed straddleboard model")

    definition = {"model": {
        "type": "minecraft:model",
        "model": "alexsmobs:item/straddleboard",
        "tints": [
            {"type": "minecraft:constant", "value": -1},
            {"type": "minecraft:dye", "default": -5389353},
        ],
    }}
    verify_context_dependencies(source, definition)
    key = PREFIX + "moddedmc/item_definitions/straddleboard.json"
    if key in source.NameToInfo or key in output.NameToInfo:
        raise ValueError("duplicate reviewed item definition: straddleboard")
    output.writestr(key, json.dumps(definition, separators=(",", ":")))


def stage_release_assets(source: ZipFile, output: ZipFile) -> None:
    """Copy the original namespaced resources and bridge ordinary 1.20 item models."""
    for entry in sorted(source.infolist(), key=lambda entry: entry.filename):
        path = entry.filename
        if path == "assets/pepe.jpg":
            # This release image sits outside a resource namespace in the JAR.
            # Preserve its bytes under the mod's namespace in the client pack.
            target = PREFIX + "pepe.jpg"
            if target in output.namelist():
                raise ValueError(f"Duplicate staged asset: {target}")
            output.writestr(target, read_asset(source, path))
            continue
        if entry.is_dir() or not path.startswith(PREFIX):
            continue
        relative = path[len(PREFIX):]
        if relative == "book/animal_dictionary/pl_pl/devil's_hole_pupfish.txt":
            # The original locale has an apostrophe in this one filename.
            relative = "book/animal_dictionary/pl_pl/devils_hole_pupfish.txt"
        if (not RESOURCE_PATH.fullmatch(relative)
                or any(part in (".", "..") for part in relative.split("/"))):
            raise ValueError(f"Invalid release asset path: {path}")
        destination = PREFIX + relative
        if destination in output.namelist():
            raise ValueError(f"Duplicate staged asset: {destination}")
        data = read_asset(source, path)
        if relative.startswith("lang/") and relative.endswith(".json"):
            data = language_bytes(data, path)
            try:
                json.loads(data)
            except (UnicodeError, json.JSONDecodeError) as error:
                print(f"Skipping invalid optional translation {path}: {error}", file=sys.stderr)
                continue
        output.writestr(destination, data)
        if not relative.startswith("models/item/") or not relative.endswith(".json"):
            continue
        model = json.loads(data)
        # Modern clients require an item definition in addition to the old
        # model. The generic host accepts these explicit descriptor overrides.
        # Animated predicates and builtin entity renderers need separate ports.
        if model.get("parent") not in {
            "minecraft:item/generated", "minecraft:item/handheld",
            "minecraft:item/handheld_rod", "item/handheld_rod",
        } or "overrides" in model:
            continue
        name = relative.removeprefix("models/item/").removesuffix(".json")
        definition = {"model": {"type": "minecraft:model", "model": f"{NAMESPACE}:item/{name}"}}
        output.writestr(PREFIX + f"moddedmc/item_definitions/{name}.json",
                        json.dumps(definition, separators=(",", ":")))


def stage(jar: Path, destination: Path, source_root: Path | None = None,
          *, all_assets: bool = False, legacy_client: Path | None = None,
          reviewed_items: bool = False) -> None:
    if reviewed_items and (not all_assets or source_root is None):
        raise ValueError("reviewed item selection requires --all-assets and --source")
    if jar.name != RELEASE:
        raise ValueError(f"Expected the original {RELEASE}")
    if jar.resolve() == destination.resolve():
        raise ValueError("Output must not replace the source JAR")
    if legacy_client and legacy_client.resolve() == destination.resolve():
        raise ValueError("Output must not replace the client JAR")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(jar) as source:
        if reviewed_items:
            verify_item_archive(source)
        names = source.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate paths in the source JAR")
        all_events = json.loads(read_asset(source, PREFIX + "sounds.json"))
        events = all_events if all_assets else {name: all_events[name] for name in SOUND_EVENTS}
        paths = set()
        subtitles = set()
        for event in events.values():
            if not event["sounds"]:
                raise ValueError("Empty sound event")
            for sound in event["sounds"]:
                if isinstance(sound, dict):
                    if sound.get("type", "file") != "file":
                        raise ValueError("Unexpected nested sound event")
                    sound = sound["name"]
                paths.add(sound_path(sound))
            if "subtitle" in event:
                subtitles.add(event["subtitle"])

        with tempfile.NamedTemporaryFile(
            dir=destination.parent, prefix=destination.name + ".", delete=False
        ) as temp:
            scratch = Path(temp.name)
        try:
            with ZipFile(scratch, "w", compression=ZIP_DEFLATED) as output:
                if all_assets:
                    # Check every referenced audio file even when the original
                    # sound definitions are retained byte-for-byte.
                    for path in paths:
                        read_asset(source, path)
                    stage_release_assets(source, output)
                    if reviewed_items:
                        stage_context_models(source, output, source_root)
                        stage_stink_ray(source, output, source_root)
                        stage_sword(source, output, source_root)
                        stage_board(source, output, source_root)
                else:
                    output.writestr(PREFIX + "sounds.json", json.dumps(events, separators=(",", ":")))
                    for path in sorted(paths):
                        output.writestr(path, read_asset(source, path), compress_type=ZIP_STORED)
                    for asset in PORTAL_PARTICLE:
                        output.writestr(PREFIX + asset, read_asset(source, PREFIX + asset))
                    for asset in BANNER_TEXTURES:
                        path = PREFIX + asset
                        output.writestr(path, read_asset(source, path), compress_type=ZIP_STORED)
                if legacy_client:
                    colors = release_colors("alexs-mobs", NAMESPACE, jar)
                    models = {Path(path).stem for path in names
                              if path.startswith(PREFIX + "models/item/spawn_egg_") and path.endswith(".json")}
                    if models != colors.keys():
                        raise ValueError(f"Spawn egg catalog mismatch: {models ^ colors.keys()}")
                    for name, data in sorted(egg_assets(NAMESPACE, colors, legacy_client, "1.20.1").items()):
                        if name in output.namelist():
                            raise ValueError(f"Duplicate staged asset: {name}")
                        output.writestr(name, data)
                if source_root is not None:
                    for kind, (class_name, textures) in SOURCE_RIGS.items():
                        model = source_root / SOURCE_MODELS / f"Model{class_name}.java"
                        text = model.read_text(encoding="utf-8")
                        data = model_data(text, class_name, textures)
                        if kind == "moose":
                            bind_moose_coat(data, text)
                        elif kind == "gazelle":
                            data["scale"] = 0.8
                        elif kind == "roadrunner":
                            data["variant_textures"] = {"meep": f"{NAMESPACE}:textures/entity/roadrunner_meep.png"}
                            data["hidden"] = ["left_spin", "right_spin"]
                        elif kind == "rattlesnake":
                            data["hidden"] = ["tongue"]
                        if kind in original_four.PINS:
                            renderer = model.parent.parent / "render" / f"Render{class_name}.java"
                            original_four.bind(kind, data, text, renderer, git_blob_id, checked_java)
                        output.writestr(PREFIX + f"moddedmc/mob_models/{kind}.json",
                                        json.dumps(data, separators=(",", ":")))
                        for texture in textures:
                            path = PREFIX + f"textures/entity/{texture}.png"
                            if all_assets:
                                # Never emit a rig whose base or optional layer wasn't packed.
                                output.getinfo(path)
                            else:
                                output.writestr(path, read_asset(source, path), compress_type=ZIP_STORED)
                    stage_variant_rigs(source, output, set(names), source_root, all_assets)
                    if all_assets:
                        from alexs_mobs_arrow_flights import stage_arrow_flights
                        stage_arrow_flights(
                            source, output, source_root, checked_java, read_asset, git_blob_id
                        )
                    reptile_rigs.stage_archive(
                        source, output, set(names), source_root, all_assets,
                        SOURCE_MODELS, emit_variant_rig, read_asset)
                    mammal_rigs.stage_archive(
                        source, output, set(names), source_root, all_assets, globals())
                # Keep only the subtitle translations referenced by these events.
                for path in ([] if all_assets else sorted(names)):
                    if not re.fullmatch(PREFIX + r"lang/[a-z0-9_]+\.json", path):
                        continue
                    try:
                        language = json.loads(language_bytes(read_asset(source, path), path))
                    except (UnicodeError, json.JSONDecodeError) as error:
                        print(f"Skipping invalid optional translation {path}: {error}", file=sys.stderr)
                        continue
                    selected = {key: language[key] for key in sorted(subtitles) if key in language}
                    if selected:
                        output.writestr(path, json.dumps(selected, ensure_ascii=False, separators=(",", ":")))
            if reviewed_items:
                verify_item_archive(source)
            os.replace(scratch, destination)
        finally:
            scratch.unlink(missing_ok=True)


aerial.register(REVIEWED_SOURCE_RIGS, REVIEWED_VARIANT_RIGS, SOURCE_RIGS)


reptile_rigs.register(REVIEWED_SOURCE_RIGS, REVIEWED_VARIANT_RIGS, SOURCE_RIGS)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--jar", type=Path, help="matching original release JAR")
    mode.add_argument("--rig-only", choices=sorted(set(sorted(REVIEWED_SOURCE_RIGS)) | set(CAVE_RIGS)),
                      help="stage only this reviewed rig and its textures from --source, without reading a JAR")
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--source", type=Path, help="matching 1.22.9 source checkout for model data")
    parser.add_argument("--legacy-client", type=Path, help="local Minecraft 1.20.1 client JAR for spawn egg layers")
    parser.add_argument("--all-assets", action="store_true", help="stage all release resources and ordinary item definitions")
    parser.add_argument("--reviewed-items", action="store_true", help="apply source-verified item context selectors")
    args = parser.parse_args()
    if args.rig_only:
        if not args.source or args.all_assets or args.legacy_client or args.reviewed_items:
            parser.error("--rig-only requires --source and cannot be combined with --all-assets or --legacy-client")
        stage_source_rig(args.source, args.out, args.rig_only)
    else:
        stage(args.jar, args.out, args.source, all_assets=args.all_assets, legacy_client=args.legacy_client,
              reviewed_items=args.reviewed_items)
