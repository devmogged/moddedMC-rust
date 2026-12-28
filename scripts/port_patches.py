#!/usr/bin/env python3
"""Translate reviewed simple-block patches and attach them to existing native biomes."""

import argparse
import json
import sys
import zipfile
from pathlib import Path

from port_crafting import item
from port_jar import Release, decode, local_data, safe_path, write_files
from port_ores import block_state_parts, configured_path, dependency_path, fields, path_for, read

RULES = "patch-rules.json"
KINDS = ("minecraft:random_patch", "minecraft:flower", "minecraft:no_bonemeal_flower")
AIR = {"minecraft:air", "minecraft:cave_air", "minecraft:void_air"}
# The pinned native worldgen JSON reader refuses sources above 8 MiB.
MAX_NATIVE_WORLDGEN_JSON = 8 << 20


def integer(n, low, high):
    if type(n) is not int or not low <= n <= high:
        raise ValueError(f"expected an integer in {low}..{high}")
    return n


def placement(steps):
    """Keep modifier order and unwrap the old uniform provider codec."""
    if not isinstance(steps, list) or not all(isinstance(s, dict) for s in steps):
        raise ValueError("review patch placement")
    kinds = [s.get("type") for s in steps]
    if (not kinds or kinds[-1] != "minecraft:biome" or not all(isinstance(k, str) for k in kinds)
            or len(kinds) != len(set(kinds)) or {"minecraft:count", "minecraft:count_on_every_layer"} <= set(kinds)):
        raise ValueError("review patch placement sequence")
    result = []
    for step in steps:
        kind = step["type"]
        if kind == "minecraft:count":
            fields(step, "type", "count")
            count = step["count"]
            if type(count) is int:
                integer(count, 1, 4096)
            else:
                if not isinstance(count, dict) or count.get("type") != "minecraft:uniform":
                    raise ValueError("review patch count")
                if "value" in count:
                    fields(count, "type", "value")
                    fields(count["value"], "min_inclusive", "max_inclusive")
                    count = dict(type=count["type"], **count["value"])
                fields(count, "type", "min_inclusive", "max_inclusive")
                low = integer(count["min_inclusive"], 0, 4096)
                integer(count["max_inclusive"], low, 4096)
                step = dict(type=kind, count=count)
        elif kind == "minecraft:count_on_every_layer":
            fields(step, "type", "count")
            integer(step["count"], 1, 256)
        elif kind == "minecraft:heightmap":
            fields(step, "type", "heightmap")
            if step["heightmap"] not in ("WORLD_SURFACE_WG", "MOTION_BLOCKING", "OCEAN_FLOOR_WG"):
                raise ValueError("review patch heightmap")
        elif kind == "minecraft:surface_water_depth_filter":
            fields(step, "type", "max_water_depth")
            integer(step["max_water_depth"], 0, 2**31 - 1)
        elif kind == "minecraft:height_range":
            fields(step, "type", "height")
            height = step["height"]
            fields(height, "type", "min_inclusive", "max_inclusive")
            if height["type"] != "minecraft:uniform":
                raise ValueError("review patch height provider")
            low, high = height["min_inclusive"], height["max_inclusive"]
            for anchor in ("above_bottom", "absolute"):
                if isinstance(low, dict) and anchor in low:
                    fields(low, anchor)
                    fields(high, anchor)
                    integer(high[anchor], integer(low[anchor], -32768, 32767), 32767)
                    break
            else:
                raise ValueError("review patch height anchors")
        elif kind == "minecraft:random_offset":
            fields(step, "type", "xz_spread", "y_spread")
            for key in ("xz_spread", "y_spread"):
                integer(step[key], -16, 16)
        elif kind == "minecraft:rarity_filter":
            fields(step, "type", "chance")
            integer(step["chance"], 1, 2**31 - 1)
        elif kind in ("minecraft:biome", "minecraft:in_square"):
            fields(step, "type")
        else:
            raise ValueError(f"review patch modifier {kind}")
        result.append(step)
    return result


def targets(steps):
    if not isinstance(steps, list) or len(steps) != 1:
        raise ValueError("review patch target filters")
    step = steps[0]
    fields(step, "type", "predicate")
    test = step["predicate"]
    if step["type"] != "minecraft:block_predicate_filter" or not isinstance(test, dict):
        raise ValueError("review patch target predicate")
    if test.get("type") == "minecraft:all_of":
        fields(test, "type", "predicates")
        tests = test["predicates"]
        if not isinstance(tests, list) or len(tests) != 1:
            raise ValueError("review combined patch predicates")
        test = tests[0]
    fields(test, "type", "blocks")
    blocks = test["blocks"]
    if isinstance(blocks, str):
        blocks = [blocks]
    if test["type"] != "minecraft:matching_blocks" or not isinstance(blocks, list) or not blocks:
        raise ValueError("review patch replacement blocks")
    return {item(block) for block in blocks} - AIR


def format_state_key(name, props):
    values = ",".join(f"{k}={v}" for k, v in sorted(props.items()))
    return f"{name}[{values}]" if values else name


def state_key(state):
    return format_state_key(*block_state_parts(state))


def support(kind):
    below = [0, -1, 0]
    if kind == "sturdy_up":
        return dict(type="minecraft:has_sturdy_face", offset=below, direction="up")
    if kind == "bush":
        return dict(type="minecraft:any_of", predicates=[
            dict(type="minecraft:matching_block_tag", tag="minecraft:dirt", offset=below),
            dict(type="minecraft:matching_blocks", blocks=["minecraft:farmland"], offset=below)])
    if kind != "native":
        raise ValueError("choose a reviewed single-block support rule")


def child(state, rules, states):
    name, props = block_state_parts(state)
    key = format_state_key(name, props)
    if props.get("half") in ("lower", "upper"):
        raise ValueError(f"review multi-block placement of {key}")
    states.add(key)
    guards = []
    if rules is not None:
        if key not in rules:
            raise ValueError(f"review survival of {key}")
        if rules[key] == "native" and not key.startswith("minecraft:"):
            raise ValueError(f"review worldgen survival of custom block {key}")
        if predicate := support(rules[key]):
            guards.append(dict(type="minecraft:block_predicate_filter", predicate=predicate))
    provider = dict(type="minecraft:simple_state_provider", state=state)
    return dict(feature=dict(type="minecraft:simple_block", config=dict(to_place=provider)), placement=guards)


def translate(value, rules=None):
    fields(value, "type", "config")
    config = value["config"]
    if (value["type"] not in KINDS or not isinstance(config, dict) or "feature" not in config
            or config.keys() - {"feature", "tries", "xz_spread", "y_spread"}):
        raise ValueError("review patch configuration")
    integer(config.get("tries", 128), 1, 255)
    integer(config.get("xz_spread", 7), 0, 255)
    integer(config.get("y_spread", 3), 0, 255)
    inner = config["feature"]
    fields(inner, "feature", "placement")
    extra = targets(inner["placement"])
    block = inner["feature"]
    fields(block, "type", "config")
    if block["type"] != "minecraft:simple_block":
        raise ValueError("review custom patch child")
    fields(block["config"], "to_place")
    provider = block["config"]["to_place"]
    states = set()
    if isinstance(provider, dict) and provider.get("type") == "minecraft:weighted_state_provider":
        fields(provider, "type", "entries")
        if not isinstance(provider["entries"], list) or not provider["entries"]:
            raise ValueError("empty patch provider")
        # Sample once even on bad soil. Checking support before the draw changes
        # the random offsets of every subsequent attempt in this patch.
        choices, total = [], 0
        for entry in provider["entries"]:
            fields(entry, "data", "weight")
            weight = integer(entry["weight"], 1, 2**31 - 1 - total)
            total += weight
            choices.append(dict(weight=weight, data=child(entry["data"], rules, states)))
        feature = dict(type="minecraft:weighted_random_selector", config=dict(features=choices))
        result = dict(feature=feature, placement=inner["placement"])
    else:
        fields(provider, "type", "state")
        if provider["type"] != "minecraft:simple_state_provider":
            raise ValueError("review patch state provider")
        result = child(provider["state"], rules, states)
        result["placement"] = inner["placement"] + result["placement"]
    return dict(type=value["type"], config=dict(config, feature=result)), states, extra


def resolve(release, key, rules=None):
    namespace = item(key).split(":")[0]
    placed = path_for(namespace, "placed_feature", key)
    root = read(release, placed)
    fields(root, "feature", "placement")
    name = item(root["feature"])
    source, target = configured_path(release, namespace, name)
    patch, states, extra = translate(read(release, source), rules)
    files = {target: patch, placed: dict(feature=name, placement=placement(root["placement"]))}
    return files, dict(id=key, paths={target: source, placed: placed}, states=sorted(states),
                       replaceable=sorted(extra))


def inventory(release):
    candidates = set()
    for path, (value, _) in release.data.items():
        ns, folder, name = path.split("/", 2)
        if (folder == "worldgen" and name.startswith(("configured_feature/", "feature/"))
                and isinstance(value, dict) and value.get("type") in KINDS):
            candidates.add(ns + ":" + name.split("/", 1)[1][:-5])
    if not candidates:
        return []
    rows = []
    for path, (value, _) in sorted(release.data.items()):
        ns, _, name = path.partition("/worldgen/placed_feature/")
        if name and isinstance(value, dict) and isinstance(value.get("feature"), str) and value["feature"] in candidates:
            key = ns + ":" + name[:-5]
            try:
                rows.append(resolve(release, key)[1])
            except ValueError as exc:
                rows.append(dict(id=key, review=str(exc)))
    return rows


def draft(release, names, watched):
    """Leave survival decisions blank until the release classes and native blocks are reviewed."""
    if len(set(names)) != len(names):
        raise ValueError("duplicate patch selection")
    rows = [resolve(release, name)[1] for name in names]
    memberships(release, set(names))
    watch = {}
    for path in watched:
        if ("class", path) not in release.hashes:
            raise ValueError(f"missing class {path}")
        watch[path] = release.hashes["class", path]
    return dict(features=names, supports=dict.fromkeys(sorted({s for row in rows for s in row["states"]})),
                replaceable=sorted({v for row in rows for v in row["replaceable"]}), watch=watch)


def biome_steps(release, path):
    # Some biomes repeat keys under unrelated effects. Read only the one
    # top-level features list and keep the full-file error in Release.issues.
    class ObjectPairs(list):
        pass

    value, _ = decode(release.data[path][1], path, ObjectPairs)
    groups = [v for k, v in value if k == "features"] if isinstance(value, ObjectPairs) else []
    if (len(groups) != 1 or type(groups[0]) is not list
            or not all(type(step) is list for step in groups[0])):
        raise ValueError(f"{path}: expected one biome feature list")
    return groups[0]


def memberships(release, selected):
    result = {}
    for path in release.data:
        if not path.partition("/")[2].startswith("worldgen/biome/"):
            continue
        seen = set()
        for index, step in enumerate(biome_steps(release, path)):
            used = [name for name in step if isinstance(name, str) and name in selected]
            if used:
                if (not all(isinstance(name, str) for name in step)
                        or len(set(step)) != len(step) or seen.intersection(used)):
                    raise ValueError(f"{path}: ambiguous patch membership")
                result[path, index] = used
                seen.update(used)
    missing = selected.difference(name for names in result.values() for name in names)
    if missing:
        raise ValueError(f"no explicit biome attachment for {sorted(missing)}")
    return result


def attach(biome, features, selected, path):
    """Respect the native order of unrelated features, including changed vanilla ordering."""
    groups = biome.get("features") if isinstance(biome, dict) else None
    if not isinstance(groups, list) or not all(isinstance(step, list) for step in groups):
        raise ValueError(f"{path}: review native biome steps")
    changed = False
    for index, step in enumerate(groups):
        if not all(isinstance(name, str) for name in step):
            raise ValueError(f"{path}: review inline feature")
        # Native resolves bare feature IDs to minecraft. A selected strict
        # ID may therefore already occur under another spelling or step.
        # Require review rather than rewriting authored membership/order.
        aliases = [name for name in step if ":" not in name and "minecraft:" + name in selected]
        if aliases:
            raise ValueError(f"{path}: review local patch membership alias at step {index}: {aliases}")
        original = features[index] if index < len(features) else []
        expected = [name for name in original if isinstance(name, str) and name in selected]
        current = [name for name in step if name in selected]
        if current != [name for name in expected if name in current]:
            raise ValueError(f"{path}: review local patch membership at step {index}")
        for name in expected:
            pos = original.index(name)
            left, right = set(original[:pos]), set(original[pos + 1:])
            low = max((i + 1 for i, other in enumerate(step) if other in left), default=0)
            high = next((i for i, other in enumerate(step) if other in right), len(step))
            if name in step:
                if not low <= step.index(name) < high:
                    raise ValueError(f"{path}: review local order for {name}")
            elif low == high:
                step.insert(low, name)
                changed = True
            else:
                raise ValueError(f"{path}: ambiguous placement of {name} at step {index}")
    if any(isinstance(name, str) and name in selected for step in features[len(groups):] for name in step):
        raise ValueError(f"{path}: missing native generation step")
    return changed


def generate(release, policy):
    fields(policy, "features", "supports", "replaceable", "watch")
    names = policy["features"]
    if (not isinstance(names, list) or not names or len({item(name) for name in names}) != len(names)
            or not isinstance(policy["supports"], dict) or not isinstance(policy["watch"], dict)
            or not isinstance(policy["replaceable"], list)):
        raise ValueError(f"invalid {RULES}")
    for path, digest in policy["watch"].items():
        if not isinstance(digest, str) or release.hashes.get(("class", path)) != digest:
            raise ValueError(f"review changed support class {path}")
    files, rows = {}, []
    for name in names:
        patch, row = resolve(release, name, policy["supports"])
        files.update(patch)
        rows.append(row)
    if set(policy["supports"]) != {state for row in rows for state in row["states"]}:
        raise ValueError("review retired patch states")
    if {item(name) for name in policy["replaceable"]} != {block for row in rows for block in row["replaceable"]}:
        raise ValueError("review changed replacement blocks")
    return files, rows, memberships(release, set(names))


def encode(value):
    # Match the existing pretty UTF-8 serialization exactly, but do not
    # accumulate a native-inadmissible output file. Count the final newline.
    raw = bytearray()
    for fragment in json.JSONEncoder(ensure_ascii=False, indent=2).iterencode(value):
        encoded = fragment.encode("utf-8")
        if len(raw) + len(encoded) + 1 > MAX_NATIVE_WORLDGEN_JSON:
            raise ValueError("review generated worldgen JSON exceeds native 8 MiB limit")
        raw.extend(encoded)
    raw.extend(b"\n")
    return bytes(raw)


def review_extra_local_memberships(local, expected_biomes, selected):
    """An additional authored biome attachment needs explicit caller review."""
    class ObjectPairs(list):
        pass

    for target, local_path in sorted(local.items()):
        if target in expected_biomes or not target.partition("/")[2].startswith("worldgen/biome/"):
            continue
        path = safe_path(local_path)
        with path.open("rb") as handle:
            raw = handle.read(MAX_NATIVE_WORLDGEN_JSON + 1)
        if len(raw) > MAX_NATIVE_WORLDGEN_JSON:
            continue
        try:
            # Like biome_steps, retain top-level feature lists even if an
            # unrelated effects object repeats keys (native JSON is last-wins).
            value, _ = decode(raw, target, ObjectPairs)
        except ValueError:
            # This check is about extra literal memberships, not the native
            # validity of unrelated local biome files.
            continue
        feature_fields = [v for k, v in value if k == "features"] if isinstance(value, ObjectPairs) else []
        for groups in feature_fields:
            if (type(groups) is not list or not all(type(step) is list
                    and all(isinstance(name, str) for name in step) for step in groups)):
                continue
            for index, step in enumerate(groups):
                canonical = set()
                for name in step:
                    try:
                        canonical.add(item(name if ":" in name else "minecraft:" + name))
                    except ValueError:
                        continue
                if extra := selected.intersection(canonical):
                    detail = " (ambiguous duplicate features fields)" if len(feature_fields) > 1 else ""
                    raise ValueError(f"{target}: review extra local patch membership at step {index}"
                                     f"{detail} for {sorted(extra)}")


def review_shared_configured_consumers(local, selected_paths, changed_configured):
    """Protect explicit extra local placed holders before publishing a changed configured leaf."""
    if not changed_configured:
        return

    class ObjectPairs(list):
        pass

    for target, local_path in sorted(local.items()):
        namespace, _, relative = target.partition("/")
        if target in selected_paths or not relative.startswith("worldgen/placed_feature/"):
            continue
        path = safe_path(local_path)
        with path.open("rb") as handle:
            raw = handle.read(MAX_NATIVE_WORLDGEN_JSON + 1)
        if len(raw) > MAX_NATIVE_WORLDGEN_JSON:
            continue
        try:
            # Native parses a JSON value with last-wins object keys. Keep
            # explicit holder fields visible despite duplicated unrelated keys.
            value, _ = decode(raw, target, ObjectPairs)
        except ValueError:
            continue
        if not isinstance(value, ObjectPairs):
            continue
        placements = [v for k, v in value if k == "placement"]
        if not placements or type(placements[-1]) is not list:
            continue
        features = [v for k, v in value if k == "feature"]
        for reference in features:
            try:
                if isinstance(reference, str) and ":" in reference:
                    # An explicit qualified native holder addresses the
                    # global configured registry. Derive only its strict
                    # canonical output path; do not resolve or stage it.
                    owner = item(reference).split(":")[0]
                    configured = path_for(owner, "feature", reference)
                else:
                    # Keep the existing same-namespace default-ID fence;
                    # cross-namespace bare aliases remain outside this guard.
                    configured = dependency_path(namespace, "feature", reference)
            except ValueError:
                continue
            if configured in changed_configured:
                detail = " (ambiguous duplicate feature fields)" if len(features) > 1 else ""
                raise ValueError(f"{target}: review shared configured patch {configured}{detail}")


def compare(release, port, before=None):
    rules_path = safe_path(port / RULES)
    policy = decode(rules_path.read_bytes(), rules_path)[0]
    files, rows, used = generate(release, policy)
    old = {}
    if before:
        old, _, previous = generate(before, policy)
        if files.keys() != old.keys() or used != previous:
            raise ValueError("review changed patch paths or biome memberships")
    local = local_data(port)
    selected = set(policy["features"])
    expected_biomes = {path for path, _ in used}
    review_extra_local_memberships(local, expected_biomes, selected)
    pending = {}
    changed_configured = set()
    for target, value in files.items():
        legacy = target.replace("/worldgen/feature/", "/worldgen/configured_feature/")
        if legacy != target and legacy in local:
            raise ValueError(f"review existing legacy feature {legacy}")
        path = safe_path(local.get(target, port / "resources/data" / target))
        current = decode(path.read_bytes(), target)[1] if path.exists() else None
        encoded = encode(value)
        if current == decode(encoded, target)[1]:
            continue
        if current is not None or before:
            if not before or current != decode(encode(old[target]), target)[1]:
                raise ValueError(f"{target}: local edit or omission, check the previous release")
        pending[path] = encoded
        if target.partition("/")[2].startswith("worldgen/feature/"):
            changed_configured.add(target)
    review_shared_configured_consumers(local, set(files), changed_configured)
    for target in sorted(expected_biomes):
        if target not in local:
            raise ValueError(f"{target}: missing native biome")
        path = safe_path(local[target])
        biome = decode(path.read_bytes(), path)[0]
        if attach(biome, biome_steps(release, target), selected, target):
            if before:
                raise ValueError(f"{target}: missing previous patch attachments")
            pending[path] = encode(biome)
    return dict(features=rows, attachments=[dict(path=p, step=i, features=used[p, i]) for p, i in sorted(used)],
                pending=[str(p) for p in pending]), pending


def audit(release, port, before=None):
    if not (port / RULES).exists():
        return None
    row = dict(path=str(port / RULES))
    try:
        data, pending = compare(release, port, before)
        return dict(row, status="differs" if pending else "matches", **data)
    except (OSError, ValueError) as exc:
        return dict(row, status="review", reason=str(exc))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, help="existing native port with patch-rules.json")
    parser.add_argument("--draft", nargs="+", metavar="ID", help="print a policy for the named placed features")
    parser.add_argument("--watch", action="append", default=[], metavar="CLASS", help="pin a JAR class path in a draft")
    parser.add_argument("--against", type=Path)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--check", action="store_true")
    action.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)
    if not args.port and (args.against or args.check or args.write):
        parser.error("provide --port to compare or write reviewed patches")
    if (args.draft and args.port) or (args.watch and not args.draft):
        parser.error("use --draft with optional --watch separately from --port")
    try:
        release = Release(args.jar, normalize=False)
        if args.draft:
            print(json.dumps(draft(release, args.draft, args.watch), indent=2))
            return 0
        if not args.port:
            print(json.dumps(dict(sha256=release.sha256, candidates=inventory(release)), indent=2))
            return 0
        if not (args.port / "Cargo.toml").is_file():
            parser.error("expected an existing native port")
        before = Release(args.against, normalize=False) if args.against else None
        data, pending = compare(release, args.port, before)
        print(json.dumps(dict(sha256=release.sha256, **data), indent=2))
        if args.write:
            write_files(pending)
        return int(args.check and bool(pending))
    except (OSError, ValueError, zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
