"""Trace model dependencies or stage a native port's missing art for local testing."""

import argparse
import hashlib
import json
import zipfile
from collections import defaultdict
from contextlib import ExitStack
from pathlib import Path

import port_screen_art
from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, decode, identifier, safe_path

ASSET_LIMIT = 8 << 20  # pack-mod.ps1 and the server


def location(value, folder="models", suffix=".json"):
    if not isinstance(value, str) or len(value) > 1024:
        raise ValueError("invalid model reference")
    ns, path = value.split(":", 1) if ":" in value else ("minecraft", value)
    if not all(identifier(part) for part in (ns, *path.split("/"))):
        raise ValueError(f"invalid model reference {value[:120]!r}")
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


def references(model):
    """Only concrete, non-vanilla references require an asset provider."""
    if not isinstance(model, dict) or not isinstance(model.get("textures", {}), dict):
        raise ValueError("invalid model definition")
    for folder, suffix, values in (("models", ".json", [model.get("parent")]),
                                   ("textures", ".png", sprites(model.get("textures", {})))):
        for value in values:
            if not isinstance(value, str) or value.startswith("#") or ":" not in value:
                continue
            if name := location(value, folder, suffix):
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


def resolve(report, sources, dependencies, library):
    """Match the host's exact shipped-file lookup, then its first JAR per namespace."""
    pending = sorted(set(roots(report)), reverse=True)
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


def item_models(node, depth=0):
    """Visit every branch. A selector's property, tint or case value is not a model ID."""
    if depth > 64 or not isinstance(node, dict) or not isinstance(node.get("type"), str):
        raise ValueError("invalid item model tree")
    kind = node["type"].removeprefix("minecraft:")
    if kind == "empty":
        return
    if kind == "model":
        if name := location(node.get("model")):
            yield name
        return
    if kind == "condition":
        children = [node.get("on_true"), node.get("on_false")]
    elif kind in {"select", "range_dispatch"}:
        cases = node.get("cases" if kind == "select" else "entries")
        if not isinstance(cases, list) or not all(isinstance(case, dict) for case in cases):
            raise ValueError(f"invalid {kind} branches")
        children = [case.get("model") for case in cases]
        if "fallback" in node:
            children.append(node["fallback"])
    elif kind == "composite" and isinstance(node.get("models"), list):
        children = node["models"]
    else:
        raise ValueError(f"unsupported item model {kind!r}")
    for child in children:
        yield from item_models(child, depth + 1)


def stage(port, sources, models=(), *, served=False, screens=False):
    """Stage missing files, or verify what the server actually sends for each native definition."""
    if served and len(sources) != 1:
        raise ValueError("specify one server resource pack")
    resources = Path(port).resolve(strict=True) / "resources"
    assets = resources / "assets"
    files = {}
    visited = set()
    active = set()
    size = 0
    parts = 0
    roots = {}
    screen_roots, recipes = {}, {}
    with ExitStack() as stack:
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
            path = resources / name
            local = definition or (not served and path.is_file())
            if local:
                safe_path(path)
                length = path.stat().st_size
            else:
                providers = [a for a in archives if name in a.NameToInfo]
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
            if stage and not local and not served:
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
            visited.add(name)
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
                children = set(references(model))
            except ValueError as error:
                raise ValueError(f"{via}: {error}") from error
            active.add(name)
            for child in sorted(children):
                visit(child, name)
            active.remove(name)

        if not served:
            for path in sorted(assets.glob("*/models/**/*.json")):
                name = path.relative_to(resources).as_posix()
                if not all(map(identifier, name.split("/"))):
                    raise ValueError(f"invalid local model path {name}")
                roots[name] = "native model"
        for pattern in ("*/moddedmc/display_parts.json", "*/moddedmc/item_definitions/**/*.json"):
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
                        if not isinstance(part, dict) or "obj" in part:
                            raise ValueError("unsupported display part")
                        if served:
                            target = (f"assets/{path.parent.parent.name}/items/moddedmc/parts/{key}.json"
                                      if display else name.replace("/moddedmc/item_definitions/", "/items/"))
                            actual = decode(read(target), target)[0]
                            if not isinstance(actual, dict) or actual.get("model") != part.get("model"):
                                raise ValueError(f"server substituted model in {target}")
                        for root in item_models(part.get("model")):
                            roots[root] = f"{name} {key}"
                    except ValueError as error:
                        raise ValueError(f"{name} {key}: {error}") from error
        for value in models:
            if root := location(value):
                roots[root] = "--model"
        if screens:
            screen_roots, recipes = port_screen_art.roots(resources, read)
            if not screen_roots:
                raise ValueError(f"no native screen textures under {assets}")
            roots.update(screen_roots)
        if not roots and not parts:
            raise ValueError(f"no native model roots under {assets}, supply --model")
        for root, via in sorted(roots.items()):
            visit(root, via)
    report = dict(sources=hashes, served=served, display_parts=parts, roots=len(roots), resolved=len(visited),
                  staged=len(files), bytes=sum(map(len, files.values())))
    if screens:
        report.update(screen_textures=len(screen_roots), composed=0 if served else len(recipes))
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
    parser.add_argument("--screens", action="store_true", help="Include native GUI textures and reviewed tiled backgrounds")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--out", type=Path, help="New local-only -AssetPack ZIP in cache/ (default: inspect only)")
    mode.add_argument("--served", action="store_true", help="Check the server's resource-pack ZIP against native definitions")
    args = parser.parse_args()
    try:
        report, files = stage(args.port, args.jars, args.model, served=args.served, screens=args.screens)
        if args.out:
            cache = Path(__file__).resolve().parents[1] / "cache"
            if args.out.suffix != ".zip" or not args.out.resolve().is_relative_to(cache):
                raise ValueError("choose a new .zip under cache/")
            write_pack(args.out, files)
            report["pack_sha256"] = hashlib.sha256(args.out.read_bytes()).hexdigest()
        print(json.dumps(report, sort_keys=True))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))
