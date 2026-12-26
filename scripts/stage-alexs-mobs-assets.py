"""Stage release assets and optional model data from Alex's Mobs 1.22.9.

The resulting ZIP is local input to pack-mod.ps1 -AssetPack; do not publish it
unless the original asset license permits that distribution.
"""

import argparse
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

from alexs_mobs_rig_cycles import lobster_cycles
from port_item_context import hand_or_sprite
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
RESOURCE_PATH = re.compile(r"[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*")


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


def emit_variant_rig(kind, rig, output, model, renderer, textures, load_texture, all_assets):
    """Generate one descriptor from verified source roles without traversing unrelated assets."""
    cls = rig["class"]
    text = checked_java(model, rig["model"])
    checked_java(renderer, rig["renderer"])
    data = model_data(text, cls, tuple(stem for _, stem, _ in rig["textures"]))
    if kind == "lobster":
        data["cycles"] = lobster_cycles(data["parts"])
    if kind == "moose":
        bind_moose_coat(data, text)
    else:
        data["shadow_radius"] = rig["shadow"]
        data["variant_textures"] = {
            label: path for (label, _, _), path in zip(rig["textures"], data["textures"], strict=True)
        }
    for path, (_, _, digest) in zip(textures, rig["textures"], strict=True):
        texture = load_texture(path)
        if git_blob_id(texture) != digest:
            raise ValueError(f"wrong release texture: {path}")
        if all_assets:
            output.getinfo(path)
        else:
            output.writestr(path, texture, compress_type=ZIP_STORED)
    target = PREFIX + f"moddedmc/mob_models/{kind}.json"
    if target in output.namelist():
        raise ValueError(f"duplicate source rig: {target}")
    output.writestr(target, json.dumps(data, separators=(",", ":")))



def stage_variant_rigs(source, output, names, source_root, all_assets):
    for kind, rig in REVIEWED_VARIANT_RIGS.items():
        cls = rig["class"]
        model = source_root / SOURCE_MODELS / f"Model{cls}.java"
        renderer = source_root / SOURCE_MODELS.parent / "render" / f"Render{cls}.java"
        textures = [PREFIX + f"textures/entity/{stem}.png" for _, stem, _ in rig["textures"]]
        # Old narrow staging fixtures without this species need not supply its sources.
        if not model.exists() and not renderer.exists() and not any(path in names for path in textures):
            continue
        emit_variant_rig(kind, rig, output, model, renderer, textures,
                         lambda path: read_asset(source, path), all_assets)



def stage_source_rig(source_root: Path, destination: Path, kind: str) -> None:
    """Read only the reviewed species' source files and PNGs, without requiring a JAR."""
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
    renderer = input_file(SOURCE_MODELS.parent / "render" / f"Render{cls}.java", 1 << 20)
    sources = {
        PREFIX + f"textures/entity/{stem}.png": input_file(
            f"src/main/resources/{PREFIX}textures/entity/{stem}.png", MAX_ASSET)
        for _, stem, _ in rig["textures"]
    }
    if destination.resolve() in (model, renderer, *sources.values()):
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
            emit_variant_rig(kind, rig, output, model, renderer, tuple(sources), read_texture, False)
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
        elif match := re.fullmatch(r'(\w+) = new AdvancedModelBox\(this, "(\w+)"\)', statement):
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
        "8cc4c9724fe9999409f2918e0900cf2446317a63",
        "c5ce2a8e32a47f406113dc5e36c100a0bdbaa2d1",
        "83d67b35e5568cb13946be2d03e7ff869fcc9073",
    ),
}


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
    for key, value in definitions.items():
        output.writestr(key, json.dumps(value, separators=(",", ":")))


def stage_release_assets(source: ZipFile, output: ZipFile) -> None:
    """Copy the original namespaced resources and bridge ordinary 1.20 item models."""
    for entry in sorted(source.infolist(), key=lambda entry: entry.filename):
        path = entry.filename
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
                # Keep only the subtitle translations referenced by these events.
                for path in ([] if all_assets else sorted(names)):
                    if not re.fullmatch(PREFIX + r"lang/[a-z0-9_]+\.json", path):
                        continue
                    try:
                        language = json.loads(read_asset(source, path))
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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--jar", type=Path, help="matching original release JAR")
    mode.add_argument("--rig-only", choices=sorted(REVIEWED_SOURCE_RIGS),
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
