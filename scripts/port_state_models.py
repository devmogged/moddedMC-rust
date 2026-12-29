"""Bind exact release blockstate selectors to models in a reviewed native port."""

import argparse
import functools
import hashlib
import itertools
import json
import math
import re
import zipfile
from collections import defaultdict
from contextlib import ExitStack
from fnmatch import fnmatchcase
from pathlib import Path

import port_art
import port_item_ranges
from port_jar import Release, changed_files, decode, safe_path, sibling_release_path, write_files
from port_model_report import valid_id

OUTPUT = "src/release_models.rs"
RULES = "models-rules.json"


def selectors(value):
    """One complete, unrotated model per state. Never choose one layer of a multipart."""
    if not isinstance(value, dict):
        raise ValueError("expected a blockstate object")
    if value.keys() == {"variants"} and isinstance(value["variants"], dict):
        pairs = value["variants"].items()
    elif value.keys() == {"multipart"} and isinstance(value["multipart"], list):
        pairs = []
        for part in value["multipart"]:
            if (not isinstance(part, dict) or part.keys() != {"when", "apply"}
                    or not isinstance(part["when"], dict) or len(part["when"]) != 1):
                raise ValueError("expected a single condition on every multipart layer")
            (key, choice), = part["when"].items()
            if not isinstance(choice, str):
                raise ValueError("unsupported multipart condition")
            pairs.append((f"{key}={choice}", part["apply"]))
    else:
        raise ValueError("expected variants or conditional multipart")
    result = {}
    for key, model in pairs:
        if key and not re.fullmatch(r"[a-z0-9_]+=[a-z0-9_-]+", key):
            raise ValueError(f"unsupported selector {key!r}")
        if key in result:
            raise ValueError(f"overlapping layers at {key}")
        if isinstance(model, list) and len(model) == 1:
            model, = model
        if not isinstance(model, dict) or model.keys() != {"model"}:
            raise ValueError(f"{key!r}: expected one unrotated model without weights")
        if not valid_id(model["model"]) or model["model"].startswith("moddedmc:"):
            raise ValueError(f"{key!r}: invalid release model")
        result[key] = model["model"]
    if not result or len({k.split("=")[0] for k in result}) != 1:
        raise ValueError("expected one property shared by all states")
    return dict(sorted(result.items()))


def posed_selectors(data, axes):
    """Single exact original variants on a finite product; no synthesized angle or fallback."""
    if not isinstance(data, dict) or set(data) != {"variants"} or not isinstance(data["variants"], dict):
        raise ValueError("posed model requires literal variants")
    axes = dict(_axes(axes))
    expected = {",".join(f"{k}={v}" for k, v in zip(axes, parts, strict=True))
                for parts in itertools.product(*axes.values())}
    result = {}
    for raw, reference in data["variants"].items():
        key = ",".join(sorted(raw.split(",")))
        if key not in expected or key in result:
            raise ValueError(f"unreviewed or duplicated posed variant: {raw}")
        # Identical model/rotation admission as a single layer; no random choice or UV remap.
        _, (model, x, y) = _layer({"when": {}, "apply": reference}, axes)
        if model.startswith("moddedmc:"):
            raise ValueError(f"{raw}: invalid release model")
        result[key] = (model, x * 90, y * 90)
    if result.keys() != expected:
        raise ValueError("incomplete posed variant product")
    return dict(sorted(result.items()))


def scan(jar, patterns, expected=None, *, ranges=None, suggest_range=None, posed=None):
    """Suggest compact rules for uniform families. Keep refusals tied to their block IDs."""
    if not patterns or len(patterns) > 256:
        raise ValueError("select between 1 and 256 block families")
    families = {}
    for pattern in patterns:
        if (not isinstance(pattern, str) or not valid_id(pattern.replace("*", "x"))
                or "*" in pattern.split(":")[0] or pattern.count("*") > 1 or pattern in families):
            raise ValueError(f"invalid or repeated block pattern {pattern!r}")
        families[pattern] = []
    blocks, review, items, poses = {}, {}, {}, {}
    posed = posed or {}
    excluded = defaultdict(set)
    watch = families if suggest_range else ranges

    def visit(kind, name, raw):
        if watch and kind == "assets" and (m := re.fullmatch(r"assets/([^/]+)/items/(.+)\.json", name)):
            key = f"{m[1]}:{m[2]}"
            if any(fnmatchcase(key, pattern) for pattern in watch):
                items[key] = raw
            return
        if kind != "assets" or not (m := re.fullmatch(r"assets/([^/]+)/blockstates/(.+)\.json", name)):
            return
        key = f"{m[1]}:{m[2]}"
        matches = [p for p in families if fnmatchcase(key, p)]
        if not matches:
            return
        if not valid_id(key) or len(matches) != 1 or key in blocks:
            raise ValueError(f"{name}: invalid or multiply selected block")
        pattern, = matches
        if pattern in posed and key in posed[pattern].get("exclude", ()):
            excluded[pattern].add(key)
            return
        families[pattern].append(key)
        try:
            data = decode(raw, name)[0]
            if pattern in posed:
                poses[key] = posed_selectors(data, posed[pattern]["posed_axes"])
                blocks[key] = {k: v[0] for k, v in poses[key].items()}
            else:
                blocks[key] = selectors(data)
        except ValueError as error:
            review[key] = str(error)

    release = Release(jar, visit, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during block model analysis")
    if any(excluded[p] != set(r.get("exclude", ())) for p, r in posed.items()):
        raise ValueError("excluded posed block does not exist in the release")
    rules = {}
    for pattern, ids in sorted(families.items()):
        if not ids:
            raise ValueError(f"no blockstates match {pattern}")
        shapes = {tuple(blocks[key]) for key in ids if key in blocks}
        if len(shapes) == 1 and review.keys().isdisjoint(ids):
            rules[pattern] = list(next(iter(shapes)))
        else:
            rules.update((key, list(blocks[key])) for key in sorted(ids) if key in blocks)
    result = dict(sha256=release.sha256, blocks=dict(sorted(blocks.items())), rules=rules, review=review)
    if watch:
        definitions = {}
        if unknown := items.keys() - blocks.keys() - review.keys():
            raise ValueError(f"{min(unknown)}: item range has no matching blockstate")
        for pattern in watch:
            if pattern not in rules:
                raise ValueError(f"{pattern}: review item range state selectors")
            first = min(families[pattern])
            if suggest_range:
                model, order = port_item_ranges.inspect(first, items.get(first), blocks[first])
                candidate = port_item_ranges.suggest(suggest_range, release, model, order)
                keys, rule = candidate["states"], candidate["item_range"]
            else:
                keys, rule = ranges[pattern]
            if sorted(keys) != rules[pattern]:
                raise ValueError(f"{pattern}: review item range state selectors")
            native = port_item_ranges.binding(rule, release)
            for key in sorted(families[pattern]):
                model, order = port_item_ranges.inspect(key, items.get(key), blocks[key])
                definitions[port_item_ranges.path(key)] = port_item_ranges.definition(
                    key, model, order, keys, rule, native)
            if suggest_range:
                rules[pattern] = candidate
        result["definitions"] = definitions
    if poses:
        result["poses"] = dict(sorted(poses.items()))
    return result


_PROPERTIES = re.compile(r"[a-z0-9_]{1,40}")
_CHOICE = re.compile(r"[a-z0-9_-]{1,40}")


def _axes(policy):
    if not isinstance(policy, dict) or not 1 <= len(policy) <= 8:
        raise ValueError("multipart needs reviewed finite properties")
    axes = []
    for axis, values in sorted(policy.items()):
        if (not isinstance(axis, str) or not _PROPERTIES.fullmatch(axis)
                or not isinstance(values, list) or not 1 <= len(values) <= 32
                or not all(isinstance(value, str) and _CHOICE.fullmatch(value) for value in values)
                or len(set(values)) != len(values)):
            raise ValueError(f"invalid multipart property {axis!r}")
        axes.append((axis, sorted(values)))
    if math.prod(len(values) for _, values in axes) > 256:
        raise ValueError("multipart has more than 256 reviewed states")
    return axes


def _layer(part, axes):
    if not isinstance(part, dict) or not {"apply"} <= part.keys() <= {"when", "apply"}:
        raise ValueError("expected a direct multipart condition and application")
    keys = dict(axes)
    when = part.get("when", {})
    if not isinstance(when, dict) or not when.keys() <= keys.keys():
        raise ValueError("multipart condition has an unreviewed property or operator")
    if any(not isinstance(value, str) or value not in keys[key] for key, value in when.items()):
        raise ValueError("multipart condition requires exact reviewed values")
    apply = part["apply"]
    if (not isinstance(apply, dict) or not {"model"} <= apply.keys() <= {"model", "x", "y", "uvlock"}
            or not valid_id(apply["model"]) or apply.get("uvlock", False) is not False):
        raise ValueError("multipart layer must be one model without weights or uvlock")
    angles = apply.get("x", 0), apply.get("y", 0)
    if any(type(a) is not int or not -360 <= a <= 360 or a % 90 for a in angles):
        raise ValueError("multipart rotations must be cardinal quarter turns")
    return when, (apply["model"], *(a // 90 % 4 for a in angles))


def _geometry(model, read, owner, trail=()):
    if model in trail or len(trail) >= 12:
        raise ValueError(f"cyclic or excessive model inheritance at {model}")
    if model.startswith("minecraft:block/"):
        return {}, None, True
    ns, path = model.split(":", 1)
    if ns != owner:
        raise ValueError(f"{model}: external model parent needs explicit asset-closure review")
    data = decode(read(f"assets/{ns}/models/{path}.json"), model)[0]
    if (not isinstance(data, dict) or data.keys() - {
            "format_version", "credit", "groups", "display", "textures", "elements", "parent",
            "ambientocclusion", "gui_light"}):
        raise ValueError(f"{model}: unsupported model metadata or custom loader")
    parent = data.get("parent")
    if parent is None:
        parent_textures, source_elements, ambient = {}, None, True
    else:
        if isinstance(parent, str) and ":" not in parent:
            parent = "minecraft:" + parent
        if not valid_id(parent):
            raise ValueError(f"{model}: invalid model parent")
        parent_textures, source_elements, ambient = _geometry(parent, read, owner, (*trail, model))
    textures = data.get("textures", {})
    elements = data.get("elements", source_elements)
    if not isinstance(textures, dict) or any(not isinstance(value, str) for value in textures.values()):
        raise ValueError(f"{model}: invalid textures")
    if elements is None and parent is None:
        raise ValueError(f"{model}: missing model geometry")
    if elements is not None and (not isinstance(elements, list) or not 1 <= len(elements) <= 128):
        raise ValueError(f"{model}: invalid or excessive model geometry")
    ambient = data.get("ambientocclusion", ambient)
    if type(ambient) is not bool:
        raise ValueError(f"{model}: invalid ambient occlusion")
    return {**parent_textures, **textures}, elements, ambient


def _sprite(key, textures):
    seen = set()
    while isinstance(key, str) and key.startswith("#"):
        if key in seen or len(seen) >= 16:
            raise ValueError(f"cyclic texture variable {key}")
        seen.add(key)
        key = textures.get(key[1:])
    if isinstance(key, str) and ":" not in key:
        key = "minecraft:" + key
    if not valid_id(key):
        raise ValueError(f"missing or invalid texture {key!r}")
    return key


def local_states(jar, source, expected=None):
    """Validate an exact multipart domain and emit bindings, never source geometry."""
    axes, local, extensions, fallbacks = {}, {}, {}, defaultdict(dict)
    if len(source) > 32 or not all(
            valid_id(block) and not block.startswith("minecraft:") for block in source):
        raise ValueError("select at most 32 exact non-vanilla multipart blocks")
    for block, policy in source.items():
        if (not isinstance(policy, dict)
                or not {"axes", "local"} <= policy.keys() <= {"axes", "local", "native", "missing_models"}):
            raise ValueError(f"{block}: multipart needs reviewed axes and a local vanilla fallback")
        axes[block] = _axes(policy["axes"])
        fallback = policy["local"]
        if not valid_id(fallback) or not fallback.startswith("minecraft:block/"):
            raise ValueError(f"{block}: multipart fallback must be a vanilla block model")
        local[block] = fallback
        if "native" in policy:
            domain = dict(axes[block])
            extras = _axes(policy["native"])
            if any(axis not in domain or set(values).intersection(domain[axis]) for axis, values in extras):
                raise ValueError(f"{block}: native extensions overlap or do not name release properties")
            extensions[block] = dict(extras)
        if "missing_models" in policy:
            names = policy["missing_models"]
            ns = block.split(":", 1)[0]
            if (not isinstance(names, list) or not 1 <= len(names) <= 64
                    or not all(isinstance(name, str) and name.startswith("block/")
                               and valid_id(f"{ns}:{name}") for name in names)
                    or len(set(names)) != len(names)):
                raise ValueError(f"{block}: invalid local-only model fallback list")
            for name in names:
                if fallbacks[ns].setdefault(name, fallback) != fallback:
                    raise ValueError(f"{block}: conflicting model fallback {name}")

    release = Release.members(jar)
    if expected and expected != release.sha256:
        raise ValueError("release changed before multipart analysis")
    outputs, blocks = {}, {}
    with zipfile.ZipFile(jar) as archive:
        @functools.cache
        def read(path):
            try:
                info = archive.getinfo(path)
            except KeyError as error:
                raise ValueError(f"missing multipart asset {path}") from error
            if info.file_size > 2 << 20:
                raise ValueError(f"excessive multipart asset {path}")
            raw = archive.read(info)
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("assets", path)):
                raise ValueError(f"release changed during multipart analysis of {path}")
            return raw

        @functools.cache
        def check_model(model, owner):
            textures, elements, _ = _geometry(model, read, owner)
            sprites = set()
            for element in elements or ():
                if not isinstance(element, dict) or not isinstance(element.get("faces"), dict):
                    raise ValueError(f"{model}: invalid multipart faces")
                for face in element["faces"].values():
                    if not isinstance(face, dict):
                        raise ValueError(f"{model}: invalid multipart face")
                    sprites.add(_sprite(face.get("texture"), textures))
            if "particle" in textures:
                sprites.add(_sprite("#particle", textures))
            for sprite in sprites:
                ns, texture = sprite.split(":", 1)
                if ns == owner:
                    read(f"assets/{ns}/textures/{texture}.png")

        for block, props in sorted(axes.items()):
            ns, key = block.split(":", 1)
            name = f"assets/{ns}/blockstates/{key}.json"
            data = decode(read(name), name)[0]
            if (not isinstance(data, dict) or data.keys() != {"multipart"}
                    or not isinstance(data["multipart"], list) or not 1 <= len(data["multipart"]) <= 64):
                raise ValueError(f"{block}: expected a bounded multipart blockstate")
            rules = [_layer(part, props) for part in data["multipart"]]
            for _, (model, _, _) in rules:
                check_model(model, ns)
            states = blocks[block] = {}
            seen = set()
            for values in itertools.product(*(values for _, values in props)):
                key_values = {axis: value for (axis, _), value in zip(props, values, strict=True)}
                selector = ",".join(f"{axis}={value}" for axis, value in key_values.items())
                matches = {i for i, (when, _) in enumerate(rules) if when.items() <= key_values.items()}
                if not matches:
                    raise ValueError(f"{block}[{selector}]: missing multipart layers in the release domain")
                seen |= matches
                states[selector] = local[block]
            if len(seen) != len(rules):
                raise ValueError(f"{block}: read all release layers before generating this domain")
        for ns, entries in fallbacks.items():
            for name in entries:
                read(f"assets/{ns}/models/{name}.json")
            path = f"resources/assets/{ns}/moddedmc/block_model_fallbacks.json"
            outputs[path] = (json.dumps(entries, indent=2, sort_keys=True) + "\n").encode()
        native = defaultdict(dict)
        for block, values in extensions.items():
            ns, key = block.split(":", 1)
            native[ns][key] = values
        for ns, entries in native.items():
            path = f"resources/assets/{ns}/moddedmc/multipart_native.json"
            outputs[path] = (json.dumps(entries, indent=2, sort_keys=True) + "\n").encode()
    return release.sha256, blocks, outputs, local, extensions


def state_domain(pattern, keys, kind):
    """Bind one reviewed, source-checked property to a Rust value domain."""
    axis, _, _ = keys[0].partition("=")
    if not re.fullmatch(r"[a-z][a-z0-9_]*", axis):
        raise ValueError(f"{pattern}: domain needs a named Rust-compatible property")
    values = [key.partition("=")[2] for key in keys]
    if kind == "numeric":
        if any(not re.fullmatch(r"0|[1-9][0-9]{0,2}", value) or int(value) > 255 for value in values):
            raise ValueError(f"{pattern}: numeric domain needs literal u8 values")
        members = sorted((int(value), key) for value, key in zip(values, keys, strict=True))
    elif kind == "enum":
        type_name = axis.title().replace("_", "")
        variants = [value.title().replace("_", "") for value in values]
        if (type_name == "Self" or len(set(variants)) != len(variants)
                or any(not re.fullmatch(r"[A-Z][A-Za-z0-9]*", v) or v == "Self" for v in variants)):
            raise ValueError(f"{pattern}: invalid or ambiguous Rust variant names")
        members = list(zip(variants, keys, strict=True))
    else:
        raise ValueError(f"{pattern}: expected a numeric or enum domain")
    return axis, (kind, members)



_NATIVE_FACES = ("down", "up", "north", "south", "west", "east")


def native_pose_rows(policy, poses):
    """Bind the existing complete posed selectors to an explicitly reviewed native order."""
    selections = policy.get("native_pose_rows", {})
    if "native_pose_rows" not in policy:
        return {}
    if (not isinstance(selections, dict) or not 1 <= len(selections) <= 8
            or any(not isinstance(name, str) for name in selections)
            or not isinstance(poses, dict)):
        raise ValueError("invalid native pose row selection")
    result, used = {}, set()
    for name, spec in sorted(selections.items()):
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not name.endswith("_NATIVE_POSE_ROWS")
                or not isinstance(spec, dict) or not {"patterns", "order", "face"} <= spec.keys()
                <= {"patterns", "order", "face", "flag"}):
            raise ValueError("invalid native pose row binding")
        patterns, order, face = (spec[key] for key in ("patterns", "order", "face"))
        flag = spec.get("flag")
        if (not isinstance(patterns, list) or not 1 <= len(patterns) <= 16
                or any(not isinstance(pattern, str) for pattern in patterns)
                or len(set(patterns)) != len(patterns)
                or not isinstance(order, list) or not 1 <= len(order) <= 64
                or any(not isinstance(selector, str) for selector in order)
                or len(set(order)) != len(order)
                or not isinstance(face, str) or face not in {"facing", "direction"}
                or ("flag" in spec and (not isinstance(flag, str) or not _PROPERTIES.fullmatch(flag)
                                       or flag == face))):
            raise ValueError(f"{name}: invalid native pose row order or projection")
        members = set()
        for pattern in patterns:
            rule = policy.get(pattern)
            if (not isinstance(rule, dict) or "posed_axes" not in rule
                    or rule.keys() - {"posed_axes", "exclude"}):
                raise ValueError(f"{name}: native rows require an existing posed rule")
            axes = dict(_axes(rule["posed_axes"]))
            names = {face} if flag is None else {face, flag}
            if set(axes) != names or (flag is not None and axes[flag] != ["false", "true"]):
                raise ValueError(f"{name}: native projection must cover the complete selected pose axes")
            expected = {",".join(f"{k}={v}" for k, v in zip(axes, parts, strict=True))
                        for parts in itertools.product(*axes.values())}
            excluded = rule.get("exclude", [])
            if (not isinstance(excluded, list)
                    or any(not isinstance(k, str) or not valid_id(k)
                           or not fnmatchcase(k, pattern) for k in excluded)
                    or len(set(excluded)) != len(excluded)):
                raise ValueError(f"{name}: invalid existing posed exclusions")
            ids = {key for key in poses if fnmatchcase(key, pattern) and key not in excluded}
            if (not ids or ids & (used | members) or set(order) != expected
                    or any(set(poses[key]) != expected for key in ids)):
                raise ValueError(f"{name}: order must be the exact complete existing pose selection")
            members.update(ids)
        used.update(members)
        rows = []
        for selector in order:
            fields = dict(part.split("=", 1) for part in selector.split(","))
            direction = fields[face]
            if face == "direction":
                if direction in _NATIVE_FACES[2:]:
                    pass
                elif (direction.startswith(("up_", "down_"))
                      and direction.split("_", 1)[1] in _NATIVE_FACES[2:]):
                    direction = direction.split("_", 1)[0]
                else:
                    raise ValueError(f"{name}: unsupported native direction projection")
            if direction not in _NATIVE_FACES:
                raise ValueError(f"{name}: unsupported native face projection")
            index = _NATIVE_FACES.index(direction)
            rows.append((index, selector) if flag is None else (index, fields[flag], selector))
        result[name] = rows
    return result


def native_pose_row_lines(bindings):
    lines = []
    for name, rows in bindings.items():
        row_type = "u8, &str" if len(rows[0]) == 2 else "u8, bool, &str"
        lines.extend(("", "#[rustfmt::skip]",
                      f"pub(crate) const {name}: [({row_type}); {len(rows)}] = ["))
        for row in rows:
            fields = (str(row[0]), json.dumps(row[-1]))
            if len(row) == 3:
                fields = (fields[0], row[1], fields[1])
            lines.append(f"    ({', '.join(fields)}),")
        lines.append("];")
    return lines


def retained_poses(raw):
    """Decode only our exact old generated palette/table grammar, then round-trip it."""
    text = raw.decode("utf-8")
    header = "// Generated by scripts/port_state_models.py from reviewed blockstates.\n"
    prefix = ("\n#[rustfmt::skip]\npub(crate) fn pose(id: &str, properties: &str)"
              " -> Option<(&'static str, i16, i16)> {\n"
              "    let (table, palette): (u16, &[&'static str]) = match id {\n")
    separator = ("        _ => return None,\n    };\n"
                 "    let (index, x, y) = match (table, properties) {\n")
    ending = ("        _ => return None,\n    };\n"
              "    Some((*palette.get(index)?, x, y))\n}\n")
    if (not text.startswith(header) or not text.endswith("\n") or "\r" in text
            or text.count(prefix) != 1 or "_NATIVE_POSE_ROWS" in text):
        raise ValueError("retained model output must contain one original unbound pose table")
    source = text.split(prefix, 1)[1]
    if source.count(ending) != 1:
        raise ValueError("invalid retained pose table ending")
    payload = source.split(ending, 1)[0]
    if payload.count(separator) != 1:
        raise ValueError("invalid retained pose table separator")
    palettes, shapes = payload.split(separator, 1)
    ids, pending = {}, []
    for line in palettes.splitlines():
        continued = re.fullmatch(r'        "([^"]+)" \|', line)
        if continued:
            pending.append(continued[1])
            continue
        row = re.fullmatch(r'        "([^"]+)" => \(([0-9]+), &\[(.+)\]\),', line)
        if row is None:
            raise ValueError("invalid retained pose palette row")
        group = int(row[2])
        palette = json.loads("[" + row[3] + "]")
        keys = [*pending, row[1]]
        if (not 0 <= group <= 255 or not 1 <= len(palette) <= 256
                or any(not isinstance(model, str) or not valid_id(model)
                       or model.startswith("moddedmc:") for model in palette)
                or len(set(palette)) != len(palette)
                or any(not valid_id(key) or key in ids for key in keys)
                or len(set(keys)) != len(keys)):
            raise ValueError("invalid retained pose palette")
        ids.update((key, (group, palette)) for key in keys)
        pending = []
    if pending or not 1 <= len(ids) <= 256:
        raise ValueError("incomplete retained pose palette")
    tables = defaultdict(dict)
    for line in shapes.splitlines():
        row = re.fullmatch(r'        \(([0-9]+), "([a-z0-9_=,-]+)"\) => \(([0-9]+), (-?[0-9]+), (-?[0-9]+)\),', line)
        if row is None:
            raise ValueError("invalid retained pose selector row")
        group, selector, index, x, y = row.groups()
        group, index, x, y = map(int, (group, index, x, y))
        if (not 0 <= group <= 255 or index > 255 or x not in (0, 90, 180, 270)
                or y not in (0, 90, 180, 270) or selector in tables[group]):
            raise ValueError("invalid retained pose operands")
        tables[group][selector] = (index, x, y)
    if set(tables) != {group for group, _ in ids.values()} or any(
            not 1 <= len(table) <= 256 for table in tables.values()):
        raise ValueError("incomplete retained pose shape tables")
    poses = {}
    for key, (group, palette) in ids.items():
        if any(index >= len(palette) for index, _, _ in tables[group].values()):
            raise ValueError("retained pose palette index out of range")
        poses[key] = {selector: (palette[index], x, y)
                      for selector, (index, x, y) in tables[group].items()}
    if "\n".join(pose_module(poses)) + "\n" != prefix + payload + ending:
        raise ValueError("retained pose table does not exactly reproduce the prior renderer")
    return poses


def render_locked_native_pose_rows(raw, before, after):
    if (not isinstance(before, dict) or not isinstance(after, dict)
            or "native_pose_rows" in before
            or {key: value for key, value in after.items() if key != "native_pose_rows"} != before):
        raise ValueError("retained pose render may only append a native row selection")
    bindings = native_pose_rows(after, retained_poses(raw))
    if not bindings:
        raise ValueError("retained pose render needs a native pose row selection")
    return raw + ("\n".join(native_pose_row_lines(bindings)) + "\n").encode()


def select(jar, policy, *, expected=None):
    if not isinstance(policy, dict):
        raise ValueError("expected block patterns and reviewed state keys")
    patterns, ranges, domains, multipart, posed = {}, {}, {}, {}, {}
    for pattern, value in policy.items():
        if pattern == "native_pose_rows":
            continue
        if isinstance(value, dict) and "posed_axes" in value and value.keys() <= {"posed_axes", "exclude"}:
            exclusions = value.get("exclude", [])
            if (not isinstance(exclusions, list) or any(not isinstance(k, str) or not valid_id(k)
                    or not fnmatchcase(k, pattern) for k in exclusions) or len(set(exclusions)) != len(exclusions)):
                raise ValueError(f"{pattern}: invalid posed exclusions")
            axes = dict(_axes(value["posed_axes"]))
            patterns[pattern] = [",".join(f"{k}={v}" for k, v in zip(axes, parts, strict=True))
                                 for parts in itertools.product(*axes.values())]
            posed[pattern] = value
            continue
        if isinstance(value, dict) and value.keys() == {"multipart"}:
            multipart[pattern] = value["multipart"]
            continue
        if isinstance(value, dict) and "states" in value and value.keys() <= {"states", "item_range", "domain"}:
            if "domain" in value:
                domains[pattern] = value["domain"]
            if "item_range" in value:
                ranges[pattern] = (value["states"], value["item_range"])
            value = value["states"]
        if not isinstance(value, list) or not all(isinstance(k, str) for k in value):
            raise ValueError(f"{pattern}: expected reviewed state selectors")
        patterns[pattern] = value
    projected = local_states(jar, multipart, expected) if multipart else None
    if patterns:
        chosen = scan(jar, patterns, projected[0] if projected else expected, ranges=ranges, posed=posed)
    elif projected:
        chosen = dict(sha256=projected[0], blocks={}, rules={}, review={})
    else:
        raise ValueError("expected at least one reviewed block model")
    if chosen["review"]:
        key = min(chosen["review"])
        raise ValueError(f"{key}: {chosen['review'][key]}")
    for pattern, keys in patterns.items():
        if sorted(keys) != chosen["rules"].get(pattern):
            raise ValueError(f"{pattern}: review changed or inconsistent state selectors")
    if domains:
        bindings = {}
        enum_names = {}
        for pattern, kind in sorted(domains.items()):
            axis, binding = state_domain(pattern, patterns[pattern], kind)
            if axis in bindings and bindings[axis] != binding:
                raise ValueError(f"{pattern}: inconsistent {kind} domain for {axis}")
            if kind == "enum":
                name = axis.title().replace("_", "")
                # The ordinary model function always returns Option. The
                # local multipart registration also returns Result when emitted.
                # An enum with the same name shadows that prelude type in Rust.
                if name == "Option" or (name == "Result" and projected is not None and projected[3]):
                    raise ValueError(f"{pattern}: enum domain type {name} shadows a generated return type")
                if enum_names.setdefault(name, axis) != axis:
                    raise ValueError(f"{pattern}: ambiguous Rust domain type {name}")
            bindings[axis] = binding
        chosen["domains"] = bindings
    models = {model for states in chosen["blocks"].values() for model in states.values()}
    # Validate the release itself. Shipped native placeholders cannot satisfy missing source art.
    roots = sorted(model for model in models if not model.startswith("minecraft:"))
    if roots:
        report, files = port_art.stage(None, [jar], roots)
        if report["sources"][str(jar)] != chosen["sha256"]:
            raise ValueError("release changed during model dependency analysis")
        chosen["assets"] = sorted(files)
    else:
        chosen["assets"] = []
    if projected:
        _, composite, files, local, extensions = projected
        if composite.keys() & chosen["blocks"].keys():
            raise ValueError("a block cannot use both selector and multipart rules")
        chosen["blocks"] = dict(sorted({**chosen["blocks"], **composite}.items()))
        chosen["model_fallbacks"] = files
        chosen["local_multipart"] = local
        chosen["native_extensions"] = extensions
    if "native_pose_rows" in policy:
        chosen["native_pose_rows"] = native_pose_rows(policy, chosen.get("poses", {}))
    return chosen


def check_update(old, new):
    changed = old["blocks"].keys() ^ new["blocks"].keys()
    if changed:
        raise ValueError(f"{min(changed)}: review changed native block membership")


def compare(expected, registered, extensions=None):
    """Check each release selector on every native state that carries its axis."""
    missing, wrong, extra, failed = [], [], [], set()
    total = matched = 0
    for block, selectors in sorted(expected.items()):
        axes = [part.partition("=")[0] for part in next(iter(selectors)).split(",") if part]
        unseen = set(selectors)
        native = (extensions or {}).get(block, {})
        values = {axis: set() for axis in axes}
        for selector in selectors:
            for part in selector.split(",") if selector else ():
                axis, val = part.split("=", 1)
                values[axis].add(val)
        total += len(selectors)
        for properties, model in registered.get(block, []):
            label = ",".join(f"{k}={v}" for k, v in sorted(properties.items()))
            state = f"{block}[{label}]"
            if any(prop not in properties for prop in axes):
                # Older saves may still use an independent native selector.
                extra.append(state)
                continue
            selector = ",".join(f"{prop}={properties[prop]}" for prop in axes)
            if (selector not in selectors and any(
                    properties[axis] in native.get(axis, ()) for axis in axes)
                    and all(properties[axis] in values[axis] or properties[axis] in native.get(axis, ())
                            for axis in axes)):
                extra.append(state)
                continue
            unseen.discard(selector)
            if model != selectors.get(selector):
                failed.add(block)
                wrong.append(dict(state=state, expected=selectors.get(selector), actual=model))
            else:
                matched += 1
        if unseen:
            failed.add(block)
            missing.extend(f"{block}[{key}]" for key in sorted(unseen))
    return dict(selectors=total, matched_states=matched, missing=missing, mismatched=wrong,
                unbound_states=extra, failed_blocks=sorted(failed))


def summary(chosen):
    result = dict(blocks=len(chosen["blocks"]), states=sum(map(len, chosen["blocks"].values())),
                  assets=len(chosen.get("assets", [])))
    if "definitions" in chosen:
        result["item_ranges"] = len(chosen["definitions"])
    if local := chosen.get("local_multipart"):
        result["local_multipart"] = len(local)
    return result


def pose_module(poses):
    # Store a palette per block and share identical selector/index/rotation maps between colors.
    # E.g. 48 differently colored devices have one 24-state transform, not 1,152 match arms.
    palettes, tables = defaultdict(list), {}
    for block, states in sorted(poses.items()):
        palette = tuple(dict.fromkeys(v[0] for v in states.values()))
        shape = tuple((key, palette.index(model), x, y) for key, (model, x, y) in states.items())
        group = tables.setdefault(shape, len(tables))
        palettes[(group, palette)].append(block)
    lines = ["", "#[rustfmt::skip]", "pub(crate) fn pose(id: &str, properties: &str) -> Option<(&'static str, i16, i16)> {",
             "    let (table, palette): (u16, &[&'static str]) = match id {"]
    for (group, palette), blocks in palettes.items():
        ids = " |\n        ".join(f'"{k}"' for k in blocks)
        options = ", ".join(f'"{v}"' for v in palette)
        lines.append(f"        {ids} => ({group}, &[{options}]),")
    lines += ["        _ => return None,", "    };", "    let (index, x, y) = match (table, properties) {"]
    for shape, group in tables.items():
        for key, index, x, y in shape:
            lines.append(f'        ({group}, "{key}") => ({index}, {x}, {y}),')
    lines += ["        _ => return None,", "    };", "    Some((*palette.get(index)?, x, y))", "}"]
    return lines


def module(chosen):
    local = chosen.get("local_multipart", {})
    grouped = defaultdict(list)
    for block, states in chosen["blocks"].items():
        if block not in local and block not in chosen.get("poses", {}):
            grouped[tuple(states.items())].append(block)
    lines = ["// Generated by scripts/port_state_models.py from reviewed blockstates."]
    if grouped:
        lines.extend(["#[rustfmt::skip]",
                      "pub(crate) fn model(id: &str, properties: &str) -> Option<&'static str> {",
                      "    Some(match id {"])
        for states, ids in grouped.items():
            keys = " |\n        ".join(f'"{key}"' for key in ids)
            lines.append(f"        {keys} => match properties {{")
            lines.extend(f'            "{key}" => "{model}",' for key, model in states)
            lines.extend(["            _ => return None,", "        },"])
        lines.extend(["        _ => return None,", "    })", "}"])
    if poses := chosen.get("poses"):
        lines.extend(pose_module(poses))
    if local:
        lines.extend(["", "pub(crate) fn local_multipart_model(id: &str) -> Option<&'static str> {",
                      "    Some(match id {"])
        lines.extend(f'        "{block}" => "{fallback}",' for block, fallback in sorted(local.items()))
        lines.extend(["        _ => return None,", "    })", "}", "",
                      "pub(crate) fn register_local_multipart(",
                      "    content: moddedmc_api::content::Content,",
                      "    registry: &mut moddedmc_api::Registry<'_>,",
                      ") -> Result<(), moddedmc_api::RegistrationError> {"])
        lines.extend(f'    content.set_multipart_model(registry, "{block}")?;' for block in sorted(local))
        lines.extend(["    Ok(())", "}"])
    for axis, (kind, members) in sorted(chosen.get("domains", {}).items()):
        lines.append("")
        if kind == "numeric":
            values = ", ".join(str(value) for value, _ in members)
            declaration = f"    pub(crate) const VALUES: [u8; {len(members)}] = [{values}];"
            lines.append(f"pub(crate) mod {axis}_domain {{")
            if len(declaration) > 100:
                lines.append("    #[rustfmt::skip]")
            lines.extend([declaration, "",
                          "    pub(crate) const fn property(value: u8) -> Option<&'static str> {",
                          "        Some(match value {"])
            lines.extend(f'            {value} => "{key}",' for value, key in members)
            lines.extend(["            _ => return None,", "        })", "    }", "}"])
        else:
            name = axis.title().replace("_", "")
            values = ", ".join(f"Self::{variant}" for variant, _ in members)
            lines.extend(["#[derive(Clone, Copy, Debug, Eq, PartialEq)]", f"pub(crate) enum {name} {{"])
            lines.extend(f"    {variant}," for variant, _ in members)
            lines.extend(["}", "", f"impl {name} {{"])
            declaration = f"    pub(crate) const ALL: [Self; {len(members)}] = "
            if len(declaration) + len(values) + 3 <= 100:
                lines.append(f"{declaration}[{values}];")
            else:
                lines.append(f"{declaration}[")
                lines.extend(f"        Self::{variant}," for variant, _ in members)
                lines.append("    ];")
            lines.extend(["", "    pub(crate) const fn property(self) -> &'static str {", "        match self {"])
            lines.extend(f'            Self::{variant} => "{key}",' for variant, key in members)
            lines.extend(["        }", "    }", "}"])
    lines.extend(native_pose_row_lines(chosen.get("native_pose_rows", {})))
    return ("\n".join(lines) + "\n").encode()


PARTS_MODULE = "src/release_display_parts.rs"
_PARTIAL_CLASS = "dev/engine_room/flywheel/lib/model/baked/PartialModel"
_LOCATION_CLASS = "net/minecraft/resources/ResourceLocation"
_TEXT = "Ljava/lang/String;"
_LOCATION = f"L{_LOCATION_CLASS};"
_PARTIAL = f"L{_PARTIAL_CLASS};"
_LOCATION_PAIR = f"({_TEXT}{_TEXT})"
_ID_FACTORY = ("INVOKESTATIC", _LOCATION_CLASS, "fromNamespaceAndPath", _LOCATION_PAIR + _LOCATION)
_PARTIAL_OF = ("INVOKESTATIC", _PARTIAL_CLASS, "of", f"({_LOCATION}){_PARTIAL}")


def literal_namespace(methods, helper):
    """Take only an unchanged string literal passed to a Minecraft resource ID."""
    if helper[2] != f"({_TEXT}){_LOCATION}":
        return None
    body = methods.get(helper, ())
    if len(body) == 5 and body[2:] == [("LOAD", "0"), _ID_FACTORY, ("ARETURN",)]:
        literal = body[1]
    elif (len(body) == 7 and body[1:3] == [("NEW", _LOCATION_CLASS), ("DUP",)]
          and body[4:] == [("LOAD", "0"), ("INVOKESPECIAL", _LOCATION_CLASS, "<init>", _LOCATION_PAIR + "V"),
                          ("ARETURN",)]):
        literal = body[3]
    else:
        return None
    return literal[1] if body[0] == ("STATIC",) and literal[0] == "STRING" else None


def literal_partial(methods, owner, field):
    """Follow one pure name helper into an exact shipped PartialModel allocation."""
    init = methods.get((owner, "<clinit>", "()V"), ())
    fields = methods.get((owner, "<fields>", "-"), ())
    put = ("PUTSTATIC", owner, field, _PARTIAL)
    error = ValueError(f"{owner}.{field}: unverified partial model")
    if (("STATIC", field, _PARTIAL) not in fields or init.count(put) != 1
            or not init or init[0] != ("STATIC",) or init[-1] != ("RETURN",)):
        raise error
    at = init.index(put)
    # This assignment precedes conditional work; later loops must not reenter it.
    # Decoder switch targets are incomplete, so unmatched switch forms are refused.
    branch = ("IF", "GOTO", "JSR", "TABLESWITCH", "LOOKUPSWITCH")
    if (at < 3 or any(op[0].startswith(branch) or op[0].endswith("RETURN") or op[0] in ("RET", "ATHROW")
                      for op in init[1:at])
            or any(op[0] == "RET" or (op[0].startswith(branch) and (len(op) != 2 or not op[1].isdigit() or int(op[1]) < at))
                   for op in init[at + 1:])):
        raise error
    literal, call = init[at - 2:at]
    if literal[0] != "STRING" or call[0] != "INVOKESTATIC" or call[3] != f"({_TEXT}){_PARTIAL}":
        raise error
    fn = methods.get(call[1:], ())
    if len(fn) not in (6, 7) or fn[0] != ("STATIC",) or fn[-2:] != [_PARTIAL_OF, ("ARETURN",)]:
        raise error
    if fn[-3] == _ID_FACTORY and len(fn) == 7 and fn[1][0] == "STRING":
        namespace, path_ops = fn[1][1], fn[2:4]
    elif len(fn) == 6 and fn[-3][0] == "INVOKESTATIC":
        namespace, path_ops = literal_namespace(methods, fn[-3][1:]), fn[1:3]
    else:
        raise error
    if (not namespace or path_ops[0] != ("LOAD", "0") or path_ops[1][0] != "CONCAT"
            or path_ops[1][1].count("$") != 1):
        raise error
    model = namespace + ":" + path_ops[1][1].replace("$", literal[1])
    if not valid_id(model):
        raise error
    return model


_LERP = "net/createmod/catnip/animation/LerpedFloat"
_CHASER = _LERP + "$Chaser"
_TRANSLATE = ("INVOKEINTERFACE", "net/createmod/catnip/render/SuperByteBuffer", "translate",
              "(FFF)Ldev/engine_room/flywheel/lib/transform/Translate;")


def _motion_number(op, kind, low, high):
    if len(op) != 2 or op[0] != kind:
        raise ValueError("expected a literal animation operand")
    value = int(op[1]) if kind == "INT" else float(op[1])
    if not math.isfinite(value) or not low <= value <= high:
        raise ValueError("animation operand outside reviewed bounds")
    return value


def collar_motion(methods, controller, renderer, movement):
    """Decode a whole stationary formula and paired, bounded actor chases."""
    error = ValueError("unverified portable collar motion")
    lerp = f"L{_LERP};"
    distance = ("GETFIELD", controller, "distance", "F")
    connected = methods.get((controller, "isConnected", "()Z"), [])
    get_timer = ("GETFIELD", controller, "transferTimer", "I")
    if (len(connected) != 19 or connected[:7] != [
            ("INSTANCE",), ("LOAD", "0"),
            ("INVOKEVIRTUAL", controller, "getTransferTimeout", "()Ljava/lang/Integer;"),
            ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"), ("STORE", "1"),
            ("LOAD", "0"), get_timer]
            or connected[8:12] != [("IF_ICMPLT", "16"), ("LOAD", "0"), get_timer, ("LOAD", "1")]
            or connected[13:] != [("IADD",), ("IF_ICMPGT", "16"), ("INT", "1"),
                                  ("GOTO", "17"), ("INT", "0"), ("IRETURN",)]
            or connected[7] != connected[12]):
        raise error
    ramp = _motion_number(connected[7], "INT", 1, 32)
    ext = methods.get((controller, "getExtensionDistance", "(F)F"), [])
    if (len(ext) != 16 or ext[:6] != [
            ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", controller, "connectionAnimation", lerp),
            ("LOAD", "1"), ("INVOKEVIRTUAL", _LERP, "getValue", "(F)F"), ("F2D",)]
            or ext[7:12] != [("INVOKESTATIC", "java/lang/Math", "pow", "(DD)D"), ("LOAD", "0"),
                              distance, ("F2D",), ("DMUL",)]
            or ext[13:] != [("DDIV",), ("D2F",), ("FRETURN",)]):
        raise error
    exponent = _motion_number(ext[6], "DOUBLE", 0.25, 4.0)
    divisor = _motion_number(ext[12], "DOUBLE", 0.25, 8.0)

    chase = ("INVOKEVIRTUAL", _LERP, "chase", f"(DDL{_CHASER};){lerp}")
    linear = ("GETSTATIC", _CHASER, "LINEAR", f"L{_CHASER};")
    calls = [(name, body[i - 6:i + 2]) for (owner, name, _), body in methods.items()
             if owner == movement for i, op in enumerate(body) if op == chase and i >= 6]
    if len(calls) != 2 or {name for name, _ in calls} != {"findInterface", "reset"}:
        raise error
    chase_find, chase_reset = (dict(calls)[key] for key in ("findInterface", "reset"))
    if (len(chase_find) != 8 or len(chase_reset) != 8
            or chase_find[:4] != [("INVOKEVIRTUAL", controller, "getConnectionDistance", "()F"),
                                   ("FLOAT", str(divisor)), ("FDIV",), ("F2D",)]
            or chase_find[4:] != chase_reset[4:] or chase_find[5:] != [linear, chase, ("POP",)]
            or chase_reset[3] != ("DOUBLE", "0.0") or chase_reset[2][:3] != (
                "INVOKESTATIC", movement, "getAnimation")):
        raise error
    step = _motion_number(chase_find[4], "DOUBLE", 0.015625, 2.0)

    render = [body for (owner, name, desc), body in methods.items()
              if owner == renderer and name == "render" and desc.startswith(
                  "(Lnet/minecraft/world/level/block/state/BlockState;ZF")]
    if len(render) != 1:
        raise error
    calls = [render[0][i - 8:i + 2] for i, op in enumerate(render[0]) if op == _TRANSLATE and i >= 8]
    if (len(calls) != 2 or calls[0][:3] != [("LOAD", "5"), ("FLOAT", "0.0"), ("LOAD", "2")]
            or calls[0][4:5] != [("FMUL",)] or calls[0][6:] != [
                ("FADD",), ("FLOAT", "0.0"), _TRANSLATE, ("POP",)]
            or calls[1][-6:] != [("LOAD", "6"), ("FLOAT", "0.0"), ("LOAD", "2"),
                                  ("FLOAT", "0.0"), _TRANSLATE, ("POP",)]):
        raise error
    scale = _motion_number(calls[0][3], "FLOAT", 0.0, 2.0)
    offset = _motion_number(calls[0][5], "FLOAT", 0.0, 2.0)
    return dict(ramp=ramp, exponent=exponent, divisor=divisor, step=step, scale=scale, offset=offset)



def client_attachment_key(key):
    # A client-only alias is a resource path, not a generated Rust identifier.
    # Preserve the existing native descriptor path exactly, never allow dot
    # segments or arbitrary unbounded names.
    return (isinstance(key, str) and len(key) <= 160
            and bool(re.fullmatch(r"[a-z][a-z0-9_]{0,63}(?:/[a-z][a-z0-9_]{0,63}){0,3}", key)))


def dependency_partial_policy(raw, namespace):
    from port_classfile import method_descriptor
    if (not isinstance(raw, dict)
            or raw.keys() != {"file", "sha256", "namespace", "owner", "consumer", "methods"}
            or not isinstance(raw["namespace"], str) or raw["namespace"] == namespace
            or not valid_id(raw["namespace"] + ":x")
            or any(not isinstance(raw[k], str) or not re.fullmatch(r"[\w$]+(?:/[\w$]+)+", raw[k], re.ASCII)
                   for k in ("owner", "consumer"))
            or not isinstance(raw["methods"], list) or not 1 <= len(raw["methods"]) <= 8
            or any(not isinstance(row, list) or len(row) != 2
                   or any(not isinstance(v, str) for v in row)
                   or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", row[0]) for row in raw["methods"])):
        raise ValueError("expected one reviewed client renderer and separately pinned partial dependency")
    keys = [tuple(row) for row in raw["methods"]]
    if len(set(keys)) != len(keys):
        raise ValueError("duplicate selected client renderer method")
    if any(method_descriptor(descriptor) is None for _, descriptor in keys):
        raise ValueError("invalid selected client renderer method descriptor")
    return raw


def selected_literal_partial(index, owner, field):
    """Read only the exact selected partial initializer and its pure helpers."""
    methods = index.tables["--tables"]
    index.add([owner])
    init = methods.get((owner, "<clinit>", "()V"), ())
    selected = {owner}
    stores = [i for i, op in enumerate(init) if op == ("PUTSTATIC", owner, field, _PARTIAL)]
    if len(stores) == 1 and stores[0] > 1:
        source = init[stores[0] - 1]
        if source[0] == "INVOKESTATIC":
            index.add([source[1]])
            selected.add(source[1])
            fn = methods.get(source[1:], ())
            if len(fn) == 6 and fn[-3][0] == "INVOKESTATIC":
                index.add([fn[-3][1]])
                selected.add(fn[-3][1])
    return literal_partial(methods, owner, field), selected


def partial_dependency_source(jar, raw, namespace, primary_index, stack, sources):
    """One explicit hashed sibling plus the actual primary renderer field references."""
    from port_factory_receivers import ClassIndex
    from port_probe import java_ids
    rule = dependency_partial_policy(raw, namespace)
    path = sibling_release_path(jar, rule["file"], rule["sha256"])
    if path not in sources:
        if len(sources) >= 4:
            raise ValueError("too many distinct display partial dependencies")
        release = Release.members(path)
        if release.sha256 != rule["sha256"] or java_ids(path) != {rule["namespace"]}:
            raise ValueError("display partial dependency release or namespace changed")
        archive = stack.enter_context(zipfile.ZipFile(path))
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        sources[path] = release, archive, index, rule["namespace"]
    release, archive, index, source_namespace = sources[path]
    if release.sha256 != rule["sha256"] or source_namespace != rule["namespace"]:
        raise ValueError("conflicting display partial dependency pin")
    primary_index.require([rule["consumer"]])
    methods = primary_index.tables["--tables"]
    bodies = [methods.get((rule["consumer"], *row), []) for row in rule["methods"]]
    if any(not body or body[0] not in {("STATIC",), ("INSTANCE",)} for body in bodies):
        raise ValueError("missing exact primary partial consumer method")
    refs = {op[2] for body in bodies for op in body
            if len(op) == 4 and op[:2] == ("GETSTATIC", rule["owner"]) and op[3] == _PARTIAL}
    return release, archive, index, rule["owner"], source_namespace, refs


def select_partials(jar, policy, *, expected=None):
    from port_factory_receivers import ClassIndex
    if (not isinstance(policy, dict) or not {"namespace", "owner", "groups"} <= policy.keys() <= {"namespace", "owner", "groups", "collar", "archive"}
            or not isinstance(policy["namespace"], str) or not valid_id(policy["namespace"] + ":x")
            or not isinstance(policy["owner"], str) or not re.fullmatch(r"[\w$/]+", policy["owner"], re.ASCII)
            or not isinstance(policy["groups"], dict) or not 1 <= len(policy["groups"]) <= 32):
        raise ValueError("expected reviewed display partial groups")
    release = Release.members(jar)
    if expected is not None and release.sha256 != expected:
        raise ValueError("release changed during display partial selection")
    if pin := policy.get("archive"):
        if (not isinstance(pin, dict) or pin !=
                {"file": Path(jar).name, "sha256": release.sha256}):
            raise ValueError("display partial archive differs from the reviewed source")
    ns, owner, groups = (policy[k] for k in ("namespace", "owner", "groups"))
    chosen, dependencies = {}, {}
    with ExitStack() as stack:
        archive = stack.enter_context(zipfile.ZipFile(jar))
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add([owner])
        methods = index.tables["--tables"]
        motion, motion_groups = None, set()
        if "collar" in policy:
            source = policy["collar"]
            owners = {"controller", "renderer", "movement"}
            if (not isinstance(source, dict) or not owners <= source.keys() <= owners | {"groups"}
                    or any(not isinstance(source[key], str) or not re.fullmatch(r"[\w$/]+", source[key], re.ASCII)
                           for key in owners)):
                raise ValueError("expected a reviewed portable collar controller, renderer and movement")
            # Earlier receipts intentionally attached the one collar to all
            # declared groups. A mixed model owner must explicitly identify
            # the groups that use that source, not infer it from role names.
            if "groups" in source:
                declared = source["groups"]
                if (not isinstance(declared, list) or not 1 <= len(declared) <= len(groups)
                        or any(not isinstance(name, str) or name not in groups for name in declared)
                        or len(set(declared)) != len(declared)):
                    raise ValueError("expected distinct reviewed portable collar groups")
                motion_groups = set(declared)
            else:
                motion_groups = set(groups)
            classes = {key: source[key] for key in owners}
            index.add(sorted(classes.values()))
            motion = collar_motion(methods, **classes)
        primary_classes = None
        for name, spec in sorted(groups.items()):
            if (not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,79}", name)
                    or name in {"super", "self", "type", "mod", "use", "fn"}
                    or not isinstance(spec, dict) or not {"mode", "fields"} <= spec.keys() <= {"mode", "fields", "dependency", "aliases"}
                    or spec["mode"] not in ("renderer", "provider", "attachments", "client_attachments")
                    or ("dependency" in spec and spec["mode"] not in {"attachments", "client_attachments"})
                    or ("aliases" in spec and spec["mode"] != "attachments")
                    or not isinstance(spec["fields"], dict)
                    or not 1 <= len(spec["fields"]) <= 32):
                raise ValueError("expected a bounded display partial group")
            mapped = spec.get("aliases")
            if "aliases" in spec and (not isinstance(mapped, dict) or mapped.keys() != spec["fields"].keys()
                    or any(not client_attachment_key(path) for path in mapped.values())
                    or len(set(mapped.values())) != len(mapped)):
                raise ValueError(f"{name}: expected distinct mapped attachment aliases for every selected role")
            if spec["mode"] == "provider" and spec["fields"].keys() != {"middle", "middle_powered", "top"}:
                raise ValueError(f"{name}: generic portable provider requires its three actual moving parts")
            if (spec["mode"] not in {"attachments", "client_attachments"}
                    and ("assets", f"assets/{ns}/blockstates/{name}.json") not in release.hashes):
                raise ValueError(f"{ns}:{name}: no blockstate in the pinned release")
            parts = {}
            source_release, source_archive, source_index, source_owner, source_namespace = (
                release, archive, index, owner, ns)
            references = None
            if "dependency" in spec:
                source_release, source_archive, source_index, source_owner, source_namespace, references = (
                    partial_dependency_source(jar, spec["dependency"], ns, index, stack, dependencies))
                if primary_classes is None:
                    primary_classes = {
                        (path.split("/", 3)[-1] if path.startswith("META-INF/versions/") else path)[:-6]
                        for kind, path in release.hashes if kind == "class" and path.endswith(".class")
                    }
            for key, field in sorted(spec["fields"].items()):
                valid_key = (client_attachment_key(key) if spec["mode"] == "client_attachments"
                             else isinstance(key, str) and re.fullmatch(r"[a-z][a-z0-9_]{0,63}", key))
                if (not valid_key or key == "block" or not isinstance(field, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]+", field)):
                    raise ValueError(f"{name}: invalid display partial field")
                if references is not None and field not in references:
                    raise ValueError(f"{name}/{key}: no actual primary renderer reference to dependency partial")
                model, selected = selected_literal_partial(source_index, source_owner, field)
                if references is not None and selected & primary_classes:
                    raise ValueError(f"{name}/{key}: primary release shadows a selected dependency partial owner")
                if not model.startswith(source_namespace + ":"):
                    raise ValueError(f"{name}/{key}: partial model namespace changed")
                path = f"assets/{source_namespace}/models/{model.split(':', 1)[1]}.json"
                if references is not None and ("assets", path) in release.hashes:
                    raise ValueError(f"{path}: primary release shadows a selected dependency model")
                digest = source_release.hashes.get(("assets", path))
                if not digest or hashlib.sha256(source_archive.read(path)).hexdigest() != digest:
                    raise ValueError(f"{path}: partial has no exact shipped model")
                parts[key] = model
            chosen[ns + ":" + name] = dict(mode=spec["mode"], parts=parts)
            if mapped is not None:
                chosen[ns + ":" + name]["aliases"] = dict(mapped)
            if name in motion_groups:
                if (spec["mode"] in {"attachments", "client_attachments"}
                        or parts.keys() != {"middle", "middle_powered", "top"}):
                    raise ValueError("animation requires exactly the three portable collar parts in a non-attachment group")
                chosen[ns + ":" + name]["motion"] = motion
        for path, (dependency, _, _, _) in dependencies.items():
            with open(path, "rb") as source:
                if hashlib.file_digest(source, "sha256").hexdigest() != dependency.sha256:
                    raise ValueError("display partial dependency changed during selection")
    return chosen


def partial_models_module(chosen):
    lines = ["// Generated by scripts/port_state_models.py from released Flywheel model declarations."]
    for block, binding in sorted(chosen.items()):
        # These aliases are consumed by the stock-client display catalog, not Rust.
        if binding["mode"] == "client_attachments":
            continue
        ns, group = block.split(":", 1)
        lines += ["", f"pub(crate) mod {group} {{"]
        if binding["mode"] != "attachments":
            lines.append(f'    pub(crate) const BLOCK: &str = "{block}";')
        if binding["mode"] != "provider":
            for role in sorted(binding["parts"]):
                prefix = "" if binding["mode"] == "attachments" else group + "/"
                path = binding.get("aliases", {}).get(role, prefix + role)
                alias = f"{ns}:moddedmc/parts/{path}"
                append = f'    pub(crate) const {role.upper()}: &str = "{alias}";'
                if len(append) > 100:
                    lines += [f"    pub(crate) const {role.upper()}: &str =", f'        "{alias}";']
                else:
                    lines.append(append)
        if motion := binding.get("motion"):
            lines.extend(["    pub(crate) const MOTION: moddedmc_api::services::create_mounted_energy::CollarProfile =",
                          "        moddedmc_api::services::create_mounted_energy::CollarProfile {"])
            lines.extend(f"            {key}: {value}," for key, value in motion.items())
            lines.append("        };")
        lines.append("}")
    return ("\n".join(lines) + "\n").encode()


def partial_aliases(chosen):
    selected = {}
    for qualified, binding in sorted(chosen.items()):
        group = qualified.split(":", 1)[1]
        for part, model in binding["parts"].items():
            default = part if binding["mode"] in {"attachments", "client_attachments"} else f"{group}/{part}"
            key = binding.get("aliases", {}).get(part, default)
            if key in selected:
                raise ValueError(f"{key}: one owner per display alias")
            selected[key] = model
    return selected


def partial_projection(raw, keys):
    # A module owns only its selected aliases, not the addition of another renderer.
    descriptor = decode(raw, "display_parts.json")[0]
    if not isinstance(descriptor, dict):
        raise ValueError("expected display-part JSON object")
    return json.dumps({key: descriptor.get(key) for key in sorted(keys)}, ensure_ascii=False).encode()


def partial_descriptor(raw, chosen):
    # Rewrite only selected aliases, not hand-authored other models or OBJ parts.
    previous = decode(raw, "display_parts.json")[0]
    if not isinstance(previous, dict):
        raise ValueError("expected display-part JSON object")
    current = dict(previous)
    for key, model in partial_aliases(chosen).items():
        if key in previous and not isinstance(previous[key], str):
            raise ValueError(f"{key}: cannot overwrite a custom display descriptor")
        current[key] = model
    return (json.dumps(current, indent=2, ensure_ascii=False) + "\n").encode() if current != previous else raw


def partial_products(jar, policy, port, *, expected=None):
    chosen = select_partials(jar, policy, expected=expected)
    descriptor = f"resources/assets/{policy['namespace']}/moddedmc/display_parts.json"
    p = safe_path(Path(port) / descriptor)
    raw = p.read_bytes().replace(b"\r\n", b"\n") if p.exists() else b"{}\n"
    return chosen, {descriptor: partial_descriptor(raw, chosen)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--select", action="append", help="inspect a block ID or family, e.g. 'demo:*lamp'")
    target.add_argument("--port", type=Path, help=f"existing port with {RULES}")
    parser.add_argument("--item-range", nargs=3, metavar=("KEY", "CAPACITY_INDEX", "EMPTY"),
                        help="suggest item rules for a reviewed saved-amount property")
    parser.add_argument("--range-class", action="append", help="reviewed Java binary name, repeat for helpers")
    parser.add_argument("--parts", action="store_true", help="generate reviewed literal display parts instead of blockstates")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a reviewed module without overwriting edits")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        if args.parts:
            if not args.port or args.item_range or args.range_class:
                parser.error("--parts requires --port without item-range selects")
            rules = safe_path(args.port / "parts-rules.json")
            chosen, assets = partial_products(args.jar, decode(rules.read_bytes(), rules)[0], args.port)
            files = {args.port / PARTS_MODULE: partial_models_module(chosen)}
            files.update((args.port / name, data) for name, data in assets.items())
            changes = changed_files(files, {}, args.write)
            if args.write:
                write_files(changes)
            print(json.dumps(dict(groups=len(chosen), partials=sum(len(v["parts"]) for v in chosen.values()),
                                  changed=bool(changes)), sort_keys=True))
            return int(args.check and bool(changes))
        spec = None
        if args.item_range or args.range_class:
            if not (args.select and args.item_range and args.range_class):
                parser.error("use --select, --item-range and --range-class together")
            key, index, empty = args.item_range
            spec = key, int(index), float(empty), args.range_class
        if args.select:
            if args.write or args.check:
                parser.error("--select only inspects blockstates, use --port to write or check")
            result = scan(args.jar, args.select, suggest_range=spec)
            print(json.dumps(dict(sha256=result["sha256"], rules=result["rules"], review=result["review"],
                                  blocks=len(result["blocks"]), states=sum(map(len, result["blocks"].values()))),
                             sort_keys=True))
            return int(bool(result["review"]))
        rules = safe_path(args.port / RULES)
        chosen = select(args.jar, decode(rules.read_bytes(), rules)[0])
        files = {args.port / OUTPUT: module(chosen)}
        files.update((args.port / name, raw) for name, raw in chosen.get("definitions", {}).items())
        files.update((args.port / name, raw) for name, raw in chosen.get("model_fallbacks", {}).items())
        changes = changed_files(files, {}, args.write)
        if args.write:
            write_files(changes)
        print(json.dumps(dict(summary(chosen), sha256=chosen["sha256"], changed=bool(changes)), sort_keys=True))
        return int(args.check and bool(changes))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
