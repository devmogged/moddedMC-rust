"""Build every native port with its mod's original art inside the .mmc.

  python scripts/pack_original_art.py [--jars cache/port-jars] [--out target/mods-art] [crate ...]
  python scripts/pack_original_art.py --visual-seed-plan PLAN --plan-sha256 SHA256
  python scripts/pack_original_art.py --visual-stage-plan PLAN --plan-sha256 SHA256

Needs permission from each mod's rights holder. The releases stay in the ignored cache/ and only
the packages in --out contain their art. Ports with their own release packer use it.
Farmer's Delight and Recruits carry their complete owned art. Chunky includes its icon.
Other packages get the models, textures and sounds they reference but do not carry.
Alex's Mobs and Small Ships need alexs-mobs-1.22.9-src and smallships-2.0.2-src checkouts
beside the JAR directory. Legendary Monsters also needs JDK 25 or later on PATH.
"""
import argparse
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from contextlib import ExitStack
from pathlib import Path
from zipfile import ZIP_DEFLATED, BadZipFile, ZipFile

ROOT = Path(__file__).resolve().parent.parent
ASSET_LIMIT = 8 << 20  # pack-mod.ps1 and the server
CREATE = "create-1.21.1-6.0.10.jar"
# The release first, then the mods whose art its models borrow.
JARS = {
    "alexs-mobs": ["alexsmobs-1.22.9.jar"],
    "alexscaves": ["alexscaves-2.0.2.jar"],
    "compasses": ["NaturesCompass-26.3-3.3.1-neoforge.jar", "ExplorersCompass-26.3-3.3.2-neoforge.jar"],
    "corpse": ["corpse-neoforge-1.1.22+26.3.jar"],
    "create": [CREATE],
    "create-central-kitchen": ["create-central-kitchen-2.6.2b.jar", "FarmersDelight-1.21.1-1.3.4.jar", CREATE],
    "create-copper-zinc": ["create_copper_and_zinc-2.0.0-neoforge-1.21.1.jar", CREATE],
    "create-enchantment-industry": ["create-enchantment-industry-fabric-1.20.1-2.5.4.jar", CREATE],
    "create-more-recipes": [CREATE],  # cooler flame OBJ and spout models come from the dependency
    "create-new-age": ["create-new-age-1.2.0+neoforge-mc1.21.1.jar", CREATE],
    "create-ultimate-factory": ["create_ultimate_factory-2.2.4-fabric-26.2.jar", CREATE],
    "createaddition": ["createaddition-1.7.2.jar", CREATE],
    "curios": ["curios-neoforge-17.0.2+26.3.jar"],
    "easy-villagers": ["easy-villagers-neoforge-1.1.49+26.3.jar"],
    "epic-knights": ["epic-knights-26.3-neoforge-10.18.jar"],
    "farmersdelight": ["FarmersDelight-1.21.1-1.3.4.jar"],
    "legendary-monsters": ["legendary_monsters-2.2.4 MC 1.21.1.jar"],
    "lootr": ["lootr-fabric-26.4-1.26.43.126.jar"],
    "musketmod": ["musketmod-1.21.1-neoforge-1.5.4.jar"],
    "polymorph": ["polymorph-neoforge-1.1.0+1.21.1.jar"],
    "port-chunky": ["Chunky-Fabric-1.5.123.jar"],
    "quark": ["Quark-4.1-490.jar"],
    "railways": ["Steam_Rails-1.7.3+forge-mc1.20.1.jar", CREATE],
    "recruits": ["recruits-1.21.1-1.15.2.jar"],
    "refinedstorage": ["refinedstorage-fabric-3.2.1.jar"],
    "saints-dragons": ["saintsdragons-0.9.88+fabric-1.20.1.jar"],
    "siege-weapons": ["siegeweapons-1.20.1-0.2.5.jar"],
    "small-ships": ["smallships-2.0.2-fabric-1.20.1.jar"],
    "sophisticated-backpacks": ["sophisticatedbackpacks-26.3-3.26.23.2266.jar"],
    "sophisticated-storage": ["sophisticatedstorage-26.3-1.5.137.2257.jar"],
    "storagenetwork": ["storagenetwork-26.1.2-1.13.2.jar"],
}
CREATE_NOTICE = ("LICENSE.md_create-1.21.1", "assets/create/moddedmc/notices/create-1.21.1-6.0.10.txt")
CLIENT_1_20 = "minecraft-1.20.1-client.jar"
CLIENT_1_21 = "minecraft-1.21.1-client.jar"
# Extra inputs of the release packers and stagers.
EXTRA = {"alexs-mobs": [CLIENT_1_20], "alexscaves": [CLIENT_1_20], "legendary-monsters": [CLIENT_1_21]}
SOURCES = {"alexs-mobs": "alexs-mobs-1.22.9-src", "small-ships": "smallships-2.0.2-src"}
KINDS = (("models", ".json"), ("textures", ".png"), ("sounds", ".ogg"), ("models", ".obj"), ("models", ".mtl"))
REFERENCE = re.compile(r'"#?(?:([a-z0-9_.-]+):)?([a-z0-9_./-]+)"')


def run(*command):
    subprocess.run([str(part) for part in command], check=True, cwd=ROOT)


def script(name, *arguments):
    run("powershell" if os.name == "nt" else "pwsh", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-File", ROOT / "scripts" / name, *arguments)


def build(crate, jars, cache, out):
    """Pack one crate, through its release packer when it has one."""
    to = ("-OutDir", out)
    jar = cache / jars[0] if jars else None
    match crate:
        case "alexs-mobs":
            script("pack-alexs-mobs.ps1", "-ReleaseJar", jar, "-ReleaseSource", cache.parent / SOURCES[crate],
                   "-LegacyClient", cache / CLIENT_1_20, *to)
        case "compasses":
            script("pack-compasses.ps1", "-NatureJar", jar, "-ExplorerJar", cache / jars[1], "-Authorized", *to)
        case "easy-villagers":
            script("pack-easy-villagers.ps1", "-Jar", jar, *to)
        case "legendary-monsters":
            script("pack-legendary-monsters-release.ps1", "-ReleaseJar", jar, "-ClientJar", cache / CLIENT_1_21, *to)
        case "lootr":
            script("pack-lootr.ps1", "-ReleaseJar", jar, "-Authorized", *to)
        case "musketmod":
            script("pack-musketmod.ps1", "-ReleaseJar", jar, *to)
        case "saints-dragons":
            script("pack-saints-dragons.ps1", "-Jar", jar, *to)
        case "small-ships":
            script("pack-small-ships-release.ps1", "-ReleaseJar", jar,
                   "-ReleaseSource", cache.parent / SOURCES[crate], *to)
        case "sophisticated-backpacks":
            script("pack-sophisticated-backpacks-release.ps1", "-ReleaseJar", jar, *to)
        case "alexscaves" | "siege-weapons" | "storagenetwork":
            (ROOT / "cache").mkdir(exist_ok=True)  # port_art.py writes nowhere else
            with tempfile.TemporaryDirectory(dir=ROOT / "cache") as folder:
                staged = Path(folder, "art.zip")
                extra = ()
                if crate == "alexscaves":
                    run(sys.executable, "-B", "scripts/stage-alexscaves-release-assets.py", jar, cache / CLIENT_1_20, staged)
                elif crate == "siege-weapons":
                    run(sys.executable, "-B", "scripts/stage-siege-weapons-assets.py", jar, staged, "--authorized", "--client-art")
                    extra = ("-ReplaceSoundDefinitions", "assets/siegeweapons/sounds.json")
                else:  # its taller screen is tiled from the release's texture
                    run(sys.executable, "-B", "scripts/port_art.py", jar, "--port", "mods/storagenetwork", "--screens", "--out", staged)
                script("pack-mod.ps1", "-Crate", crate, "-AssetPack", staged, *extra, *to)
        case _:
            script("pack-mod.ps1", "-Crate", crate, *to)


# These ports also construct resource names dynamically. Only their own
# audited primary releases may supply the complete client assets.
OWNED_RELEASES = {
    "farmersdelight": ("farmersdelight", "139ad7696462c89c03eea463f805abffa552526c5dadaadae221dd9624cb197c"),  # XTVZDOol
    "recruits": ("recruits", "4d36a1832043b3992e6323a7bb6dc0fce7852eed7ddc0bcd22451856a4115b9d"),  # IYZdzeH9
    "port-chunky": ("chunky", "f12775feb3c408640d9c603f0d3d1e65ba498bc18c9fcdfc3573982edbdd5f7d"),  # bxJB76HB
}
FD_POT_BLOB = "b860c2f2dc2f14edafcaadbd85013a3a96e9b80f"  # reviewed port texture with the empty bowl slot
FD_MODELS = {"models/block/template_crop_with_rope.json", "models/item/skillet.json",
             "models/item/skillet_cooking.json"}
FD_EFFECT = re.compile(r"sounds/block/(?:cooking_pot/boil_(?:water[12]|soup[123])|cutting_board/knife[12]|"
                       r"skillet/(?:add_food[12]|sizzle[123]|attack_(?:strong|weak)))\.ogg")


def owned_art(crate, jar):
    from port_jar import identifier, safe_path

    namespace, expected = OWNED_RELEASES[crate]
    prefix = f"assets/{namespace}/"
    files = {}
    with safe_path(Path(jar)).open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise ValueError(f"{crate} primary release SHA-256 mismatch")
        source.seek(0)
        with ZipFile(source) as archive:
            for entry in archive.infolist():
                name = entry.filename
                if entry.is_dir() or not name.startswith(prefix):
                    continue
                path = name[len(prefix):]
                if (entry.orig_filename != name or not all(map(identifier, path.split("/")))
                        or ((entry.external_attr >> 16) & 0o170000) not in (0, 0o100000)):
                    raise ValueError(f"invalid release asset: {name}")
                if crate == "port-chunky":
                    if path != "icon.png":
                        continue
                elif not (path.startswith("textures/") and path.endswith((".png", ".png.mcmeta"))
                          or path.startswith(("blockstates/", "lang/", "models/", "particles/")) and path.endswith(".json")
                          or path == "sounds.json" or crate == "farmersdelight" and FD_EFFECT.fullmatch(path)):
                    continue
                if name in files or not 0 < entry.file_size <= ASSET_LIMIT:
                    raise ValueError(f"duplicate, empty or oversized release asset: {name}")
                files[name] = archive.read(entry)
        source.seek(0)
        if not files or hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise ValueError(f"empty or changed {crate} release")
    return files


def relocate_pot(files, read):
    prefix = "assets/farmersdelight/"
    texture = "textures/gui/cooking_pot.png"
    adapted = "textures/gui/moddedmc/cooking_pot.png"
    table = prefix + "moddedmc/screens.json"
    current = read(prefix + texture)
    saved = read(prefix + adapted)
    if current is None:
        if saved is not None:
            raise ValueError("orphaned port cooking pot texture")
        return
    if current == files[prefix + texture] and saved is None:
        return
    layouts = exact_visual_json(read(table) or b"{}", table)
    pot = layouts.get("cooking_pot")
    relocated = current == files[prefix + texture]
    image = saved if relocated else current
    blob = b"blob " + str(len(image)).encode() + b"\0" + image
    if (hashlib.sha1(blob).hexdigest() != FD_POT_BLOB or not isinstance(pot, dict)
            or pot.get("texture") != (adapted if relocated else texture)
            or saved is not None and saved != image):
        raise ValueError("unrecognized cooking pot texture or screen mapping")
    if not relocated:
        pot["texture"] = adapted
        files[table] = json.dumps(layouts, ensure_ascii=False).encode()
        files[prefix + adapted] = image


def fill_owned(package, jars):
    from port_jar import safe_path

    crate = package.stem
    if crate not in OWNED_RELEASES or len(jars) != 1 or package.suffix != ".mmc":
        raise ValueError("expected one primary release and its own native package")
    prefix = f"assets/{OWNED_RELEASES[crate][0]}/"
    before = visual_sha(safe_path(package))
    with ZipFile(package) as archive:
        entries = visual_zip_entries(archive)

        def read(name):
            entry = entries.get(name)
            if entry is None:
                return None
            if entry.orig_filename != name or not 0 < entry.file_size <= ASSET_LIMIT:
                raise ValueError(f"invalid native asset: {name}")
            return archive.read(entry)

        if exact_visual_json(read("mod.json") or b"{}", "mod.json").get("id") != crate:
            raise ValueError(f"wrong native package owner for {crate}")
        files = owned_art(crate, jars[0])
        pot = prefix + "textures/gui/cooking_pot.png"
        if crate == "farmersdelight" and pot in files:
            relocate_pot(files, read)
        added, replacements = {}, {}
        for name, raw in files.items():
            current = read(name)
            path = name[len(prefix):]
            if current is None:
                added[name] = raw
                continue
            if raw == current:
                continue
            if crate == "farmersdelight" and (name == pot or path == "moddedmc/screens.json"):
                pass  # both were checked together in relocate_pot
            elif path.endswith((".json", ".png.mcmeta")):
                release = exact_visual_json(raw, name)
                port = exact_visual_json(current, name)
                if path.startswith("lang/") or path == "sounds.json":
                    merged = release | port
                    if merged != release:
                        raw = current if merged == port else json.dumps(merged, ensure_ascii=False).encode()
                elif release != port:
                    if crate != "farmersdelight" or path not in FD_MODELS:
                        raise ValueError(f"unreviewed model or metadata conflict: {name}")
                    # Keep the working 26.x crop geometry and skillet item
                    # models active, retaining the legacy JSON outside models/.
                    backup = prefix + "moddedmc/originals/" + path
                    prior = read(backup)
                    if prior is None:
                        added[backup] = raw
                    elif prior != raw:
                        raise ValueError(f"conflicting original model: {backup}")
                    continue
            else:
                raise ValueError(f"unreviewed media conflict: {name}")
            if raw != current:
                if len(raw) > ASSET_LIMIT:
                    raise ValueError(f"merged asset exceeds package limit: {name}")
                replacements[name] = raw
    return publish_fill(package, added, replacements, before=before)


def fill(package, jars, vanilla=frozenset()):
    """Add the original art that a package names but does not carry. Returns the added paths."""
    if Path(package).stem in OWNED_RELEASES or (jars and any(
            Path(jars[0]).name == JARS[crate][0] for crate in OWNED_RELEASES)):
        return fill_owned(Path(package), jars)
    with ZipFile(package) as archive:
        carried = {name: archive.read(name) for name in archive.namelist()}
    archives = [ZipFile(jar) for jar in jars]
    try:
        art = {}
        for archive in archives:
            for info in archive.infolist():
                name = info.filename
                if (name.startswith("assets/") and not info.is_dir() and name not in vanilla
                        and info.file_size <= ASSET_LIMIT):
                    art.setdefault(name, archive)
        added, replacements, pending = {}, {}, []
        contributing = set()

        def add(name, data=None):
            if name in carried or name in added or (data is None and name not in art):
                return
            if data is None:
                contributing.add(art[name])
                data = art[name].read(name)
            added[name] = data
            if name.endswith((".json", ".mtl", ".obj")):
                pending.append((name, added[name]))
            if name.endswith(".png"):
                add(name + ".mcmeta")

        # shortcut: finds paths a library stores whole, not ones it builds at run time; those need a release packer.
        code = b"\0".join(data for name, data in carried.items() if name.endswith((".dll", ".so", ".dylib")))
        named = set(re.findall(r"(?:[a-z0-9_.-]+:)?[a-z0-9_.-]+/[a-z0-9_./-]+", code.decode("latin-1")))
        for name in art:
            if name.count("/") < 4:
                continue
            _, namespace, kind, path = name.split("/", 3)
            if kind not in {"models", "textures", "sounds"}:
                continue
            stem = path.rsplit(".", 1)[0]
            aliases = (path, stem, f"{kind}/{path}", f"{kind}/{stem}")
            if name in named or any(alias in named or f"{namespace}:{alias}" in named for alias in aliases):
                add(name)

        # Sound references are typed: events refer to another sounds.json entry;
        # recordings refer to an OGG, never a same-named texture or model.
        own, released, selected, wanted = {}, {}, {}, []
        for name, data in carried.items():
            parts = name.split("/")
            if len(parts) == 3 and parts[0] == "assets" and parts[2] == "sounds.json":
                space = parts[1]
                own[space] = json.loads(data)
                wanted.extend((space, event) for event in own[space])
            elif len(parts) == 4 and parts[0] == "assets" and parts[2:] == ["moddedmc", "local_sounds.json"]:
                for event in json.loads(data):
                    space, sep, key = event.partition(":")
                    wanted.append((space, key) if sep else (parts[1], event))
        seen = set()
        while wanted:
            space, event = wanted.pop()
            if (space, event) in seen:
                continue
            seen.add((space, event))
            definition = own.get(space, {}).get(event)
            if definition is None:
                table = f"assets/{space}/sounds.json"
                if space not in released:
                    released[space] = json.loads(art[table].read(table)) if table in art else {}
                definition = released[space].get(event)
                if definition is None:
                    continue
                contributing.add(art[table])  # the definition itself is upstream content
                selected.setdefault(space, {})[event] = definition
            for sound in definition.get("sounds", []):
                value = sound if isinstance(sound, str) else sound["name"]
                namespace, _, path = value.rpartition(":")
                if isinstance(sound, dict) and sound.get("type") == "event":
                    wanted.append((namespace or "minecraft", path))
                else:
                    add(f"assets/{namespace or 'minecraft'}/sounds/{path}.ogg")
        for space, missing in selected.items():
            table = f"assets/{space}/sounds.json"
            encoded = json.dumps({**own.get(space, {}), **missing}).encode()
            if len(encoded) > ASSET_LIMIT:
                raise ValueError(f"{table} exceeds the package asset limit")
            if table in carried:
                replacements[table] = encoded
            else:
                add(table, encoded)
        pending += [(name, data) for name, data in carried.items()
                    if name.startswith("assets/") and name.endswith((".json", ".mtl", ".obj"))]
        while pending:
            name, data = pending.pop()
            if re.fullmatch(r"assets/[^/]+/(?:sounds\.json|moddedmc/local_sounds\.json)", name):
                continue
            if name.endswith(".obj"):
                # OBJ material libraries are relative to the model, not Minecraft resource IDs.
                for line in data.decode("utf-8", "replace").splitlines():
                    words = line.partition("#")[0].split()
                    if words[:1] == ["mtllib"]:
                        for material in words[1:]:
                            if re.fullmatch(r"(?:[a-z0-9_-]+/)*[a-z0-9_.-]+\.mtl", material):
                                add(name.rsplit("/", 1)[0] + "/" + material)
                continue
            for namespace, path in REFERENCE.findall(data.decode("utf-8", "replace")):
                for space in [namespace] if namespace else [name.split("/")[1], "minecraft"]:
                    add(f"assets/{space}/{path}")
                    for kind, suffix in KINDS:
                        add(f"assets/{space}/{kind}/{path}")
                        add(f"assets/{space}/{kind}/{path}{suffix}")
        # This upstream explicitly distinguishes its code license from its asset rights.
        # Bundle that exact release's notice with any bytes borrowed from it.
        for source in contributing:
            if Path(source.filename).name == CREATE:
                origin, target = CREATE_NOTICE
                if origin not in source.namelist() or not 0 < source.getinfo(origin).file_size <= ASSET_LIMIT:
                    raise ValueError(f"missing or oversized Create asset license: {origin}")
                notice = source.read(origin)
                if target in carried and carried[target] != notice:
                    raise ValueError(f"conflicting bundled Create asset license: {target}")
                add(target, notice)
    finally:
        for archive in archives:
            archive.close()
    return publish_fill(package, added, replacements)


def publish_fill(package, added, replacements, *, before=None):
    if replacements or (before is not None and added):
        # ZIP append cannot replace an entry. Rewrite to a sibling file and publish atomically
        # so clients see one sound table, and an interrupted rewrite leaves the old package intact.
        with tempfile.TemporaryDirectory(dir=Path(package).parent) as staging:
            candidate = Path(staging, "merged.mmc")
            with ZipFile(package) as source, ZipFile(candidate, "w", ZIP_DEFLATED) as target:
                target.comment = source.comment
                for info in source.infolist():
                    data = replacements[info.filename] if info.filename in replacements else source.read(info)
                    target.writestr(info, data)
                for name in sorted(added):
                    target.writestr(name, added[name])
            shutil.copymode(package, candidate)
            if before is not None and visual_sha(package) != before:
                raise ValueError("native package changed during artwork staging")
            os.replace(candidate, package)
    elif added:
        with ZipFile(package, "a", ZIP_DEFLATED) as target:
            for name in sorted(added):
                target.writestr(name, added[name])
    return sorted(added)


# A pinned copy of an already-built package can need specific visual assets
# that the compiled library names indirectly. Keep this selection independent
# of the broad release-art build and never follow a sound or gameplay-proof path.
VISUAL_MAX_PATHS = 2048
VISUAL_MAX_BYTES = 128 << 20
_VISUAL_ID = re.compile(r"(?:[a-z0-9_.-]+:)?[a-z0-9_./-]+")
_VISUAL_PATH = re.compile(r"assets/([a-z0-9_.-]+)/(blockstates|models|textures)/([a-z0-9_./-]+)")
_VISUAL_ITEM_PATH = re.compile(r"assets/([a-z0-9_.-]+)/(items)/([a-z0-9_./-]+)")
_BUILTIN_PARENT = {"builtin/generated", "builtin/entity", "minecraft:builtin/generated", "minecraft:builtin/entity"}


def visual_path(name, *, items=False):
    if not isinstance(name, str):
        raise ValueError(f"not a selected visual asset path: {name}")
    match = _VISUAL_PATH.fullmatch(name) or (items and _VISUAL_ITEM_PATH.fullmatch(name))
    if not match:
        raise ValueError(f"not a selected visual asset path: {name}")
    namespace, kind, path = match.groups()
    if namespace in {".", ".."} or any(part in {"", ".", ".."} for part in path.split("/")):
        raise ValueError(f"noncanonical visual asset path: {name}")
    if not (path.endswith(".json") if kind != "textures" else path.endswith((".png", ".png.mcmeta"))):
        raise ValueError(f"unsupported selected visual suffix: {name}")
    return namespace, kind, path


def visual_ref(value, kind):
    if not isinstance(value, str) or not _VISUAL_ID.fullmatch(value):
        raise ValueError(f"invalid {kind} resource identifier: {value}")
    namespace, sep, name = value.partition(":")
    if not sep:
        namespace, name = "minecraft", namespace
        # Unqualified paths use Minecraft's default namespace, not a sibling.
    if kind == "models" and value in _BUILTIN_PARENT:
        return None
    path = f"assets/{namespace}/{kind}/{name}" + (".png" if kind == "textures" else ".json")
    visual_path(path)
    return path


def exact_visual_json(raw, where):
    def unique(pairs):
        seen = {}
        for key, value in pairs:
            if key in seen:
                raise ValueError(f"duplicate JSON key in {where}: {key}")
            seen[key] = value
        return seen
    def invalid_constant(value):
        raise ValueError(f"nonfinite JSON number in {where}: {value}")

    def finite_number(value):
        result = float(value)
        if not math.isfinite(result):
            invalid_constant(value)
        return result

    value = json.loads(raw, object_pairs_hook=unique, parse_constant=invalid_constant, parse_float=finite_number)
    if not isinstance(value, dict):
        raise ValueError(f"expected a JSON object: {where}")
    return value


def visual_dependencies(name, data):
    _, kind, _ = visual_path(name, items=True)
    if kind == "textures":
        return ()
    obj = exact_visual_json(data, name)
    if kind == "items":
        # Only the ordinary static item wrapper. A custom model type, tints,
        # conditional/range dispatch, special renderer or any extra field has
        # different dependency semantics and needs separate review.
        model = obj.get("model")
        if (set(obj) != {"model"} or not isinstance(model, dict)
                or set(model) != {"type", "model"} or model["type"] != "minecraft:model"):
            raise ValueError(f"unsupported selected static item definition: {name}")
        path = visual_ref(model["model"], "models")
        if path is None or model["model"] in _BUILTIN_PARENT:
            raise ValueError(f"unsupported selected static item definition: {name}")
        return [path]
    if "loader" in obj or "forge_marker" in obj:
        # Custom loaders have different dependency semantics. Use the
        # reviewed ordinary release packer rather than guessing their paths.
        raise ValueError(f"unsupported custom visual loader: {name}")
    paths = set()

    def reference(value, group):
        if (path := visual_ref(value, group)) is not None:
            paths.add(path)

    def model_rows(rows):
        if rows == []:
            raise ValueError(f"empty blockstate or override model row: {name}")
        for row in rows if isinstance(rows, list) else [rows]:
            if not isinstance(row, dict) or "model" not in row:
                raise ValueError(f"unsupported blockstate model row: {name}")
            reference(row["model"], "models")

    if kind == "blockstates":
        variants, multipart = obj.get("variants", {}), obj.get("multipart", [])
        if (not isinstance(variants, dict) or not isinstance(multipart, list)
                or not (variants or multipart)):
            raise ValueError(f"unsupported blockstate form: {name}")
        for rows in variants.values():
            model_rows(rows)
        for part in multipart:
            if not isinstance(part, dict) or "apply" not in part:
                raise ValueError(f"unsupported multipart form: {name}")
            model_rows(part["apply"])
    else:
        if "parent" in obj:
            reference(obj["parent"], "models")

        def texture(value):
            if isinstance(value, str) and re.fullmatch(r"#[A-Za-z0-9_.-]+", value):
                # Alias resolution remains the client renderer's work; follow
                # every concrete texture named by this model and its parents.
                return
            reference(value, "textures")

        textures, elements, overrides = obj.get("textures", {}), obj.get("elements", []), obj.get("overrides", [])
        if not isinstance(textures, dict) or not isinstance(elements, list) or not isinstance(overrides, list):
            raise ValueError(f"unsupported model form: {name}")
        for value in textures.values():
            texture(value)
        for element in elements:
            if not isinstance(element, dict) or not isinstance(element.get("faces", {}), dict):
                raise ValueError(f"unsupported model element: {name}")
            for face in element.get("faces", {}).values():
                if not isinstance(face, dict) or "texture" not in face:
                    raise ValueError(f"unsupported model face: {name}")
                texture(face["texture"])
        for row in overrides:
            model_rows(row)
    return sorted(paths)


def check_visual_cycles(graph):
    checked = set()
    for root in sorted(graph):
        active = set()
        stack = [(root, False)]
        while stack:
            name, leaving = stack.pop()
            if leaving:
                active.remove(name)
                checked.add(name)
            elif name not in checked:
                if name in active:
                    raise ValueError(f"cyclic selected visual dependency: {name}")
                active.add(name)
                stack.append((name, True))
                stack.extend((child, False) for child in reversed(graph.get(name, ())))


def visual_sha(path):
    with Path(path).open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def visual_pin(record, suffix):
    if (not isinstance(record, dict) or set(record) != {"path", "sha256"}
            or not isinstance(record["path"], str) or not isinstance(record["sha256"], str)
            or not re.fullmatch(r"[a-f0-9]{64}", record["sha256"])):
        raise ValueError("expected exact local visual input path and SHA-256")
    path = Path(record["path"])
    if (not path.is_absolute() or path.suffix != suffix or not path.is_file()
            or path.resolve(strict=True) != path or visual_sha(path) != record["sha256"]):
        raise ValueError(f"noncanonical local input or hash mismatch: {path}")
    return path, record["sha256"]


def visual_zip_entries(archive):
    rows = archive.infolist()
    if len({row.filename for row in rows}) != len(rows):
        raise ValueError("duplicate entry in immutable native package")
    return {row.filename: row for row in rows}


def visual_entry_hashes(archive, entries):
    result = {}
    for name, info in entries.items():
        with archive.open(info) as source:
            result[name] = hashlib.file_digest(source, "sha256").hexdigest()
    return result


def visual_entry_metadata(entries):
    # Copy mode must retain every pre-existing ZIP entry's central-directory
    # metadata as well as content and archive comment.
    fields = ("orig_filename", "filename", "date_time", "compress_type", "comment", "extra",
              "create_system", "create_version", "extract_version", "reserved", "flag_bits", "volume", "internal_attr",
              "external_attr", "CRC", "compress_size", "file_size", "header_offset")
    return {name: tuple(getattr(info, field) for field in fields) for name, info in entries.items()}


def add_visual_notices(source, carried, original_archives, donors, contributing, create_sources,
                       added, provenance, read_asset):
    # Preserve the existing original-art attribution policy. Select the
    # notice only from the actual contributing Create archive.
    for i in sorted(contributing):
        origin, target = CREATE_NOTICE
        rows = [info for info in original_archives[i].infolist() if info.filename == origin]
        if donors[i][0].name == CREATE or i in create_sources or rows:
            # Renaming an original archive cannot omit its known Create notice,
            # even if the selected visual was contributed in another namespace.
            if len(rows) != 1 or not 0 < rows[0].file_size <= ASSET_LIMIT:
                raise ValueError(f"missing or ambiguous Create asset license: {origin}")
            raw = read_asset(original_archives[i], rows[0])
            if target in carried:
                if read_asset(source, carried[target]) != raw:
                    raise ValueError(f"conflicting bundled Create asset license: {target}")
            else:
                if target in added and added[target] != raw:
                    raise ValueError(f"conflicting selected Create asset license: {target}")
                added[target] = raw
                provenance[target] = {"sha256": hashlib.sha256(raw).hexdigest(), "source_sha256": donors[i][1]}



def publish_visual_copy(native, pins, output, baseline, source_comment, selected, added, provenance,
                        *, prior_metadata=None, revalidate=None):
    # A new sibling output is always published separately. All original
    # entries must survive byte-identically. An interrupted or failed check
    # never mutates the input or publishes a partial destination.
    with tempfile.TemporaryDirectory(dir=output.parent) as folder:
        candidate = Path(folder) / "visual.mmc"
        shutil.copy2(native[0], candidate)
        if visual_sha(candidate) != native[1]:
            raise ValueError("native package changed during visual copy")
        if added:
            with ZipFile(candidate, "a", ZIP_DEFLATED) as target:
                for name, raw in sorted(added.items()):
                    target.writestr(name, raw)
        with ZipFile(candidate) as merged:
            entries = visual_zip_entries(merged)
            if (merged.comment != source_comment or set(entries) != set(baseline) | set(added)
                    or (prior_metadata is not None and visual_entry_metadata(
                        {name: entries[name] for name in baseline}) != prior_metadata)
                    or visual_entry_hashes(merged, {name: entries[name] for name in baseline}) != baseline
                    or visual_entry_hashes(merged, {name: entries[name] for name in added})
                    != {name: row["sha256"] for name, row in provenance.items()}):
                raise ValueError("selected visual copy altered an original or selected entry")
        if any(visual_sha(path) != digest for path, digest in pins):
            raise ValueError("selected visual input changed before publication")
        if revalidate is not None:
            revalidate()
        digest = visual_sha(candidate)
        os.link(candidate, output)  # atomic no-clobber publication in the existing output directory
    return {"input_sha256": native[1], "output_sha256": digest, "prior_entries": len(baseline),
            "selected": dict(sorted(selected.items())), "added": dict(sorted(provenance.items()))}


def fill_visual_seeds(plan):
    """Publish a new exact package copy from pinned local inputs and selected static visuals."""
    if (not isinstance(plan, dict) or set(plan) != {"package", "output", "sources", "vanilla", "seeds"}
            or not isinstance(plan["output"], str)
            or not isinstance(plan["sources"], list) or not 1 <= len(plan["sources"]) <= 8
            or not isinstance(plan["vanilla"], list) or len(plan["vanilla"]) > 1
            or not isinstance(plan["seeds"], list) or not 1 <= len(plan["seeds"]) <= 256
            or not all(isinstance(name, str) for name in plan["seeds"])
            or len(set(plan["seeds"])) != len(plan["seeds"])):
        raise ValueError("invalid selected visual copy plan")
    native = visual_pin(plan["package"], ".mmc")
    donors = [visual_pin(row, ".jar") for row in plan["sources"]]
    clients = [visual_pin(row, ".jar") for row in plan["vanilla"]]
    pins = [native, *donors, *clients]
    if len({path for path, _ in pins}) != len(pins):
        raise ValueError("duplicate selected visual input")
    output = Path(plan["output"])
    if (not output.is_absolute() or output.suffix != ".mmc"
            or not output.parent.is_dir() or output.parent.resolve(strict=True) != output.parent
            or output.exists() or output.is_symlink()):
        raise ValueError("expected a new canonical visual package output")
    for name in plan["seeds"]:
        visual_path(name, items=True)
        if name.endswith(".mcmeta"):
            raise ValueError("texture animation metadata is selected only with its original texture")

    added, provenance, selected, graph = {}, {}, {}, {}
    contributing, create_sources = set(), set()
    processed_bytes = 0
    with ExitStack() as stack:
        source = stack.enter_context(ZipFile(native[0]))
        carried = visual_zip_entries(source)
        baseline = visual_entry_hashes(source, carried)
        source_comment = source.comment
        original_archives = [stack.enter_context(ZipFile(path)) for path, _ in donors]
        client_names = {}
        for path, _ in clients:
            with ZipFile(path) as archive:
                for info in archive.infolist():
                    if not info.is_dir() and info.filename.startswith("assets/minecraft/"):
                        client_names[info.filename] = client_names.get(info.filename, 0) + 1
        # Index metadata only. No broad asset extraction or audio reading.
        original = {}
        for i, archive in enumerate(original_archives):
            for info in archive.infolist():
                if not info.is_dir() and (_VISUAL_PATH.fullmatch(info.filename)
                                          or _VISUAL_ITEM_PATH.fullmatch(info.filename)):
                    original.setdefault(info.filename, []).append((i, info))

        def read_asset(archive, info):
            nonlocal processed_bytes
            if not 0 <= info.file_size <= ASSET_LIMIT:
                raise ValueError(f"oversized visual asset: {info.filename}")
            processed_bytes += info.file_size
            if processed_bytes > VISUAL_MAX_BYTES:
                raise ValueError("visual dependency bytes exceed the selected copy limit")
            return archive.read(info)

        def add_original(name, i, info):
            raw = read_asset(original_archives[i], info)
            added[name] = raw
            provenance[name] = {"sha256": hashlib.sha256(raw).hexdigest(), "source_sha256": donors[i][1]}
            contributing.add(i)
            if name.startswith("assets/create/"):
                create_sources.add(i)
            return raw

        pending = list(reversed(sorted(plan["seeds"])))
        while pending:
            name = pending.pop()
            if name in selected:
                continue
            visual_path(name, items=True)
            if len(selected) >= VISUAL_MAX_PATHS:
                raise ValueError("too many selected visual dependency paths")
            if name in carried:
                selected[name] = "native"
                raw = read_asset(source, carried[name])
            elif name in client_names:
                if client_names[name] != 1:
                    raise ValueError(f"ambiguous stock client visual: {name}")
                selected[name] = "vanilla"
                continue  # names-only exclusion; never read the client's assets
            else:
                choices = original.get(name, [])
                if len(choices) != 1:
                    raise ValueError(f"missing or ambiguous selected original visual: {name}")
                i, info = choices[0]
                selected[name] = "original"
                raw = add_original(name, i, info)
                # Do not append original animation metadata to an existing
                # native texture override. Metadata belongs to this donor.
                meta = name + ".mcmeta"
                if name.endswith(".png") and meta not in carried:
                    meta_choices = [(n, entry) for n, entry in original.get(meta, []) if n == i]
                    if len(meta_choices) > 1:
                        raise ValueError(f"ambiguous selected animation metadata: {meta}")
                    if meta_choices:
                        visual_path(meta)
                        if len(selected) >= VISUAL_MAX_PATHS:
                            raise ValueError("too many selected visual dependency paths")
                        add_original(meta, *meta_choices[0])
                        selected[meta] = "original"
            graph[name] = visual_dependencies(name, raw)
            pending.extend(reversed(graph[name]))
        check_visual_cycles(graph)

        add_visual_notices(source, carried, original_archives, donors, contributing, create_sources,
                           added, provenance, read_asset)

    return publish_visual_copy(native, pins, output, baseline, source_comment, selected, added, provenance)


def visual_stage_source(port, revision):
    """Pin the existing port art inputs to one real clean Git source."""
    if (not isinstance(port, str) or not isinstance(revision, str)
            or not re.fullmatch(r"[0-9a-f]{40}", revision)):
        raise ValueError("expected a canonical port and exact stage producer revision")
    port = Path(port)
    if (not port.is_absolute() or port.resolve(strict=True) != port or not port.is_dir()
            or port.parent.name != "mods" or not re.fullmatch(r"[a-z0-9_-]+", port.name)):
        raise ValueError("expected an existing canonical mods/ port")
    root = port.parent.parent
    cmd = ["git", "--no-replace-objects", "-C", str(root)]
    prefix = port.relative_to(root).as_posix()
    paths = [prefix + "/resources", prefix + "/screen-art.json"]
    resources = port / "resources"

    def check():
        if (resources.is_symlink() or (resources.exists() and
                (not resources.is_dir() or resources.resolve(strict=True) != resources))):
            raise ValueError("noncanonical visual stage resources directory")
        if (Path(subprocess.check_output([*cmd, "rev-parse", "--show-toplevel"]).decode().strip()).resolve() != root
                or subprocess.check_output([*cmd, "rev-parse", "--verify", "HEAD^{commit}"]).decode().strip() != revision
                or subprocess.check_output([*cmd, "status", "--porcelain=v1", "--untracked-files=all",
                                            "--ignored=matching", "--", *paths])):
            raise ValueError("visual stage requires its exact clean tracked port source")

    check()
    tracked = {}
    listing = subprocess.check_output([*cmd, "ls-tree", "-rlz", "--full-tree", revision, "--", *paths])
    for line in listing.split(b"\0"):
        if not line:
            continue
        header, name = line.split(b"\t", 1)
        mode, kind, oid, size = header.decode("ascii").split()
        name = name.decode()
        # The resolver also discovers roots by filename, even if its eventual
        # descriptor bytes come from the immutable native package. Reject a
        # nonregular tracked input before discovery, not only when read.
        if kind != "blob" or mode not in {"100644", "100755"}:
            raise ValueError(f"nonregular tracked visual stage input: {name}")
        if name in tracked:
            raise ValueError("duplicate tracked visual stage input")
        tracked[name] = (mode, kind, oid, size)
    return root, port, tracked, check


def fill_visual_stage(plan):
    """Reproduce an exact existing port_art stage and append static visuals only."""
    import port_art

    required = {"package", "output", "stage", "receipt", "sources", "vanilla",
                "port", "revision", "models", "screens"}
    if (not isinstance(plan, dict) or set(plan) != required or not isinstance(plan["output"], str)
            or not isinstance(plan["sources"], list) or not 1 <= len(plan["sources"]) <= 8
            or not isinstance(plan["vanilla"], list) or len(plan["vanilla"]) > 1
            or not isinstance(plan["models"], list) or len(plan["models"]) > 256
            or not all(isinstance(name, str) and re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", name)
                       for name in plan["models"])
            or len(set(plan["models"])) != len(plan["models"])
            or type(plan["screens"]) is not bool):
        raise ValueError("invalid selected static visual stage plan")
    native = visual_pin(plan["package"], ".mmc")
    staged = visual_pin(plan["stage"], ".zip")
    receipt = visual_pin(plan["receipt"], ".json")
    donors = [visual_pin(row, ".jar") for row in plan["sources"]]
    clients = [visual_pin(row, ".jar") for row in plan["vanilla"]]
    pins = [native, staged, receipt, *donors, *clients]
    if len({path for path, _ in pins}) != len(pins):
        raise ValueError("duplicate selected visual stage input")
    output = Path(plan["output"])
    if (not output.is_absolute() or output.suffix != ".mmc"
            or not output.parent.is_dir() or output.parent.resolve(strict=True) != output.parent
            or output.exists() or output.is_symlink()):
        raise ValueError("expected a new canonical visual package output")
    with receipt[0].open("rb") as handle:
        raw = handle.read((64 << 10) + 1)
    if len(raw) > 64 << 10 or hashlib.sha256(raw).hexdigest() != receipt[1]:
        raise ValueError("visual producer receipt changed or is oversized")
    reported = exact_visual_json(raw, str(receipt[0]))
    if (not isinstance(reported, dict) or reported.get("served") is not False
            or reported.get("pack_sha256") != staged[1]
            or reported.get("sources") != {str(path): digest for path, digest in donors}):
        raise ValueError("visual stage requires its actual port_art producer receipt")
    root, port, tracked, check_source = visual_stage_source(plan["port"], plan["revision"])
    if output.is_relative_to(port):
        raise ValueError("visual stage output cannot be written inside the producer port")
    local_reads, original_reads = {}, {}
    donor_index = {path: index for index, (path, _) in enumerate(donors)}
    contributing, create_sources = set(), set()
    recipe_keys = {}
    rules = port / "screen-art.json"

    def observe(origin, member, data):
        # The existing typed resolver reports the exact bytes it actually used.
        # This excludes ambient untracked local assets and proves a composition
        # against the actual tracked screen-art rule, not merely a ZIP suffix.
        if member is None:
            if origin != origin.resolve() or not origin.is_relative_to(port):
                raise ValueError(f"noncanonical local visual input: {origin}")
            relative = origin.relative_to(root).as_posix()
            prior = tracked.get(relative)
            if data is None:
                if prior is not None or origin.exists() or origin.is_symlink():
                    raise ValueError(f"unexpected absent tracked visual input: {origin}")
                record = None
            else:
                oid = hashlib.sha1(f"blob {len(data)}\0".encode())
                oid.update(data)
                if (not prior or prior[0] not in {"100644", "100755"} or prior[1] != "blob"
                        or prior[2] != oid.hexdigest() or prior[3] != str(len(data))
                        or not origin.is_file()):
                    raise ValueError(f"visual input is not its exact tracked source: {origin}")
                record = hashlib.sha256(data).hexdigest()
            if origin in local_reads and local_reads[origin] != record:
                raise ValueError(f"local visual input changed during stage: {origin}")
            local_reads[origin] = record
            if origin == rules and data is not None:
                recipes = exact_visual_json(data, str(rules))
                if not isinstance(recipes, dict):
                    raise ValueError("invalid tracked screen art recipes")
                recipe_keys.update({key: record for key in recipes})
            return
        if (not isinstance(member, str) or not member.startswith("assets/")
                or any(part in {"", ".", ".."} for part in member.split("/"))):
            raise ValueError("noncanonical selected visual stage member")
        origin = origin.resolve(strict=True)
        if origin == native[0]:
            # Native descriptors are allowed only as the existing model/screen
            # resolver's definitions. Never take an audio/data stage.
            if not re.fullmatch(r"assets/[a-z0-9_.-]+/moddedmc/[a-z0-9_./-]+\.json", member):
                visual_path(member)
            return
        if origin not in donor_index:
            raise ValueError("unexpected visual stage provider")
        visual_path(member)
        index = donor_index[origin]
        digest = hashlib.sha256(data).hexdigest()
        key = (index, member)
        if key in original_reads and original_reads[key] != digest:
            raise ValueError(f"original visual changed during stage: {member}")
        original_reads[key] = digest
        contributing.add(index)
        if member.startswith("assets/create/"):
            create_sources.add(index)

    actual, files = port_art.stage(
        port, [path for path, _ in donors], plan["models"], screens=plan["screens"],
        packaged=native[0], client=port_art.ClientAssets(clients[0][0]) if clients else None,
        observe=observe,
    )
    if reported != {**actual, "pack_sha256": staged[1]}:
        raise ValueError("visual stage producer receipt does not reproduce exactly")
    if not 1 <= len(files) <= VISUAL_MAX_PATHS or sum(map(len, files.values())) > VISUAL_MAX_BYTES:
        raise ValueError("visual stage is empty or exceeds the static copy limit")
    provenance = {}
    with ZipFile(staged[0]) as archive:
        entries = visual_zip_entries(archive)
        if set(entries) != set(files):
            raise ValueError("visual stage member set does not reproduce")
        for name, data in sorted(files.items()):
            visual_path(name)
            info = entries[name]
            if info.is_dir() or info.file_size != len(data) or not 0 <= info.file_size <= ASSET_LIMIT:
                raise ValueError(f"invalid selected visual stage member: {name}")
            if archive.read(info) != data:
                raise ValueError(f"visual stage bytes do not reproduce: {name}")
            digest = hashlib.sha256(data).hexdigest()
            choices = [index for (index, member), source_digest in original_reads.items()
                       if member == name and source_digest == digest]
            if len(choices) == 1:
                provenance[name] = {"sha256": digest, "source_sha256": donors[choices[0]][1],
                                    "kind": "original"}
            elif not choices and name in recipe_keys:
                provenance[name] = {"sha256": digest, "recipe_sha256": recipe_keys[name],
                                    "kind": "composed"}
            else:
                raise ValueError(f"unproved original or composed visual stage member: {name}")

    def revalidate():
        check_source()
        for path, expected in local_reads.items():
            if expected is None:
                if path.exists() or path.is_symlink():
                    raise ValueError(f"absent visual input appeared before publication: {path}")
            elif path.resolve(strict=True) != path or visual_sha(path) != expected:
                raise ValueError(f"tracked visual input changed before publication: {path}")

    added = dict(files)
    selected = {name: "stage" for name in files}
    processed_bytes = 0
    with ExitStack() as stack:
        source = stack.enter_context(ZipFile(native[0]))
        carried = visual_zip_entries(source)
        if set(carried) & set(added):
            raise ValueError("visual stage cannot override a carried package member")
        baseline = visual_entry_hashes(source, carried)
        metadata = visual_entry_metadata(carried)
        source_comment = source.comment
        original_archives = [stack.enter_context(ZipFile(path)) for path, _ in donors]

        def read_asset(archive, info):
            nonlocal processed_bytes
            if not 0 <= info.file_size <= ASSET_LIMIT:
                raise ValueError(f"oversized visual notice: {info.filename}")
            processed_bytes += info.file_size
            if processed_bytes > VISUAL_MAX_BYTES:
                raise ValueError("visual notice bytes exceed selected copy limit")
            return archive.read(info)

        add_visual_notices(source, carried, original_archives, donors, contributing, create_sources,
                           added, provenance, read_asset)
    report = publish_visual_copy(native, pins, output, baseline, source_comment, selected, added, provenance,
                                 prior_metadata=metadata, revalidate=revalidate)
    report.update(stage_sha256=staged[1], producer_receipt_sha256=receipt[1],
                  port_revision=plan["revision"], producer=actual)
    return report


def read_visual_plan(path, digest):
    if not isinstance(digest, str) or not re.fullmatch(r"[a-f0-9]{64}", digest):
        raise ValueError("selected visual plan requires its exact SHA-256")
    with path.open("rb") as source:
        raw = source.read((64 << 10) + 1)
    if len(raw) > 64 << 10 or hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError("selected visual plan is oversized or changed")
    return exact_visual_json(raw, str(path))


def run_visual_seed_plan(path, digest):
    return fill_visual_seeds(read_visual_plan(path, digest))


def run_visual_stage_plan(path, digest):
    return fill_visual_stage(read_visual_plan(path, digest))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("crates", nargs="*", help="default: every port in mods/")
    parser.add_argument("--jars", type=Path, default=ROOT / "cache/port-jars", help="folder with the original releases")
    parser.add_argument("--out", type=Path, default=ROOT / "target/mods-art")
    visual_mode = parser.add_mutually_exclusive_group()
    visual_mode.add_argument("--visual-seed-plan", type=Path, help="copy only the exact selected static visual dependency closure")
    visual_mode.add_argument("--visual-stage-plan", type=Path, help="verify and append a pinned existing port_art static visual stage")
    parser.add_argument("--plan-sha256", help="exact SHA-256 for the selected visual plan")
    args = parser.parse_args()
    if args.visual_seed_plan is not None or args.visual_stage_plan is not None:
        if (args.crates or args.jars != ROOT / "cache/port-jars" or args.out != ROOT / "target/mods-art"):
            parser.error("selected visual copy is separate from building release art")
        try:
            if args.visual_seed_plan is not None:
                report = run_visual_seed_plan(args.visual_seed_plan, args.plan_sha256)
            else:
                report = run_visual_stage_plan(args.visual_stage_plan, args.plan_sha256)
        except (ValueError, OSError, BadZipFile, subprocess.SubprocessError) as error:
            parser.exit(1, f"selected visual copy: {error}\n")
        print(json.dumps(report, sort_keys=True), flush=True)
        return
    if args.plan_sha256 is not None:
        parser.error("--plan-sha256 requires --visual-seed-plan or --visual-stage-plan")
    cache, out = args.jars.resolve(), args.out.resolve()
    crates = args.crates or sorted(
        tomllib.loads(path.read_text(encoding="utf-8"))["package"]["name"] for path in (ROOT / "mods").glob("*/Cargo.toml"))
    missing = {cache / name for crate in crates for name in JARS.get(crate, []) + EXTRA.get(crate, [])
               if not (cache / name).is_file()}
    missing.update(cache.parent / SOURCES[crate] for crate in crates
                   if crate in SOURCES and not (cache.parent / SOURCES[crate]).is_dir())
    if missing:
        sys.exit("Missing packer inputs:\n  " + "\n  ".join(str(path) for path in sorted(missing)))
    vanilla = set()
    for client in cache.glob("minecraft-*-client.jar"):
        with ZipFile(client) as archive:
            vanilla.update(archive.namelist())
    failed = []
    for crate in crates:
        jars = JARS.get(crate, [])
        with ExitStack() as stack:
            destination = out
            if crate in OWNED_RELEASES:
                out.mkdir(parents=True, exist_ok=True)
                destination = Path(stack.enter_context(tempfile.TemporaryDirectory(dir=out)))
            try:
                build(crate, jars, cache, destination)
            except subprocess.CalledProcessError as error:
                failed.append(f"{crate} ({error.returncode})")
                continue
            package = destination / f"{crate}.mmc"
            added = fill(package, [cache / name for name in jars], vanilla)
            if destination != out:
                os.replace(package, out / package.name)
        print(f"{crate}: {len(added)} more original files", flush=True)
    if failed:
        sys.exit("Failed: " + ", ".join(failed))


if __name__ == "__main__":
    main()
