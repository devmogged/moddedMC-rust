#!/usr/bin/env python3
"""Generate native recipe switches from verified loader conditions."""

import argparse
import json
import re
import sys
import tomllib
import zipfile
from collections import defaultdict
from pathlib import Path

import port_board
import port_features
from port_conditions import MOD_ID, bind
from port_jar import (CONDITIONS, Release, canonical, changed_files, decode, local_data, reason,
                      safe_path, target_recipe, write_files)

OUTPUT = "src/release_conditions.rs"


def package_aliases(ports):
    """A Java mod id comes from the released module lock, never output-item namespaces."""
    result = {}
    for lock in sorted(ports.glob("*/module-lock.json")):
        cargo = tomllib.loads(safe_path(lock.parent / "Cargo.toml").read_text(encoding="utf-8"))
        package = cargo["package"]["name"]
        source, _ = decode(safe_path(lock).read_bytes(), lock)
        names = source.get("mods")
        if not MOD_ID.fullmatch(package) or not isinstance(names, list) or not names:
            raise ValueError(f"{lock}: expected native package and Java mod ids")
        for name in names:
            if not isinstance(name, str) or not MOD_ID.fullmatch(name) or result.setdefault(name, package) != package:
                raise ValueError(f"{lock}: invalid or conflicting Java package alias {name!r}")
    return result


def alias_module(ports):
    aliases = package_aliases(ports)
    if not aliases:
        raise ValueError("no native port module locks from which to resolve loader ids")
    lines = ["// Generated from native port module locks by scripts/port_filters.py.",
             "pub(super) fn native_package(id: &str) -> &str {", "    match id {"]
    lines.extend(f'        "{name}" => "{package}",' for name, package in sorted(aliases.items()) if name != package)
    return "\n".join([*lines, "        _ => id,", "    }", "}", ""]).encode()


def packaged_prerequisites(value, deferred):
    """Project only necessary package gates; never simplify a mixed disjunction or negation."""
    fields = value.keys() & CONDITIONS
    if not fields:
        return None
    # All source roots must agree; deferred author-controlled conditions are left to their
    # existing native owner. Only top-level conjuncts, never nested branches, can be deferred.
    known, skipped = {}, False
    for field in fields:
        rows = value[field]
        if not isinstance(rows, list) or not rows:
            raise ValueError("malformed package prerequisite list")
        selected = []
        for row in rows:
            if not isinstance(row, dict):
                raise ValueError("malformed prerequisite")
            kind = row.get("condition" if field == "fabric:load_conditions" else "type")
            if kind in deferred:
                skipped = True
            else:
                selected.append(row)
        known[field] = selected
    if not any(known.values()):
        return None
    if skipped and len(fields) != 1:
        raise ValueError("do not project different loader conditions when a leaf is deferred")
    return bind(port_features.condition(known, {}), {})


def prerequisite_paths(release, port, deferred):
    paths = {}
    for name, path in sorted(local_data(port).items()):
        if name.split("/")[1] != "recipe":
            continue
        raw = release.data.get(name, (None,))[0]
        if not isinstance(raw, dict) or not (raw.keys() & CONDITIONS):
            continue
        guard = packaged_prerequisites(raw, deferred)
        if guard is None:
            continue
        if name in release.issues or path != port / "resources/data" / name:
            raise ValueError(f"{name}: cannot bind this staged resource")
        native = decode(safe_path(path).read_bytes(), name)[0]
        if not isinstance(native, dict) or native.get("type") != raw.get("type"):
            raise ValueError(f"{name}: release and port recipe serializers differ")
        if not isinstance(raw.get("type"), str) or not raw["type"]:
            raise ValueError(f"{name}: invalid release and port recipe serializer")
        local_guard = packaged_prerequisites(native, deferred)
        if native.keys() & CONDITIONS:
            retained = {k: native[k] for k in native.keys() & CONDITIONS}
            source = {k: raw[k] for k in raw.keys() & CONDITIONS}
            if local_guard != guard or (deferred and retained != source):
                raise ValueError(f"{name}: staged release predicates differ, including deferred controls")
        if not native.keys() & CONDITIONS:
            # Existing migrated recipe data may place the release gate in Rust instead.
            # Do not let an unrelated same-path JSON silently inherit such a switch.
            if not isinstance(raw.get("result"), dict) or not isinstance(native.get("result"), dict):
                raise ValueError(f"{name}: cannot identify the staged recipe result")
            original, current = raw["result"], native["result"]
            output = original.get("id", original.get("item"))
            if not isinstance(output, str) or not output or output != current.get("id", current.get("item")):
                raise ValueError(f"{name}: migrated recipe result differs from release")
            # For vanilla crafting, equal output IDs alone do not identify
            # the same migrated quantity. Keep the reviewed integer domain.
            if raw.get("type") in ("minecraft:crafting_shaped", "crafting_shaped",
                                   "minecraft:crafting_shapeless", "crafting_shapeless"):
                counts = (original.get("count", 1), current.get("count", 1))
                if any(type(count) is not int or not 1 <= count <= 99 for count in counts):
                    raise ValueError(f"{name}: invalid migrated crafting result count")
                if counts[0] != counts[1]:
                    raise ValueError(f"{name}: migrated crafting result count differs from release")
            # Each shapeless ingredient represents one occupied crafting slot.
            # Preserve reviewed migrations of the ingredient representations themselves.
            if raw["type"] in ("minecraft:crafting_shapeless", "crafting_shapeless"):
                inputs = (raw.get("ingredients"), native.get("ingredients"))
                if any(not isinstance(values, list) or not 1 <= len(values) <= 9 for values in inputs):
                    raise ValueError(f"{name}: invalid migrated shapeless ingredient slots")
                if len(inputs[0]) != len(inputs[1]):
                    raise ValueError(f"{name}: migrated shapeless ingredient slot count differs from release")
            elif raw["type"] in ("minecraft:crafting_shaped", "crafting_shaped"):
                patterns = (raw.get("pattern"), native.get("pattern"))
                if any(not isinstance(pattern, list) or not 1 <= len(pattern) <= 3
                       or not all(isinstance(row, str) and 1 <= len(row) <= 3 for row in pattern)
                       or len({len(row) for row in pattern}) != 1 for pattern in patterns):
                    raise ValueError(f"{name}: invalid migrated shaped ingredient slots")
                occupied = tuple(sum(symbol != " " for row in pattern for symbol in row)
                                 for pattern in patterns)
                if not all(occupied):
                    raise ValueError(f"{name}: invalid migrated shaped ingredient slots")
                if occupied[0] != occupied[1]:
                    raise ValueError(f"{name}: migrated shaped ingredient slot count differs from release")
                # The pinned native dynamic matcher measures its first shrunk
                # row in UTF-8 bytes, but grid width and occupied slots are
                # counts of cells. Shrinking can remove only ASCII spaces;
                # every non-ASCII symbol in the first occupied row survives.
                first_native = next(row for row in patterns[1] if any(symbol != " " for symbol in row))
                if not first_native.isascii():
                    raise ValueError(f"{name}: migrated native shaped first row has multibyte symbols")
                # Native parsing takes the first character of each key,
                # and every occupied symbol must resolve in that parsed map.
                # Keep source/native renaming, existing nonempty key spellings
                # and unused extras; do not claim ingredient value equivalence.
                native_keys = native.get("key")
                if not isinstance(native_keys, dict) or any(not key for key in native_keys):
                    raise ValueError(f"{name}: invalid migrated native shaped key map")
                defined = {key[0] for key in native_keys}
                used = set("".join(patterns[1])) - {" "}
                if not used <= defined:
                    raise ValueError(f"{name}: migrated native shaped symbol is missing its key")
        paths[name] = guard
    return paths


def previous_prerequisites(release, path, deferred):
    # The Java archive knows its original guard, not which subset of recipes had been staged.
    # Extract only candidate ids, then re-render and compare the ENTIRE old Rust module
    # in changed_files before a write; no edited gate or unrelated code is trusted.
    prior = {}
    text = safe_path(path).read_text(encoding="utf-8")
    for ns, resource in re.findall(r'"([a-z0-9_.-]+):(recipe/[a-z0-9_./-]+\.json)"', text):
        name = f"{ns}/{resource}"
        source = release.data.get(name, (None,))[0]
        if canonical(name) != name or name in release.issues or not isinstance(source, dict):
            raise ValueError(f"{name}: previous release cannot reproduce the old recipe switch")
        guard = packaged_prerequisites(source, deferred)
        if not guard:
            raise ValueError(f"{name}: previous recipe has no package prerequisite")
        prior[name] = guard
    return module(prior, shared_presence=True)



def expression(node):
    op, *children = node
    if op == "config":
        return f"crate::{children[0]}::enabled()"
    if op == "mod":
        return f'present("{children[0]}")?'
    if op == "not":
        return "!" + expression(children[0])
    return "(" + (" && " if op == "and" else " || ").join(map(expression, children)) + ")"


def module(predicates, *, shared_presence=False):
    groups = defaultdict(list)
    for path, condition in sorted(predicates.items()):
        if canonical(path) != path or path.split("/")[1] != "recipe" or not path.endswith(".json"):
            raise ValueError(f"expected canonical recipe path {path}")
        groups[condition].append(path.replace("/", ":", 1))

    lines = ['''//! Generated by scripts/port_filters.py from release recipe conditions.

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, resources};

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let resources = resources::require()?;
    resources.require_pack_resource_filter()?;
    resources.require_packaged_mod_presence()
}

#[rustfmt::skip]
pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {''']
    if not groups:
        raise ValueError("no packaged recipe conditions, review retirement of any previous module")
    lines.append("    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;")
    if shared_presence and any(node[0] != "config" for node in groups):
        lines.append("    let present = |id: &str| moddedmc_recipe_conditions::packaged_present(resources, id).ok_or(RegistrationError::InvalidDefinition);")
    elif any(node[0] != "config" for node in groups):
        lines.append('''    let present = |id: &str| {
        if id == "minecraft" {
            return Ok(true);
        }
        resources.packaged_mod_present(id).ok_or(RegistrationError::InvalidDefinition)
    };''')
    for node, paths in sorted(groups.items()):
        disabled = expression(node[1]) if node[0] == "not" else "!" + expression(node)
        if disabled.startswith("("):
            disabled = disabled[1:-1]
        lines.append(f"    if {disabled} {{")
        if len(paths) == 1:
            lines.append(f'        resources.disable_pack_resource(registry, "{paths[0]}")?;')
        else:
            lines.append("        for path in [")
            lines.extend(f'            "{p}",' for p in paths)
            lines.extend(["        ] {", "            resources.disable_pack_resource(registry, path)?;", "        }"])
        lines.append("    }")
    return "\n".join([*lines, "    Ok(())", "}", ""]).encode()


def staged(release, port, *, baseline=False, include=(), peers=None):
    """Check local predicates, allowing unrelated ingredient and serializer migrations."""
    selected, missing = {}, []
    features = port_features.bindings(release, port, peers)
    files = local_data(port)
    for name in include:
        if canonical(name) != name or name.split("/")[1] != "recipe" or name not in release.data:
            raise ValueError(f"expected a canonical release recipe path: {name}")
        files.setdefault(name, port / "resources/data" / name)
    for name in sorted(release.data.keys() | files.keys()):
        if name.split("/")[1] != "recipe":
            continue
        value = release.data.get(name, (None,))[0]
        gated = isinstance(value, dict) and bool(value.keys() & CONDITIONS)
        if name in include and not gated:
            raise ValueError(f"{name}: expected a conditional recipe")
        if name not in files:
            if gated:
                missing.append(name)
            continue
        if name in release.issues:
            raise ValueError(f"{name}: {release.issues[name]}")
        try:
            node = port_features.condition(value, features) if gated else None
            if not baseline and name not in include:
                local = decode(safe_path(files[name]).read_bytes(), name)[0]
                if not isinstance(local, dict):
                    raise ValueError("invalid local recipe")
                actual = port_features.condition(local, features)
                if actual != node:
                    raise ValueError("staged conditions differ from release")
            if node:
                if files[name] != port / "resources/data" / name:
                    raise ValueError("use the canonical resource folder for filtering")
                selected[name] = node if node[0] == "config" else bind(node, {})
        except ValueError as error:
            raise ValueError(f"{name}: {error}") from error
    return selected, missing


def recipes(release, port, names, recipe_types):
    """Translate reviewed recipes and keep the loader evidence alongside their native switch."""
    files = {}
    for name in sorted(names):
        value = release.data[name][0]
        target = target_recipe({k: v for k, v in value.items() if k not in CONDITIONS}, release.basin_bucket,
                               inline_bucket=release.inline_bucket)
        if error := reason(name, target, recipe_types):
            raise ValueError(f"{name}: {error}")
        if target["type"] == port_board.TYPE and "neoforge:conditions" in value:
            raise ValueError(f"{name}: the native board skips NeoForge conditions")
        data = {k: v for k, v in value.items() if k in CONDITIONS}
        data.update(target)
        files[port / "resources/data" / name] = (json.dumps(data, ensure_ascii=False, indent=2) + "\n").encode()
    return files


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, nargs="?")
    parser.add_argument("--port", type=Path)
    parser.add_argument("--aliases", type=Path, metavar="MODS", help="regenerate the shared Java-to-native package resolver from port module locks")
    parser.add_argument("--against", type=Path)
    parser.add_argument("--package-prerequisites", action="store_true",
                        help="generate necessary package guards for staged recipe resources; do not replace owner config gates")
    parser.add_argument("--defer", action="append", default=[], metavar="CONDITION",
                        help="leave this named top-level conjunct to its native owner (prerequisite mode only)")
    parser.add_argument("--include", action="append", default=[], metavar="PATH",
                        help="stage this exact conditional recipe with its native switch (repeatable)")
    parser.add_argument("--recipe-type", action="append", default=[], help="allow a reviewed serializer for --include")
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000),
                        help="reviewed units per bucket for separate fluid inputs and inline Fabric fluids")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.aliases is not None:
            if args.jar is not None or args.port or args.include or args.recipe_type or args.basin_bucket or args.package_prerequisites or args.defer:
                raise ValueError("--aliases is a standalone workspace generation mode")
            dest = args.aliases.parent / "shared/recipe-conditions/src/release_aliases.rs"
            # Accept an update only against the exact aliases of a previous verified MODS
            # directory. A hand-edited resolver must never be silently replaced.
            previous = {dest: alias_module(args.against)} if args.against else {}
            changed = changed_files({dest: alias_module(args.aliases)}, previous, args.write)
            if args.write:
                write_files(changed)
            print(f"{dest}: {'updated' if args.write and changed else 'differs' if changed else 'current'}")
            return int(args.check and bool(changed))
        if args.jar is None or args.port is None:
            raise ValueError("a release JAR and --port are required")
        path = args.port / OUTPUT
        release = Release(args.jar, normalize=False, basin_bucket=args.basin_bucket)
        include, types = set(args.include), set(args.recipe_type)
        if args.package_prerequisites:
            if args.include or args.recipe_type or args.basin_bucket:
                raise ValueError("--package-prerequisites only handles recipes already staged in a port")
            if any(not re.fullmatch(r"[a-z][a-z0-9_]*:[a-z][a-z0-9_]*", k)
                   or k.split(":")[0] in {"minecraft", "fabric", "forge", "neoforge"}
                   or k == "createaddition:has_fluid_tag" for k in args.defer):
                raise ValueError("only named mod-specific conditions may be deferred, never loader or tag predicates")
            selected, missing = prerequisite_paths(release, args.port, set(args.defer)), []
        else:
            if args.defer:
                raise ValueError("--defer requires --package-prerequisites")
            selected, missing = staged(release, args.port, include=include)
        files = {path: module(selected, shared_presence=args.package_prerequisites)}
        files.update(recipes(release, args.port, include, types))
        # An existing exact module from the older renderer can migrate without disabling
        # changed_files' protection against overwriting handwritten or locally edited Rust.
        previous = {path: module(selected)} if args.package_prerequisites and path.exists() else {}
        if args.against:
            before = Release(args.against, normalize=False, basin_bucket=args.basin_bucket)
            if args.package_prerequisites:
                if path.exists():
                    previous[path] = previous_prerequisites(before, path, set(args.defer))
            else:
                old, _ = staged(before, args.port, baseline=True)
                if old:
                    previous[path] = module(old)
                    previous.update(recipes(before, args.port, include & old.keys(), types))
        changes = changed_files(files, previous, args.write)
        if args.write:
            write_files(changes)
        state = "updated" if args.write and changes else "differs" if changes else "current"
        print(f"{path} {state}, {len(selected)} gated recipes, {len(missing)} absent from port")
        return int(args.check and bool(changes))
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
