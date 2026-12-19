"""Bind exact release blockstate selectors to models in a reviewed native port."""

import argparse
import json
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
    patterns, ranges, domains = {}, {}, {}
    for pattern, value in policy.items():
        if isinstance(value, dict) and "states" in value and value.keys() <= {"states", "item_range", "domain"}:
            if "domain" in value:
                domains[pattern] = value["domain"]
            if "item_range" in value:
                ranges[pattern] = (value["states"], value["item_range"])
            value = value["states"]
        if not isinstance(value, list) or not all(isinstance(k, str) for k in value):
            raise ValueError(f"{pattern}: expected reviewed state selectors")
        patterns[pattern] = value
    chosen = scan(jar, patterns, expected, ranges=ranges)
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
    return chosen


def check_update(old, new):
    changed = old["blocks"].keys() ^ new["blocks"].keys()
    if changed:
        raise ValueError(f"{min(changed)}: review changed native block membership")


def compare(expected, registered):
    """Check each release selector on every native state that carries its axis."""
    missing, wrong, extra, failed = [], [], [], set()
    total = matched = 0
    for block, selectors in sorted(expected.items()):
        prop = next(iter(selectors)).partition("=")[0]
        unseen = set(selectors)
        total += len(selectors)
        for properties, model in registered.get(block, []):
            label = ",".join(f"{k}={v}" for k, v in sorted(properties.items()))
            state = f"{block}[{label}]"
            if prop and prop not in properties:
                # Older saves may still use an independent native selector.
                extra.append(state)
                continue
            selector = f"{prop}={properties[prop]}" if prop else ""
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
    return result


def module(chosen):
    grouped = defaultdict(list)
    for block, states in chosen["blocks"].items():
        grouped[tuple(states.items())].append(block)
    lines = ["// Generated by scripts/port_state_models.py from reviewed blockstates.",
             "#[rustfmt::skip]",
             "pub(crate) fn model(id: &str, properties: &str) -> Option<&'static str> {",
             "    Some(match id {"]
    for states, ids in grouped.items():
        keys = " |\n        ".join(f'"{key}"' for key in ids)
        lines.append(f"        {keys} => match properties {{")
        lines.extend(f'            "{key}" => "{model}",' for key, model in states)
        lines.extend(["            _ => return None,", "        },"])
    lines.extend(["        _ => return None,", "    })", "}"])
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
        changes = changed_files(files, {}, args.write)
        if args.write:
            write_files(changes)
        print(json.dumps(dict(summary(chosen), sha256=chosen["sha256"], changed=bool(changes)), sort_keys=True))
        return int(args.check and bool(changes))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
