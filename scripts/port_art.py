"""Trace model dependencies or stage a native port's missing art for local testing."""

import argparse
import hashlib
import json
import zipfile
from collections import defaultdict
from contextlib import ExitStack
from pathlib import Path

import port_model_report
import port_obj_art
import port_rig_art
import port_screen_art
import port_sign_art
from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, decode, identifier, safe_path

ASSET_LIMIT = 8 << 20  # pack-mod.ps1 and the server
COMPASS_FRAMES = tuple(f"minecraft:item/compass_{n:02}" for n in range(32))
DISPLAY_CONTEXTS = frozenset({
    "none", "thirdperson_lefthand", "thirdperson_righthand", "firstperson_lefthand",
    "firstperson_righthand", "head", "gui", "ground", "fixed", "on_shelf",
})


class ClientAssets:
    """Index stock resources for one target version. Never stage bytes from the client."""

    def __init__(self, path):
        with safe_path(path).open("rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
            with zipfile.ZipFile(handle) as archive:
                namespaces(archive)
                self.names = frozenset(name for name in archive.namelist() if name.startswith("assets/minecraft/"))
                if ("assets/minecraft/models/item/generated.json" not in self.names
                        or "version.json" not in archive.NameToInfo or archive.getinfo("version.json").file_size > 1 << 20):
                    raise ValueError(f"expected a Minecraft client JAR: {path}")
                version = decode(archive.read("version.json"), "version.json")[0]
                if not isinstance(version, dict) or not isinstance(version.get("id"), str) or not version["id"]:
                    raise ValueError("missing client version ID")
                self.identity = dict(version=version["id"], sha256=digest)


def location(value, folder="models", suffix=".json", *, client=None):
    if not isinstance(value, str) or len(value) > 1024:
        raise ValueError("invalid model reference")
    ns, path = value.split(":", 1) if ":" in value else ("minecraft", value)
    if not all(identifier(part) for part in (ns, *path.split("/"))):
        raise ValueError(f"invalid model reference {value[:120]!r}")
    if client and ns == "minecraft":
        name = f"assets/minecraft/{folder}/{path}{suffix}"
        if name not in client.names:
            raise ValueError(f"missing in Minecraft {client.identity['version']}: {name}")
    if ns not in {"minecraft", "moddedmc"}:
        return f"assets/{ns}/{folder}/{path}{suffix}"


def sprites(textures):
    for value in textures.values():
        if isinstance(value, dict):
            if value.keys() - {"sprite", "force_translucent"} or type(value.get("force_translucent", False)) is not bool:
                raise ValueError("unsupported sprite properties")
            value = value.get("sprite")
        if not isinstance(value, str):
            raise ValueError("invalid model texture")
        yield value


def references(model, client=None):
    """Only concrete, non-vanilla references require an asset provider."""
    if not isinstance(model, dict) or not isinstance(model.get("textures", {}), dict):
        raise ValueError("invalid model definition")
    for folder, suffix, values in (("models", ".json", [model.get("parent")]),
                                   ("textures", ".png", sprites(model.get("textures", {})))):
        for value in values:
            if not isinstance(value, str) or value.startswith("#") or (not client and ":" not in value):
                continue
            if folder == "models" and value in {"builtin/generated", "minecraft:builtin/generated"}:
                continue
            if name := location(value, folder, suffix, client=client):
                yield name


def roots(report):
    for key in report["items"].keys() | report["blocks"].keys():
        namespace, path = key.split(":")
        yield f"assets/{namespace}/models/item/{path}.json"
    for spec in report["blocks"].values():
        for _, model, _, _ in spec["variants"]:
            namespace, path = model.split(":")
            yield f"assets/{namespace}/models/{path}.json"


def namespaces(archive):
    names = archive.namelist()
    if len(names) > MAX_ENTRIES:
        raise ValueError(f"too many entries in {archive.filename}")
    if len(names) != len(set(names)):
        raise ValueError(f"duplicate entries in {archive.filename}")
    return {name.split("/", 2)[1] for name in names if name.startswith("assets/")}


def resolve(report, sources, dependencies, library, *, explicit_models=()):
    """Match the host's exact shipped-file lookup, then its first JAR per namespace."""
    initial = set(roots(report))
    for model in explicit_models:
        if not (path := location(model)):
            raise ValueError("expected an explicit non-vanilla model root")
        initial.add(path)
    pending = sorted(initial, reverse=True)
    if not pending:
        return []
    shipped = {}
    providers = {}
    candidates = defaultdict(set)
    selected = []
    seen = set()
    size = 0
    with ExitStack() as stack:
        def add(path):
            archive = stack.enter_context(zipfile.ZipFile(path))
            for ns in namespaces(archive):
                providers.setdefault(ns, archive)

        for path in dependencies:
            archive = stack.enter_context(zipfile.ZipFile(path))
            for name in archive.namelist():
                if name.startswith("assets/"):
                    shipped.setdefault(name, archive)
        for path in sources:
            add(path)
        for path in library:
            path = Path(path).resolve(strict=True)
            if path.suffix.lower() not in {".jar", ".zip"}:
                raise ValueError(f"expected a local asset archive: {path}")
            with zipfile.ZipFile(path) as archive:
                for ns in namespaces(archive):
                    if ns not in providers:
                        candidates[ns].add(path)
        while pending:
            name = pending.pop()
            if name in seen:
                continue
            seen.add(name)
            if len(seen) > MAX_ENTRIES:
                raise ValueError("asset reference limit exceeded")
            ns = name.split("/")[1]
            if name not in shipped and len(candidates[ns]) > 1:
                raise ValueError(f"multiple archives supply {ns}, select one with --asset-jar")
            archive = shipped.get(name) or providers.get(ns)
            if archive is None and candidates[ns]:
                path = next(iter(candidates[ns]))
                add(path)
                selected.append(path)
                archive = providers.get(ns)
            if archive is None:
                raise ValueError(f"missing {name}, check --asset-jar and --asset-library")
            try:
                entry = archive.getinfo(name)
            except KeyError as error:
                raise ValueError(f"missing {name} in {archive.filename}, check asset order") from error
            if not name.endswith(".json"):
                continue
            size += entry.file_size
            if size > MAX_TOTAL or entry.file_size > MAX_MEMBER:
                raise ValueError("model data exceeds import limits")
            model = decode(archive.read(entry), name)[0]
            for reference in references(model):
                if len(pending) >= MAX_ENTRIES:
                    raise ValueError("asset reference limit exceeded")
                if reference not in seen:
                    pending.append(reference)
    return selected


def check_display_context(node, cases):
    """Reject selectors the host would silently replace with the registered icon."""
    if (node.keys() != {"type", "property", "cases", "fallback"}
            or not 1 <= len(cases) <= len(DISPLAY_CONTEXTS)):
        raise ValueError("display_context requires a selector with cases and a fallback")
    seen = set()
    for case in cases:
        if case.keys() != {"when", "model"}:
            raise ValueError("display_context cases require when and model")
        when = case["when"]
        contexts = [when] if isinstance(when, str) else when
        if not isinstance(contexts, list) or not 1 <= len(contexts) <= len(DISPLAY_CONTEXTS):
            raise ValueError("invalid display_context case")
        for context in contexts:
            if not isinstance(context, str) or context not in DISPLAY_CONTEXTS or context in seen:
                raise ValueError(f"invalid or repeated display_context: {context!r}")
            seen.add(context)


def model_ids(node, depth=0):
    """Visit every branch. A selector's property, tint or case value is not a model ID."""
    if depth > 64 or not isinstance(node, dict) or not isinstance(node.get("type"), str):
        raise ValueError("invalid item model tree")
    kind = node["type"].removeprefix("minecraft:")
    if kind == "empty":
        return
    if kind == "model":
        value = node.get("model")
        location(value)
        if value == "moddedmc:block/placeholder":
            raise ValueError("placeholder in item model tree")
        yield value
        return
    if kind == "condition":
        children = [node.get("on_true"), node.get("on_false")]
    elif kind in {"select", "range_dispatch"}:
        cases = node.get("cases" if kind == "select" else "entries")
        if not isinstance(cases, list) or not all(isinstance(case, dict) for case in cases):
            raise ValueError(f"invalid {kind} branches")
        if kind == "select" and node.get("property") == "minecraft:display_context":
            check_display_context(node, cases)
        children = [case.get("model") for case in cases]
        if "fallback" in node:
            children.append(node["fallback"])
    elif kind == "composite" and isinstance(node.get("models"), list):
        children = node["models"]
    else:
        raise ValueError(f"unsupported item model {kind!r}")
    if not children:
        raise ValueError(f"empty {kind} branches")
    for child in children:
        yield from model_ids(child, depth + 1)


def item_models(node, client=None):
    for model in model_ids(node):
        if name := location(model, client=client):
            yield name


def fluid_sprite_roots(assets, resources, read, served, client):
    """Follow virtual fluid sprites to the same block-atlas aliases as the host."""
    roots = {}
    for path in sorted(assets.glob("*/moddedmc/fluid_sprites.json")):
        name = path.relative_to(resources).as_posix()
        namespace = path.parent.parent.name
        entries = decode(read(name, definition=True), name)[0]
        if not isinstance(entries, list) or len(entries) > MAX_ENTRIES:
            raise ValueError(f"invalid fluid sprite catalog {name}")
        for sprite in entries:
            if not isinstance(sprite, str) or not sprite.startswith(namespace + ":"):
                raise ValueError(f"invalid fluid sprite namespace in {name}")
            texture = sprite.split(":", 1)[1]
            if served and not texture.startswith("block/"):
                texture = f"block/moddedmc/fluid/{texture}"
            target = location(f"{namespace}:{texture}", "textures", ".png", client=client)
            if target is not None:
                if target in roots:
                    raise ValueError(f"duplicate fluid sprite in {name}: {target}")
                roots[target] = name
    return roots


def stage(port, sources, models=(), *, served=False, screens=False, registered=None, select=(), available=False,
          packaged=None, signs=None, client=None, only_registered=False, observe=None):
    """Stage missing files, or verify what the server actually sends for each native definition."""
    if served and len(sources) != 1:
        raise ValueError("specify one server resource pack")
    if port is None and (not models or served or screens or registered or packaged):
        raise ValueError("release-only art checks need explicit model roots")
    resources = Path(port).resolve(strict=True) / "resources" if port is not None else None
    assets = resources / "assets" if resources is not None else None
    files = {}
    if not registered and (select or available):
        raise ValueError("--select and --available require --registered")
    if only_registered and (not registered or not select or models or screens):
        raise ValueError("targeted art checks require selected native registrations only")
    visited = {}
    active = set()
    size = 0
    parts = 0
    obj_parts = 0
    obj_items = 0
    roots = {}
    screen_roots, recipes = {}, {}
    chest_catalog = {}
    with ExitStack() as stack:
        package = None
        if packaged:
            package = stack.enter_context(zipfile.ZipFile(packaged))
            namespaces(package)
        archives = []
        hashes = {}
        for source in sources:
            handle = stack.enter_context(Path(source).open("rb"))
            hashes[str(source)] = hashlib.file_digest(handle, "sha256").hexdigest()
            archive = stack.enter_context(zipfile.ZipFile(handle))
            namespaces(archive)
            archives.append(archive)

        def read(name, optional=False, *, definition=False, stage=True):
            nonlocal size
            path = resources / name if resources is not None else None
            # Only trusted native descriptors can supply expectations. Served model
            # and texture bytes must always come from the captured resource pack.
            shipped = package is not None and (definition or not served) and name in package.NameToInfo
            if definition and not shipped and (package is not None or path is None or not path.is_file()):
                if optional:
                    return None
                raise ValueError(f"missing native definition {name}")
            local = not shipped and (definition or (not served and path is not None and path.is_file()))
            if local:
                safe_path(path)
                length = path.stat().st_size
            else:
                providers = [package] if shipped else [a for a in archives if name in a.NameToInfo]
                if not providers and optional:
                    return None
                if len(providers) != 1:
                    reason = "multiple archives supply" if providers else "missing"
                    raise ValueError(f"{reason} {name}")
                archive, = providers
                length = archive.getinfo(name).file_size
            size += length
            if length > ASSET_LIMIT or size > MAX_TOTAL:
                raise ValueError(f"asset exceeds import limits: {name}")
            data = path.read_bytes() if local else archive.read(name)
            if observe is not None:
                observe(path if local else Path(archive.filename), None if local else name, data)
            if stage and not local and not served and not shipped:
                files[name] = data
            return data

        def visit(name, via):
            nonlocal size
            if name in active:
                raise ValueError(f"{via}: circular model parent {name}")
            if name in visited:
                return
            if len(visited) >= MAX_ENTRIES or len(active) > 64:
                raise ValueError(f"{via}: asset reference limit exceeded")
            visited[name] = None
            try:
                if name in recipes and not served:
                    if read(name, optional=True, stage=False) is not None:
                        raise ValueError(f"refusing to replace existing texture {name}")
                    raw = port_screen_art.compose(name, recipes[name], read)
                    size += len(raw)
                    if len(raw) > ASSET_LIMIT or size > MAX_TOTAL:
                        raise ValueError(f"screen art exceeds import limits: {name}")
                    files[name] = raw
                else:
                    raw = read(name)
                if name.endswith(".png"):
                    if not raw.startswith(b"\x89PNG\r\n\x1a\n"):
                        raise ValueError(f"invalid PNG {name}")
                    meta = name + ".mcmeta"
                    if (metadata := read(meta, optional=True)) is not None:
                        decode(metadata, meta)
                    return
                model = decode(raw, name)[0]
                if not isinstance(model, dict) or "loader" in model:
                    raise ValueError(f"unsupported model definition {name}")
                if "parent" in model:
                    location(model["parent"])
                textures = model.get("textures", {})
                if not isinstance(textures, dict):
                    raise ValueError(f"invalid model textures {name}")
                if "moddedmc:block/placeholder" in (model.get("parent"), *sprites(textures)):
                    raise ValueError(f"placeholder in {name}")
                children = set(references(model, client))
            except ValueError as error:
                raise ValueError(f"{via}: {error}") from error
            active.add(name)
            for child in sorted(children):
                visit(child, name)
            active.remove(name)

        # A targeted trial follows the selected registration's own dependencies.
        # Other display parts and loose models still belong to the full port audit.
        if not served and assets is not None and not only_registered:
            for path in sorted(assets.glob("*/models/**/*.json")):
                name = path.relative_to(resources).as_posix()
                if not all(map(identifier, name.split("/"))):
                    raise ValueError(f"invalid local model path {name}")
                roots[name] = "native model"
        descriptors = ("*/moddedmc/display_parts.json", "*/moddedmc/item_definitions/**/*.json")
        for pattern in descriptors if assets is not None and not only_registered else ():
            if registered and "item_definitions" in pattern:
                continue  # Check the selected items below, including package-only overrides.
            for path in sorted(assets.glob(pattern)):
                name = path.relative_to(resources).as_posix()
                data = decode(read(name, definition=True), name)[0]
                if not isinstance(data, dict):
                    raise ValueError(f"invalid definitions in {name}")
                display = pattern.endswith("display_parts.json")
                if display:
                    parts += len(data)
                else:
                    data = {path.stem: data}
                for key, part in data.items():
                    try:
                        if display and isinstance(part, str):
                            part = {"model": {"type": "minecraft:model", "model": part}}
                        if display and isinstance(part, dict) and "obj" in part:
                            port_obj_art.check(part, path.parent.parent.name, key, read, visit, served, client)
                            obj_parts += 1
                            continue
                        if not isinstance(part, dict) or "obj" in part:
                            raise ValueError("unsupported display part")
                        if served:
                            target = (f"assets/{path.parent.parent.name}/items/moddedmc/parts/{key}.json"
                                      if display else name.replace("/moddedmc/item_definitions/", "/items/"))
                            actual = decode(read(target), target)[0]
                            if not isinstance(actual, dict) or actual.get("model") != part.get("model"):
                                raise ValueError(f"server substituted model in {target}")
                        for root in item_models(part.get("model"), client):
                            roots[root] = f"{name} {key}"
                    except ValueError as error:
                        raise ValueError(f"{name} {key}: {error}") from error
        if assets is not None and not only_registered:
            for path in sorted(assets.glob("*/moddedmc/item_meshes.json")):
                obj_items += port_obj_art.check_items(path.parent.parent.name, read, visit, served, client)
        for value in models:
            if root := location(value, client=client):
                roots[root] = "--model"
        virtual_fluids = (fluid_sprite_roots(assets, resources, read, served, client)
                          if assets is not None and not only_registered else {})
        roots.update(virtual_fluids)
        if screens:
            screen_roots, recipes = port_screen_art.roots(resources, read, observe=observe)
            if not screen_roots:
                raise ValueError(f"no native screen textures under {assets}")
            roots.update(screen_roots)
        if not roots and not parts and not registered:
            raise ValueError(f"no native model roots under {assets}, supply --model")
        for root, via in sorted(roots.items()):
            visit(root, via)
        if registered:
            digest = next(iter(hashes.values())) if served else None
            row, selected = port_model_report.selection(registered, select, digest)
            catalog = port_rig_art.descriptors(package.namelist() if package is not None else
                                               (p.relative_to(resources).as_posix()
                                                for p in assets.glob("*/moddedmc/rigs/**/*.json")))
            rigs = {}
            ready, review, vanilla = [], {}, []
            for key in selected:
                counts = len(visited), len(files)
                try:
                    ns, path = key.split(":")
                    descriptor = f"assets/{ns}/moddedmc/item_definitions/{path}.json"
                    override = (read(descriptor, optional=True, definition=True)
                                if key in row["items"] else None)
                    ids, item = port_model_report.references(row, key, override is not None)
                    # The host turns this virtual item into a range of real frame models.
                    if item == "minecraft:item/compass":
                        ids.remove(item)
                        ids.extend(COMPASS_FRAMES)
                    if override is not None:
                        document, expected_hash = decode(override, descriptor)
                        override_ids = list(model_ids(document.get("model"))) if isinstance(document, dict) else []
                        if not override_ids:
                            raise ValueError(f"empty native item definition in {descriptor}")
                        ids.extend(override_ids)
                        if served:
                            name = f"assets/{ns}/items/{path}.json"
                            if decode(read(name), name)[1] != expected_hash:
                                raise ValueError(f"server substituted item definition in {name}")
                    chest = None
                    if states := row["chests"].get(key):
                        chest, images = port_model_report.chest(key, states, read, served, chest_catalog)
                        for image in images:
                            visit(image, key)
                    if kind := row["special"].get(key):
                        if kind in port_model_report.SIGNS:
                            for image in port_sign_art.images(key, kind, signs or {}, read, served):
                                visit(image, key)
                        elif served:
                            ids.extend(port_model_report.projected(kind, key, read, model_ids))
                        else:
                            ids.extend(port_model_report.multipart(kind, key, read))
                    if served and item:
                        name = location(key, "items")
                        if not name:
                            raise ValueError("cannot verify an engine-owned item")
                        actual = decode(read(name), name)[0]
                        model = actual.get("model") if isinstance(actual, dict) else None
                        if chest:
                            expected = {"type": "minecraft:special", "base": item,
                                        "model": {"type": "minecraft:chest", "texture": chest}}
                            observed = model
                        else:
                            observed = set(model_ids(model))
                            expected = set(COMPASS_FRAMES) if item == "minecraft:item/compass" else {item}
                        if observed != expected:
                            raise ValueError(f"server substituted {item} in {name}")
                    names = [root for value in ids if (root := location(value, client=client))]
                    if served:
                        names.extend(f"assets/moddedmc/models/{value.split(':')[1]}.json"
                                     for value in ids if value.startswith("moddedmc:") and value != "moddedmc:block/empty")
                    for root in names:
                        visit(root, key)
                    if descriptors := catalog.get(key):
                        for _, descriptor in descriptors:
                            port_rig_art.check(descriptor, read, visit, served, files, client)
                        rigs[key] = [model for model, _ in descriptors]
                    if only_registered and key in row["items"]:
                        obj_items += port_obj_art.check_items(ns, read, visit, served, client, selected=path)
                    roots.update(dict.fromkeys(names, key))
                    if (not chest and ids and all(value.startswith("minecraft:") for value in ids)
                            and key not in row["special"] and key not in rigs):
                        vanilla.append(key)
                    ready.append(key)
                except ValueError as error:
                    if not available:
                        raise ValueError(f"{key}: {error}") from error
                    # Discard every dependency unique to this registration, including
                    # unfinished parents. Later registrations must retry a failed root.
                    active.clear()
                    for index, length in zip((visited, files), counts):
                        while len(index) > length:
                            index.popitem()
                    review[key] = str(error)
    report = dict(sources=hashes, served=served, display_parts=parts, roots=len(roots), resolved=len(visited),
                  staged=len(files), bytes=sum(map(len, files.values())))
    if virtual_fluids:
        report["virtual_fluid_sprites"] = len(virtual_fluids)
    if obj_parts:
        report["obj_display_parts"] = obj_parts
    if obj_items:
        report["obj_items"] = obj_items
    if client:
        report["client"] = client.identity
    if screens:
        report.update(screen_textures=len(screen_roots), composed=0 if served else len(recipes))
    if registered:
        report.update(registered=len(selected), ready=ready, review=review, vanilla=vanilla, rigs=rigs,
                      native_pack=row["pack_sha256"])
    return report, files


def write_pack(output, files):
    safe_path(output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "x") as pack:
        for name, raw in sorted(files.items()):
            pack.writestr(zipfile.ZipInfo(name), raw, compress_type=zipfile.ZIP_DEFLATED)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jars", nargs="+", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    parser.add_argument("--model", action="append", default=[], help="Additional namespace:path model")
    parser.add_argument("--registered", type=Path, help="Native host's cache/moddedmc/native-models.json")
    parser.add_argument("--package", type=Path, help="Use the trusted native package's actual asset definitions")
    parser.add_argument("--client-jar", type=Path, help="Check vanilla model and sprite paths in this Minecraft client")
    parser.add_argument("--select", action="append", default=[], help="Registered ID or namespace:path* pattern")
    parser.add_argument("--available", action="store_true", help="Report refused registrations and keep complete ones")
    parser.add_argument("--screens", action="store_true", help="Include native GUI textures and reviewed tiled backgrounds")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--out", type=Path, help="New local-only -AssetPack ZIP in cache/ (default: inspect only)")
    mode.add_argument("--served", action="store_true", help="Check the server's resource-pack ZIP against native definitions")
    args = parser.parse_args()
    try:
        report, files = stage(args.port, args.jars, args.model, served=args.served, screens=args.screens,
                              registered=args.registered, select=args.select, available=args.available, packaged=args.package,
                              client=ClientAssets(args.client_jar) if args.client_jar else None)
        if args.out:
            cache = Path(__file__).resolve().parents[1] / "cache"
            if args.out.suffix != ".zip" or not args.out.resolve().is_relative_to(cache):
                raise ValueError("choose a new .zip under cache/")
            write_pack(args.out, files)
            report["pack_sha256"] = hashlib.sha256(args.out.read_bytes()).hexdigest()
        print(json.dumps(report, sort_keys=True))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))
