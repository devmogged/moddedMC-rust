#!/usr/bin/env python3
"""Restore item tags collapsed to individual ingredients in existing shaped recipes."""

import argparse
import fnmatch
import json
import sys
import zipfile
from pathlib import Path

import port_recipe_shapes as shapes
from port_crafting import crafting_grid, item, simple_result
from port_jar import CONDITIONS, Release, canonical, decode, local_data, reason, safe_path, tag_member, write_files


def reference(value):
    if isinstance(value, dict) and value.keys() == {"item"}:
        return item(value["item"])
    if isinstance(value, dict) and value.keys() == {"tag"}:
        return "#" + item(value["tag"])
    if isinstance(value, str) and value.startswith("#"):
        return "#" + item(value[1:])
    return item(value)


def tag_path(tag):
    ns, key = item(tag).split(":")
    return canonical(f"{ns}/tags/item/{key}.json")


def members(tag, loader, local, additions, *, original=False, chain=(), seen=None, probe_optional=None,
            probe_required=None):
    """Resolve leaves and, for live probes, retain intrinsic required and optional occurrences."""
    if tag in chain or len(chain) >= 32:
        raise ValueError(f"recursive or deep item tag {tag}")
    if seen is None:
        seen = {}
    if (original, tag) in seen:
        return seen[original, tag]
    if len(seen) > 1024:
        raise ValueError("too many nested tags")
    path = tag_path(tag)
    if original:
        if path not in local:
            raise ValueError(f"no local definition for #{tag}")
        value = decode(safe_path(local[path]).read_bytes(), path)[0]
    else:
        if path not in loader.data or path in loader.issues:
            raise ValueError(f"missing or ambiguous loader tag #{tag}")
        value, raw = loader.data[path]
        if path not in local:
            additions[path] = raw
    if problem := reason(path, value, set()):
        raise ValueError(f"{tag}: {problem}")
    leaves, children = set(), set()
    for entry in value["values"]:
        name, required = tag_member(entry)
        if not required and probe_optional is None:
            raise ValueError(f"optional member in #{tag}")
        if name.startswith("#") and (probe_optional is None or tag_path(name[1:]) in loader.data):
            children.add(name[1:])
            continue
        # For a group supplied by the engine or a dependency the live probe
        # selects a registered example. Local groups expand recursively.
        leaves.add(name)
        if not required:
            probe_optional.add(name)
        elif probe_required is not None:
            probe_required.add(name)
    for child in sorted(children):
        leaves.update(members(child, loader, local, additions, original=original, chain=(*chain, tag),
                              seen=seen, probe_optional=probe_optional, probe_required=probe_required))
        if len(leaves) > 100_000:
            raise ValueError(f"too many members in #{tag}")
    if not leaves:
        raise ValueError(f"empty tag #{tag}")
    if not original and path in local:
        existing = members(tag, loader, local, additions, original=True, seen=seen)
        if not leaves <= existing:
            raise ValueError(f"local #{tag} omits loader members")
    seen[original, tag] = leaves
    return leaves


def symbols(source, current):
    """Match equivalent grids even when the pattern uses different letters."""
    if current.get("type") != "minecraft:crafting_shaped" or crafting_grid(source).keys() != crafting_grid(current).keys():
        raise ValueError("different recipe type or pattern")
    mapping = {}
    for row, line in enumerate(source["pattern"]):
        for col, letter in enumerate(line):
            if letter == " ":
                continue
            local = current["pattern"][row][col]
            if mapping.setdefault(letter, local) != local:
                raise ValueError("different ingredient grouping")
    if len(set(mapping.values())) != len(mapping):
        raise ValueError("different ingredient grouping")
    return mapping


def restore(source, current, loader, local):
    """Change only ingredient values. Refuse a different grid, output or custom predicate."""
    mapping = symbols(source, current)
    if simple_result(source) != simple_result(current):
        raise ValueError("different output")
    keys = current["key"].copy()
    replacements, additions = [], {}
    for letter, value in source["key"].items():
        symbol = mapping[letter]
        target = reference(value)
        before = reference(keys[symbol])
        if target == before:
            continue
        if not target.startswith("#"):
            raise ValueError("different non-tag ingredient")
        after = members(target[1:], loader, local, additions)
        previous = (members(before[1:], loader, local, additions, original=True)
                    if before.startswith("#") else {before})
        if not previous <= after:
            raise ValueError(f"{target} excludes {min(previous - after)}")
        replacements.append(dict(symbol=symbol, old=before, new=target, alternatives=sorted(after - previous)))
        keys[symbol] = value
    return dict(current, key=keys), replacements, additions


def update_bytes(raw, current, changed):
    # Keep compact and generated layouts when the old ingredient strings are
    # unambiguous. Verify the entire document before accepting a text edit.
    for symbol, value in changed["key"].items():
        old = current["key"][symbol]
        if old != value and isinstance(old, str) and isinstance(value, str):
            raw = raw.replace(json.dumps(old).encode(), json.dumps(value).encode())
    try:
        if decode(raw, "updated recipe")[0] == changed:
            return raw
    except ValueError:
        # The same string can also be an object key outside the ingredients.
        pass
    return (json.dumps(changed, ensure_ascii=False, indent=2) + "\n").encode()


def plan(release, loader, port, patterns, *, alias=None):
    if alias is not None:
        old, sep, new = alias.partition("=")
        if not sep or old == new or any("/" in name for name in (old, new)):
            raise ValueError("expected release_namespace=port_namespace")
        for name in (old, new):
            canonical(f"{name}/recipe/x.json")
    local = local_data(port)
    files, recipes, review, tags = {}, [], [], set()
    selected = set()
    for pattern in patterns or ["*/recipe/*"]:
        matches = fnmatch.filter(release.data, pattern)
        if not matches:
            raise ValueError(f"no release path matched {pattern!r}")
        selected.update(matches)
    for path in sorted(selected):
        source = release.data[path][0]
        namespace, folder, tail = path.split("/", 2)
        if folder != "recipe" or not isinstance(source, dict):
            continue
        kind = source.get("type")
        if not isinstance(kind, str) or kind not in shapes.SHAPED | {"minecraft:crafting_shaped"}:
            continue
        target = path
        if alias is not None and namespace == old and path not in local:
            target = f"{new}/recipe/{tail}"
            if target in release.data:
                raise ValueError(f"alias collides with release recipe {target}")
        if target not in local:
            continue
        destination = safe_path(local[target])
        raw = destination.read_bytes()
        current = decode(raw, path)[0]
        if not isinstance(current, dict) or source.get("key") == current.get("key"):
            continue
        try:
            if path in release.issues:
                raise ValueError(release.issues[path])
            if kind in shapes.SHAPED:
                source = shapes.sample(source)
            changed, edits, additions = restore(source, current, loader, local)
        except ValueError as error:
            review.append(dict(path=path, reason=str(error)))
            continue
        if not edits:
            continue
        recipes.append(dict(path=path, target=target, serializer=kind, replacements=edits,
                            conditions=sorted(source.keys() & CONDITIONS)))
        files[destination] = update_bytes(raw, current, changed)
        for tag, data in additions.items():
            files[port / "resources/data" / tag] = data
            tags.add(tag)
    report = dict(sha256=release.sha256, loader_sha256=loader.sha256,
                  recipes=recipes, new_tags=sorted(tags), review=review)
    return report, files


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--loader", required=True, type=Path, help="loader JAR containing the base item tags")
    parser.add_argument("--port", required=True, type=Path)
    parser.add_argument("--select", action="append", default=[], help="canonical recipe path pattern")
    parser.add_argument("--namespace-alias", metavar="RELEASE=PORT",
                        help="find existing recipes stored under a different namespace")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--write", action="store_true", help="apply reviewed changes and new tag definitions")
    args = parser.parse_args(argv)
    try:
        if not (args.port / "Cargo.toml").is_file():
            raise ValueError("expected a port with Cargo.toml")
        report, files = plan(Release(args.jar), Release(args.loader), args.port, args.select,
                             alias=args.namespace_alias)
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            for row in report["recipes"]:
                print(row["path"], ", ".join(f"{e['old']} -> {e['new']}" for e in row["replacements"]))
            for row in report["review"]:
                print(row["path"], "review", row["reason"])
            print(f"{len(report['recipes'])} recipes, {len(report['new_tags'])} new tags, {len(report['review'])} for review")
        if report["review"]:
            return 1
        if args.write:
            write_files(files)
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    sys.exit(main())
