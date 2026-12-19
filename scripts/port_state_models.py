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
from fnmatch import fnmatchcase
from pathlib import Path

import port_art
import port_item_ranges
from port_jar import Release, changed_files, decode, safe_path, write_files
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


def scan(jar, patterns, expected=None, *, ranges=None, suggest_range=None):
    """Suggest compact rules for uniform families. Keep refusals tied to their block IDs."""
    if not patterns or len(patterns) > 256:
        raise ValueError("select between 1 and 256 block families")
    families = {}
    for pattern in patterns:
        if (not isinstance(pattern, str) or not valid_id(pattern.replace("*", "x"))
                or "*" in pattern.split(":")[0] or pattern.count("*") > 1 or pattern in families):
            raise ValueError(f"invalid or repeated block pattern {pattern!r}")
        families[pattern] = []
    blocks, review, items = {}, {}, {}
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
        families[matches[0]].append(key)
        try:
            blocks[key] = selectors(decode(raw, name)[0])
        except ValueError as error:
            review[key] = str(error)

    release = Release(jar, visit, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during block model analysis")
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
    return result


# Vanilla quarter-turn blockstate rotations operate about the block center.
_FACES = {
    "down": ((0, -1, 0), (1, 0, 0), (0, 0, -1)),
    "up": ((0, 1, 0), (1, 0, 0), (0, 0, 1)),
    "north": ((0, 0, -1), (-1, 0, 0), (0, -1, 0)),
    "south": ((0, 0, 1), (1, 0, 0), (0, -1, 0)),
    "west": ((-1, 0, 0), (0, 0, 1), (0, -1, 0)),
    "east": ((1, 0, 0), (0, 0, -1), (0, -1, 0)),
}
_NORMALS = {normal: name for name, (normal, _, _) in _FACES.items()}
_PROPERTIES = re.compile(r"[a-z0-9_]{1,40}")
_CHOICE = re.compile(r"[a-z0-9_-]{1,40}")


def _turn(vector, x_turns, y_turns):
    a, b, c = vector
    for _ in range(x_turns):
        b, c = c, -b
    for _ in range(y_turns):
        a, c = -c, a
    return a, b, c


def _numbers(value, width, limit=64):
    return (isinstance(value, list) and len(value) == width
            and all(type(v) in (int, float) and -limit <= v <= limit for v in value))


def _default_uv(face, lo, hi):
    x, y, z = lo
    a, b, c = hi
    return {
        "down": [x, 16 - c, a, 16 - z], "up": [x, z, a, c],
        "north": [16 - a, 16 - b, 16 - x, 16 - y], "south": [x, 16 - b, a, 16 - y],
        "west": [z, 16 - b, c, 16 - y], "east": [16 - c, 16 - b, 16 - z, 16 - y],
    }[face]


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
    if isinstance(apply, list) and len(apply) == 1:
        apply, = apply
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
    if model == "minecraft:block/block":
        return {}, None, True
    ns, path = model.split(":", 1)
    if ns != owner:
        raise ValueError(f"{model}: cross-namespace geometry is not embedded")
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
    if elements is not None and (not isinstance(elements, list) or len(elements) > 128):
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


def _element(raw, turns, bind):
    if (not isinstance(raw, dict)
            or not {"from", "to", "faces"} <= raw.keys() <= {"name", "from", "to", "faces", "rotation", "shade", "light_emission"}
            or not _numbers(raw["from"], 3) or not _numbers(raw["to"], 3)
            or any(a > b for a, b in zip(raw["from"], raw["to"], strict=True))
            or not isinstance(raw["faces"], dict) or not raw["faces"] or not raw["faces"].keys() <= _FACES.keys()):
        raise ValueError("invalid multipart element")
    if "rotation" in raw:
        info = raw["rotation"]
        if (not isinstance(info, dict) or info.keys() - {"angle", "axis", "origin", "rescale"}
                or info.get("axis") not in ("x", "y", "z") or type(info.get("angle")) not in (int, float)
                or info["angle"] != 0 or not _numbers(info.get("origin"), 3)):
            raise ValueError("angled multipart elements require manual review")
    out = {}
    for field in ("shade", "light_emission"):
        if field in raw:
            expected = bool if field == "shade" else int
            if type(raw[field]) is not expected or (field == "light_emission" and not 0 <= raw[field] <= 15):
                raise ValueError(f"invalid {field}")
            out[field] = raw[field]
    lo, hi = raw["from"], raw["to"]
    a, b = [tuple(v + 8 for v in _turn([q - 8 for q in p], *turns)) for p in (lo, hi)]
    out["from"] = list(map(min, zip(a, b, strict=True)))
    out["to"] = list(map(max, zip(a, b, strict=True)))
    out["faces"] = {}
    for name, raw_face in raw["faces"].items():
        if (not isinstance(raw_face, dict) or "texture" not in raw_face
                or raw_face.keys() - {"texture", "rotation", "uv", "cullface", "tintindex"}):
            raise ValueError("unsupported multipart face")
        normal, u, _ = _FACES[name]
        moved = _NORMALS[_turn(normal, *turns)]
        _, target_u, target_v = _FACES[moved]
        orientation = (target_u, target_v, tuple(-v for v in target_u), tuple(-v for v in target_v))
        angle = raw_face.get("rotation", 0)
        uv = raw_face.get("uv", _default_uv(name, lo, hi))
        if type(angle) is not int or angle not in (0, 90, 180, 270) or not _numbers(uv, 4):
            raise ValueError("invalid face texture coordinates or orientation")
        face = {"texture": bind(raw_face["texture"]), "uv": uv}
        angle = (angle + 90 * orientation.index(_turn(u, *turns))) % 360
        if angle:
            face["rotation"] = angle
        if "cullface" in raw_face:
            cull = raw_face["cullface"]
            if not isinstance(cull, str) or cull not in _FACES:
                raise ValueError("invalid multipart cullface")
            face["cullface"] = _NORMALS[_turn(_FACES[cull][0], *turns)]
        if "tintindex" in raw_face:
            if type(raw_face["tintindex"]) is not int or not -1 <= raw_face["tintindex"] <= 15:
                raise ValueError("invalid layer tint index")
            face["tintindex"] = raw_face["tintindex"]
        out["faces"][moved] = face
    return out


def bake_states(jar, source, expected=None):
    """Generate vanilla-style static models for explicitly bounded, exact release layers."""
    axes, layouts, local, extensions = {}, {}, {}, {}
    for block, policy in source.items():
        if not isinstance(policy, dict) or not {"axes"} <= policy.keys() <= {"axes", "bits", "path", "local", "native"}:
            raise ValueError(f"{block}: multipart needs axes and optional reviewed mask layout")
        axes[block] = _axes(policy["axes"])
        if "native" in policy:
            domain = dict(axes[block])
            extras = _axes(policy["native"])
            if any(axis not in domain or set(values).intersection(domain[axis]) for axis, values in extras):
                raise ValueError(f"{block}: native extensions overlap or do not name release properties")
            extensions[block] = dict(extras)
        bits = policy.get("bits")
        template = policy.get("path")
        if "local" in policy:
            local_model = policy["local"]
            if (not valid_id(local_model) or not local_model.startswith("minecraft:block/")
                    or bits is not None or template is not None):
                raise ValueError(f"{block}: local multipart needs a vanilla fallback, not baked models")
            local[block] = local_model
        if bits is not None:
            if (not isinstance(bits, list) or len(bits) != len(axes[block])
                    or not all(isinstance(bit, str) for bit in bits)
                    or set(bits) != dict(axes[block]).keys()
                    or any(values != ["false", "true"] for _, values in axes[block])):
                raise ValueError(f"{block}: mask bits must bijectively name boolean source properties")
            if not re.fullmatch(r"[a-z][a-z0-9_]{0,39}", block.partition(":")[2]):
                raise ValueError(f"{block}: mask block ID needs a Rust-compatible name")
            if template is not None and (not isinstance(template, str) or not re.fullmatch(
                    r"block/(?:[a-z0-9_-]+/)*[a-z0-9_-]*\{mask(?::02x)?\}", template)):
                raise ValueError(f"{block}: invalid legacy model path")
            layouts[block] = bits, template
        elif template is not None:
            raise ValueError(f"{block}: a legacy model path requires an explicit bit layout")
    if len(axes) > 32 or not all(valid_id(block) and not block.startswith("minecraft:") for block in axes):
        raise ValueError("select at most 32 exact non-vanilla multipart blocks")
    release = Release(jar, normalize=False)
    if expected and expected != release.sha256:
        raise ValueError("release changed before multipart baking")
    outputs, blocks, masks = {}, {}, {}
    with zipfile.ZipFile(jar) as archive:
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
        def geometry(model, owner):
            return _geometry(model, read, owner)

        for block, props in sorted(axes.items()):
            ns, key = block.split(":", 1)
            name = f"assets/{ns}/blockstates/{key}.json"
            data = decode(read(name), name)[0]
            if (not isinstance(data, dict) or data.keys() != {"multipart"}
                    or not isinstance(data["multipart"], list) or not 1 <= len(data["multipart"]) <= 64):
                raise ValueError(f"{block}: expected a bounded multipart blockstate")
            rules = [_layer(part, props) for part in data["multipart"]]
            states = blocks[block] = {}
            seen = set()
            layout = layouts.get(block)
            if layout:
                masks[block] = {}
            combinations = itertools.product(*(values for _, values in props))
            for index, values in enumerate(combinations):
                key_values = {axis: value for (axis, _), value in zip(props, values, strict=True)}
                selector = ",".join(f"{axis}={value}" for axis, value in key_values.items())
                aliases, elements, shades, particle = {}, [], set(), None
                for i, (when, (model, x, y)) in enumerate(rules):
                    if not when.items() <= key_values.items():
                        continue
                    seen.add(i)
                    textures, raw, ambient = geometry(model, ns)
                    if not raw:
                        raise ValueError(f"{model}: no geometry to bake")
                    shades.add(ambient)

                    def bind(value):
                        sprite = _sprite(value, textures)
                        return "#" + aliases.setdefault(sprite, f"layer_{len(aliases)}")

                    if particle is None and "particle" in textures:
                        particle = bind("#particle")
                    try:
                        elements.extend(_element(el, (x, y), bind) for el in raw)
                    except ValueError as error:
                        raise ValueError(f"{model}: {error}") from error
                if not elements or len(elements) > 128 or len(shades) != 1:
                    raise ValueError(f"{block}[{selector}]: missing, excessive or inconsistent multipart geometry")
                textures = {alias: path for path, alias in aliases.items()}
                if particle is not None:
                    textures["particle"] = textures[particle[1:]]
                for sprite in aliases:
                    owner, texture = sprite.split(":", 1)
                    if owner == ns:
                        read(f"assets/{owner}/textures/{texture}.png")
                if block in local:
                    states[selector] = local[block]
                    continue
                model = f"block/moddedmc/release_layers/{key}/{index}"
                if layout:
                    bits, template = layout
                    mask = sum(1 << i for i, axis in enumerate(bits) if key_values[axis] == "true")
                    if template:
                        model = template.format(mask=mask)
                    masks[block][mask] = f"{ns}:{model}"
                resource = f"resources/assets/{ns}/models/{model}.json"
                if resource in outputs:
                    raise ValueError(f"{block}: generated model path collision {resource}")
                outputs[resource] = (json.dumps(
                    dict(ambientocclusion=shades.pop(), textures=textures, elements=elements),
                    separators=(",", ":"), sort_keys=True) + "\n").encode()
                states[selector] = f"{ns}:{model}"
            if len(seen) != len(rules):
                raise ValueError(f"{block}: read all release layers before generating this domain")
    return release.sha256, blocks, outputs, masks, local, extensions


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


def select(jar, policy, *, expected=None):
    if not isinstance(policy, dict):
        raise ValueError("expected block patterns and reviewed state keys")
    patterns, ranges, domains, multipart = {}, {}, {}, {}
    for pattern, value in policy.items():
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
    baked = bake_states(jar, multipart, expected) if multipart else None
    if patterns:
        chosen = scan(jar, patterns, baked[0] if baked else expected, ranges=ranges)
    elif baked:
        chosen = dict(sha256=baked[0], blocks={}, rules={}, review={})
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
    if baked:
        _, composite, files, masks, local, extensions = baked
        if composite.keys() & chosen["blocks"].keys():
            raise ValueError("a block cannot use both selector and multipart rules")
        chosen["blocks"] = dict(sorted({**chosen["blocks"], **composite}.items()))
        chosen["baked_models"] = files
        chosen["composite"] = composite
        chosen["masks"] = masks
        chosen["local_multipart"] = local
        chosen["native_extensions"] = extensions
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
    if "baked_models" in chosen:
        result["baked_models"] = len(chosen["baked_models"])
        if local := chosen.get("local_multipart"):
            result["local_multipart"] = len(local)
    return result


def module(chosen):
    composite = chosen.get("composite", {})
    masks = chosen.get("masks", {})
    local = chosen.get("local_multipart", {})
    grouped = defaultdict(list)
    for block, states in chosen["blocks"].items():
        if block not in composite:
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
    if composite.keys() - masks.keys() - local.keys():
        lines.extend(["", "#[rustfmt::skip]",
                      "pub(crate) fn multipart_model(id: &str, properties: &str) -> Option<&'static str> {",
                      "    let rows: &[(&str, &str)] = match id {"])
        for block, rows in sorted(composite.items()):
            if block not in masks and block not in local:
                lines.append(f'        "{block}" => &[')
                lines.extend(f'            ("{props}", "{model}"),' for props, model in rows.items())
                lines.append("        ],")
        lines.extend(["        _ => return None,", "    };",
                      "    rows.iter().find_map(|(selector, model)| {",
                      "        selector.split(',').all(|wanted| {",
                      "            let Some((property, _)) = wanted.split_once('=') else { return false; };",
                      "            let mut matching = properties.split(',').filter(|part| {",
                      "                part.split_once('=').is_some_and(|(name, _)| name == property)",
                      "            });",
                      "            matching.next() == Some(wanted) && matching.next().is_none()",
                      "        }).then_some(*model)",
                      "    })", "}"])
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
    getter_names = set()
    for block, models in sorted(masks.items()):
        name = block.split(":", 1)[1]
        if name in getter_names:
            raise ValueError(f"{block}: duplicate generated multipart mask getter")
        getter_names.add(name)
        lines.extend(["", "#[rustfmt::skip]",
                      f"pub(crate) fn {name}_model(mask: u8) -> Option<&'static str> {{",
                      f"    const MODELS: [&str; {len(models)}] = ["])
        lines.extend(f'        "{model}",' for _, model in sorted(models.items()))
        lines.extend(["    ];", "    MODELS.get(usize::from(mask)).copied()", "}"])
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
    return ("\n".join(lines) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--select", action="append", help="inspect a block ID or family, e.g. 'demo:*lamp'")
    target.add_argument("--port", type=Path, help=f"existing port with {RULES}")
    parser.add_argument("--item-range", nargs=3, metavar=("KEY", "CAPACITY_INDEX", "EMPTY"),
                        help="suggest item rules for a reviewed saved-amount property")
    parser.add_argument("--range-class", action="append", help="reviewed Java binary name, repeat for helpers")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a reviewed module without overwriting edits")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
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
        files.update((args.port / name, raw) for name, raw in chosen.get("baked_models", {}).items())
        changes = changed_files(files, {}, args.write)
        if args.write:
            write_files(changes)
        print(json.dumps(dict(summary(chosen), sha256=chosen["sha256"], changed=bool(changes)), sort_keys=True))
        return int(args.check and bool(changes))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
