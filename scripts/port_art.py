"""Trace generated models to local asset dependencies without adding native mods."""

import zipfile
from collections import defaultdict
from contextlib import ExitStack
from pathlib import Path

from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, decode, identifier


def references(model):
    """Only concrete, non-vanilla references require an asset provider."""
    if not isinstance(model, dict) or not isinstance(model.get("textures", {}), dict):
        raise ValueError("invalid model definition")
    for folder, suffix, values in (("models", ".json", [model.get("parent")]),
                                   ("textures", ".png", model.get("textures", {}).values())):
        for value in values:
            if not isinstance(value, str) or value.startswith("#") or ":" not in value:
                continue
            ns, path = value.split(":", 1)
            if ns in {"minecraft", "moddedmc"}:
                continue
            if len(value) > 1024 or not all(identifier(part) for part in (ns, *path.split("/"))):
                raise ValueError(f"invalid model reference {value[:120]!r}")
            yield f"assets/{ns}/{folder}/{path}{suffix}"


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
