#!/usr/bin/env python3
"""Follow NeoForge ore additions to their placements and configured features for native ports."""

import argparse
import fnmatch
import json
import re
import sys
import zipfile
from pathlib import Path

from port_crafting import item
from port_jar import Release, canonical, decode, local_data, safe_path, write_files

ROOT = "neoforge/biome_modifier/"
MAX_NATIVE_WORLDGEN_JSON = 8 << 20
BIOMES = {"#minecraft:is_overworld", "#minecraft:is_nether", "#minecraft:is_end"}
# Pinned native generation_step accepts these steps in addition to underground_ores.
NON_ORE_STEPS = ("raw_generation", "lakes", "local_modifications", "underground_structures",
                 "surface_structures", "strongholds", "underground_decoration", "fluid_springs",
                 "vegetal_decoration", "top_layer_modification")


def fields(value, *names):
    if not isinstance(value, dict) or value.keys() != set(names):
        raise ValueError(f"expected only {', '.join(names)}")


def block_state_parts(state, *, allow_properties=True):
    """Decode exact legacy or 26.3 authored state forms without rewriting them."""
    if isinstance(state, str):
        return item(state), {}
    if isinstance(state, dict):
        for name_key, props_key in (("Name", "Properties"), ("id", "properties")):
            if name_key not in state:
                continue
            allowed = {name_key, props_key} if allow_properties else {name_key}
            if state.keys() - allowed:
                break
            name = item(state[name_key])
            props = state.get(props_key, {})
            if not isinstance(props, dict) or not all(
                    isinstance(x, str) and re.fullmatch("[a-z0-9_]+", x)
                    for pair in props.items() for x in pair):
                raise ValueError(f"invalid state properties on {name}")
            return name, props
    raise ValueError("expected one unambiguous block state")


def path_for(namespace, registry, key):
    ns, path = item(key).split(":")
    if ns != namespace:
        raise ValueError(f"external {registry} reference {key}")
    return canonical(f"{ns}/worldgen/{registry}/{path}.json")


def read(release, path):
    if path in release.issues:
        raise ValueError(release.issues[path])
    if path not in release.data:
        raise ValueError(f"missing {path}")
    return release.data[path][0]


def state_ids(feature, namespace, release):
    fields(feature, "type", "config")
    if feature["type"] not in ("minecraft:ore", "minecraft:scattered_ore"):
        raise ValueError("requires a custom configured feature")
    config = feature["config"]
    fields(config, "size", "discard_chance_on_air_exposure", "targets")
    chance = config["discard_chance_on_air_exposure"]
    if (type(config["size"]) is not int or not 1 <= config["size"] <= 64
            or type(chance) not in (float, int) or not 0 <= chance <= 1):
        raise ValueError("invalid ore size or exposure probability")
    targets = config["targets"]
    if not isinstance(targets, list) or not 1 <= len(targets) <= 64:
        raise ValueError("expected one to 64 ore targets")
    for row in targets:
        fields(row, "target", "state")
        test = row["target"]
        kind = test.get("predicate_type") if isinstance(test, dict) else None
        if kind not in ("minecraft:block_match", "minecraft:tag_match", "minecraft:random_block_match"):
            raise ValueError("unsupported ore target")
        key = "tag" if kind == "minecraft:tag_match" else "block"
        if kind == "minecraft:random_block_match":
            fields(test, "predicate_type", key, "probability")
            probability = test["probability"]
            # Native reads f32. Every literal in this finite interval remains
            # finite and in range on conversion, including native rounding.
            if type(probability) not in (int, float) or not 0 <= probability <= 1:
                raise ValueError("invalid ore target probability")
        else:
            fields(test, "predicate_type", key)
        if not item(test[key]).startswith("minecraft:"):
            raise ValueError("review non-vanilla ore substrate")
        # Ores remain default-state-only; admit the equivalent 26.3 names
        # without accepting any unreviewed property-bearing output.
        block, _ = block_state_parts(row["state"], allow_properties=False)
        owner, path = block.split(":")
        if owner != namespace or ("assets", f"assets/{owner}/blockstates/{path}.json") not in release.hashes:
            raise ValueError(f"review ore output {block} without local block states")
        yield block


def absolute_height(anchor):
    fields(anchor, "absolute")
    y = anchor["absolute"]
    # YOffset::Absolute is an i16. Save the height verbatim, including negative Y.
    if type(y) is not int or not -(2**15) <= y < 2**15:
        raise ValueError("invalid absolute height")
    return y


def height_report(interval):
    if not isinstance(interval, dict):
        raise ValueError("review ore height distribution")
    kind = interval.get("type")
    if "type" not in interval or kind == "minecraft:constant":
        # Native height_range accepts both a bare vertical anchor and an
        # explicit constant provider. Neither draws a random height.
        if "type" not in interval:
            y = absolute_height(interval)
        else:
            fields(interval, "type", "value")
            y = absolute_height(interval["value"])
        return {"heights": [y, y]}
    if kind not in ("minecraft:uniform", "minecraft:trapezoid"):
        raise ValueError("review ore height distribution")
    if kind == "minecraft:trapezoid" and "plateau" in interval:
        fields(interval, "type", "min_inclusive", "max_inclusive", "plateau")
        plateau = interval["plateau"]
        # Native height_range parses an optional i32 plateau. For nonnegative
        # values the sampler either draws uniformly or splits the bounded width.
        if type(plateau) is not int or not 0 <= plateau <= 2**31 - 1:
            raise ValueError("invalid ore trapezoid plateau")
    else:
        fields(interval, "type", "min_inclusive", "max_inclusive")
    anchors = [interval[key] for key in ("min_inclusive", "max_inclusive")]
    relative = isinstance(anchors[0], dict) and "above_bottom" in anchors[0]
    if relative:
        bounds = []
        for anchor in anchors:
            fields(anchor, "above_bottom")
            offset = anchor["above_bottom"]
            # Native adds the signed generation minimum Y (i8) to this offset.
            # Keep margin below i16 limits for the admitted ore size and the
            # native ore feature's later narrowing of candidate Y to i16.
            if type(offset) is not int or not -32000 <= offset <= 32000:
                raise ValueError("invalid above-bottom height offset")
            bounds.append(offset)
    else:
        bounds = [absolute_height(anchor) for anchor in anchors]
    if bounds[0] > bounds[1]:
        raise ValueError("inverted ore height range")
    # Same-kind endpoints are ordered independently of the dimension bottom.
    # Preserve the original provider and optional plateau in staged JSON.
    if relative:
        return {"height_anchor": "above_bottom", "height_offsets": bounds}
    return {"heights": bounds}


def placement(value, filters):
    fields(value, "feature", "placement")
    steps = value["placement"]
    if not isinstance(steps, list) or len(steps) != 4 or not all(isinstance(s, dict) for s in steps):
        raise ValueError("review ore placement sequence")
    count, square, height, last = steps
    if count.get("type") not in ("minecraft:count", "minecraft:rarity_filter"):
        raise ValueError("review ore placement frequency")
    key = "count" if count["type"] == "minecraft:count" else "chance"
    fields(count, "type", key)
    # Native count accepts an IntProvider bounded at 4096. Keep only literal
    # positive constants and ordered uniform ranges; rarity is still a scalar.
    frequency = count[key]
    maximum = 4096 if key == "count" else 2**31 - 1
    bounds = [frequency]
    if key == "count" and isinstance(frequency, dict):
        kind = frequency.get("type")
        if kind == "minecraft:constant":
            fields(frequency, "type", "value")
            bounds = [frequency["value"]]
        elif kind == "minecraft:uniform":
            fields(frequency, "type", "min_inclusive", "max_inclusive")
            bounds = [frequency["min_inclusive"], frequency["max_inclusive"]]
        else:
            raise ValueError("review ore count provider")
    if (any(type(n) is not int or not 1 <= n <= maximum for n in bounds)
            or bounds[0] > bounds[-1]):
        raise ValueError("invalid ore frequency")
    if square != {"type": "minecraft:in_square"}:
        raise ValueError("review ore spread")
    fields(height, "type", "height")
    if height["type"] != "minecraft:height_range":
        raise ValueError("review ore height distribution")
    report = height_report(height["height"])
    fields(last, "type")
    if last["type"] != "minecraft:biome" and item(last["type"]) not in filters:
        raise ValueError(f"review placement filter {last['type']}")
    return report


def roots(release):
    for path, (value, _) in sorted(release.data.items()):
        if not path.partition("/")[2].startswith(ROOT):
            continue
        # A broken modifier must not silently disappear from a wildcard selection.
        if (path in release.issues or not isinstance(value, dict) or "type" not in value
                or value["type"] == "neoforge:add_features" and value.get("step") in (None, "underground_ores")):
            yield path


def configured_path(release, namespace, key):
    old, target = (path_for(namespace, folder, key) for folder in ("configured_feature", "feature"))
    if old in release.data and target in release.data:
        raise ValueError(f"conflicting feature aliases for {key}")
    return (old if old in release.data else target), target


def resolve(release, root, filters=()):
    namespace = root.split("/")[0]
    modifier = read(release, root)
    fields(modifier, "type", "biomes", "features", "step")
    if (modifier["type"] != "neoforge:add_features" or modifier["step"] != "underground_ores"
            or not isinstance(modifier["biomes"], str) or modifier["biomes"] not in BIOMES):
        raise ValueError("review biome selector or generation step")
    placed = path_for(namespace, "placed_feature", modifier["features"])
    placement_data = read(release, placed)
    height = placement(placement_data, filters)
    key = placement_data["feature"]
    source, target = configured_path(release, namespace, key)
    blocks = list(dict.fromkeys(state_ids(read(release, source), namespace, release)))
    return dict(root=root, biomes=modifier["biomes"], **height, blocks=blocks,
                paths={root: root, placed: placed, target: source})


def inspect(release, filters=()):
    for root in roots(release):
        try:
            yield resolve(release, root, filters)
        except ValueError as exc:
            yield dict(root=root, review=str(exc))


def dependency_path(namespace, registry, reference):
    # Native local holder lookups interpret bare IDs in the minecraft
    # namespace. Recognize that spelling only for dependency ownership; the
    # regular path_for still enforces item grammar and the namespace fence.
    if isinstance(reference, str) and ":" not in reference:
        reference = "minecraft:" + reference
    return path_for(namespace, registry, reference)


def declared_dependencies(release, root):
    """Protect explicit local references even when the ore chain needs review."""
    paths = set()
    namespace = root.split("/")[0]
    try:
        modifier = read(release, root)
    except ValueError:
        return paths
    if not isinstance(modifier, dict):
        return paths
    features = modifier.get("features")
    # Native AddFeatures accepts a literal or a HolderSet list. List roots
    # still need review in resolve(), but each explicit local member can
    # independently establish ownership of shared placed/configured data.
    for reference in features if isinstance(features, list) else [features]:
        try:
            if isinstance(reference, str) and ":" in reference:
                owner = item(reference).split(":")[0]
                if owner != namespace:
                    # Native qualified holder IDs address a global placed
                    # registry. Protect the direct declaration only; do
                    # not read or traverse the foreign placed record.
                    if (modifier.get("type") == "neoforge:add_features"
                            and modifier.get("step") in ("underground_ores", *NON_ORE_STEPS)):
                        paths.add(path_for(owner, "placed_feature", reference))
                    continue
            placed = dependency_path(namespace, "placed_feature", reference)
            paths.add(placed)
            placement_data = read(release, placed)
            if isinstance(placement_data, dict):
                configured = placement_data.get("feature")
                if isinstance(configured, str) and ":" in configured:
                    owner = item(configured).split(":")[0]
                    if owner != namespace:
                        # This placed record is already within the modifier's
                        # namespace. Its explicit qualified configured holder
                        # names a global leaf; protect the path without
                        # reading or traversing that foreign configured data.
                        if (modifier.get("type") == "neoforge:add_features"
                                and modifier.get("step") in ("underground_ores", *NON_ORE_STEPS)):
                            paths.add(path_for(owner, "feature", configured))
                        continue
                paths.add(dependency_path(namespace, "feature", configured))
        except ValueError:
            # Preserve any proven edge and continue with other literal
            # members. Do not infer damaged, custom or inline refs, or
            # traverse foreign placed/configured chains.
            continue
    return paths


def non_ore_dependencies(release):
    """Collect explicit local ownership outside ore admission; do not stage these roots."""
    paths = set()
    for root, (value, _) in release.data.items():
        if (root.partition("/")[2].startswith(ROOT) and root not in release.issues
                and isinstance(value, dict) and value.get("type") == "neoforge:add_features"
                and value.get("step") in NON_ORE_STEPS):
            paths.update(declared_dependencies(release, root))
    return paths


def local_only_records(local, after, before, prefix):
    """Read effective top-level fields of local records absent from both releases."""
    class ObjectPairs(list):
        pass

    for root, local_path in sorted(local.items()):
        if (not root.partition("/")[2].startswith(prefix)
                or root in after.data or root in after.issues
                or before is not None and (root in before.data or root in before.issues)):
            continue
        path = safe_path(local_path)
        with path.open("rb") as handle:
            raw = handle.read(MAX_NATIVE_WORLDGEN_JSON + 1)
        if len(raw) > MAX_NATIVE_WORLDGEN_JSON:
            continue
        try:
            value, _ = decode(raw, root, ObjectPairs)
        except ValueError:
            continue
        if not isinstance(value, ObjectPairs):
            continue
        # Native reads a JSON value, using the final value of duplicate
        # object keys. Only these effective literal holder fields matter.
        yield root, dict(value)


def local_override_records(local, after, before, prefix, selected_paths):
    """Read genuinely edited, source-owned local records outside selected paths."""
    for root, local_path in sorted(local.items()):
        if root in selected_paths or not root.partition("/")[2].startswith(prefix):
            continue
        known = set()
        for release in (after, before):
            if release is None:
                continue
            if root in release.issues:
                known.clear()
                break
            if root in release.data:
                digest = release.hashes.get(("data", root))
                if digest is None:
                    known.clear()
                    break
                known.add(digest)
        if not known:
            continue
        path = safe_path(local_path)
        with path.open("rb") as handle:
            raw = handle.read(MAX_NATIVE_WORLDGEN_JSON + 1)
        if len(raw) > MAX_NATIVE_WORLDGEN_JSON:
            continue
        try:
            # Native JSON values use final object-key values. Hash the
            # effective record as for valid source JSON, not its formatting.
            record, digest = decode(raw, root, dict)
        except ValueError:
            continue
        if isinstance(record, dict) and digest not in known:
            yield root, record


def direct_placed_owners(records):
    """Recognize explicit qualified direct holders without traversal."""
    def holders(value):
        if isinstance(value, str):
            return [value]
        if type(value) is list and all(isinstance(item_id, str) for item_id in value):
            return value
        return []

    owners = {}
    for root, modifier in records:
        if (modifier.get("type") != "neoforge:add_features"
                or modifier.get("step") not in ("underground_ores", *NON_ORE_STEPS)
                or not holders(modifier.get("biomes"))):
            continue
        for reference in holders(modifier.get("features")):
            if ":" not in reference:
                continue
            try:
                owner = item(reference).split(":")[0]
                placed = path_for(owner, "placed_feature", reference)
            except ValueError:
                continue
            owners.setdefault(placed, root)
    return owners


def local_only_placed_owners(local, after, before):
    return direct_placed_owners(local_only_records(local, after, before, ROOT))


def direct_configured_owners(records):
    """Recognize explicit qualified configured holders without traversal."""
    owners = {}
    for root, record in records:
        reference = record.get("feature")
        if (type(record.get("placement")) is not list
                or not isinstance(reference, str) or ":" not in reference):
            continue
        try:
            owner = item(reference).split(":")[0]
            configured = path_for(owner, "feature", reference)
        except ValueError:
            continue
        owners.setdefault(configured, root)
    return owners


def local_only_configured_owners(local, after, before):
    return direct_configured_owners(local_only_records(local, after, before, "worldgen/placed_feature/"))


def compare(after, before, port, patterns=(), filters=()):
    # Compare the entire three-file chain even when only the leaf changed.
    # Retired members can still affect existing worlds and need a decision.
    graphs = {g["root"]: g for g in inspect(after, filters)}
    old = {g["root"]: g for g in inspect(before, filters)} if before else {}
    for root in old.keys() - graphs.keys():
        graphs[root] = dict(root=root, review="review retired ore addition")
    for pattern in patterns:
        if not any(fnmatch.fnmatchcase(root, pattern) for root in graphs):
            raise ValueError(f"no ore addition matched {pattern!r}")
    selected = [graphs[root] for root in sorted(graphs)
                if not patterns or any(fnmatch.fnmatchcase(root, p) for p in patterns)]
    pending = {}
    if not selected:
        return selected, pending
    local = local_data(port)
    selected_paths = {row["root"] for row in selected}
    selected_paths.update(target for row in selected for target in row.get("paths", {}))
    omitted = graphs.keys() - {row["root"] for row in selected}
    shared = {target for root in omitted for target in graphs[root].get("paths", {})}
    # An omitted root can still own a staged dependency after its current
    # chain fails admission or is retired. Changing a shared dependency
    # would bypass that root's review. Check explicit edges in both releases.
    for root in omitted:
        shared.update(declared_dependencies(after, root))
        if before:
            shared.update(declared_dependencies(before, root))
    # Other recognized native generation steps can reference the same placed
    # or configured feature. They are not ore selection/report candidates;
    # keep their current and retired explicit dependencies outside writes.
    non_ore_shared = non_ore_dependencies(after)
    if before:
        non_ore_shared.update(non_ore_dependencies(before))
    local_owners = None
    configured_owners = None
    override_placed_owners = None
    override_configured_owners = None
    for row in selected:
        if "review" in row:
            continue
        previous = old.get(row["root"])
        if previous and ("review" in previous or previous["paths"].keys() != row["paths"].keys()
                         or set(previous["blocks"]) != set(row["blocks"])):
            row["review"] = "review changed ore references or outputs"
            continue
        status = row["status"] = {}
        for target, source in row["paths"].items():
            path = safe_path(local.get(target, port / "resources/data" / target))
            value = after.data[source][0]
            digest = after.hashes["data", source]
            prior = before.hashes["data", previous["paths"][target]] if previous else None
            try:
                current = decode(path.read_bytes(), target)[1] if path.exists() else None
            except ValueError as exc:
                status[target] = "invalid"
                row["review"] = str(exc)
                continue
            if current == digest:
                status[target] = "match"
            elif target in shared or target in non_ore_shared:
                status[target] = "shared"
                row["review"] = (f"review non-ore additions using {target}" if target in non_ore_shared
                                 else f"select all ore additions using {target}")
            elif current != prior:
                status[target] = "local edit" if current else "local omission"
                row["review"] = f"review {target} before replacing this feature"
            else:
                if target.partition("/")[2].startswith("worldgen/placed_feature/"):
                    if local_owners is None:
                        local_owners = local_only_placed_owners(local, after, before)
                    if target in local_owners:
                        status[target] = "shared"
                        row["review"] = f"review local biome modifier {local_owners[target]} using {target}"
                        continue
                    if override_placed_owners is None:
                        override_placed_owners = direct_placed_owners(
                            local_override_records(local, after, before, ROOT, selected_paths))
                    if target in override_placed_owners:
                        status[target] = "shared"
                        row["review"] = f"review locally edited biome modifier {override_placed_owners[target]} using {target}"
                        continue
                elif target.partition("/")[2].startswith("worldgen/feature/"):
                    if configured_owners is None:
                        configured_owners = local_only_configured_owners(local, after, before)
                    if target in configured_owners:
                        status[target] = "shared"
                        row["review"] = f"review local placed feature {configured_owners[target]} using {target}"
                        continue
                    if override_configured_owners is None:
                        override_configured_owners = direct_configured_owners(
                            local_override_records(local, after, before, "worldgen/placed_feature/", selected_paths))
                    if target in override_configured_owners:
                        status[target] = "shared"
                        row["review"] = f"review locally edited placed feature {override_configured_owners[target]} using {target}"
                        continue
                content = (json.dumps(value, indent=2, ensure_ascii=False) + "\n").encode()
                if len(content) > MAX_NATIVE_WORLDGEN_JSON:
                    status[target] = "oversized"
                    row["review"] = f"review {target}: generated worldgen JSON exceeds native size limit"
                    continue
                status[target] = "update" if current else "add"
                pending[path] = content
    return selected, pending


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--against", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    parser.add_argument("--select", action="append", default=[], help="glob matching a biome modifier below data/")
    parser.add_argument("--placement-filter", action="append", default=[], help="reviewed native filter ID")
    parser.add_argument("--json", action="store_true")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--write", action="store_true")
    action.add_argument("--check", action="store_true")
    args = parser.parse_args(argv)
    if args.write and not args.select:
        parser.error("choose ore additions with --select before writing")
    if not (args.port / "Cargo.toml").is_file():
        parser.error("expected an existing native port")
    try:
        after = Release(args.jar, normalize=False)
        before = Release(args.against, normalize=False) if args.against else None
        filters = {item(key) for key in args.placement_filter}
        selected, pending = compare(after, before, args.port, args.select, filters)
        blocked = not selected or any("review" in row for row in selected)
        if args.json:
            print(json.dumps(dict(sha256=after.sha256, against=before.sha256 if before else None,
                                  ores=selected, pending=len(pending)), indent=2))
        else:
            for row in selected:
                print(row["root"], row.get("review") or ", ".join(row["blocks"]))
            print(f"{len(selected)} ore additions, {len(pending)} pending files. "
                  "Check native block IDs and fresh terrain.")
        if args.write and not blocked:
            write_files(pending)
        return int(blocked and (args.write or args.check) or args.check and bool(pending))
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
