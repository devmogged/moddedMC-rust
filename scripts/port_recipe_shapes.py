"""Recognize reviewed crafting inputs and generate selectors for native post-match finishers."""

import json

from port_crafting import item
from port_jar import CONDITIONS, resource_items

# These wrappers delegate grid matching to a vanilla recipe. Empty containers are
# valid samples. Double chests need extra components and do not have that property.
SHAPED = {
    "sophisticatedcore:upgrade_next_tier",
    "sophisticatedbackpacks:basic_backpack",
    "sophisticatedbackpacks:backpack_upgrade",
    "sophisticatedbackpacks:sleeping_upgrade",
    "sophisticatedstorage:storage_tier_upgrade",
    "sophisticatedstorage:shulker_box_from_chest",
}
SHAPELESS = {"sophisticatedstorage:storage_tier_upgrade_shapeless"}
SMITHING = {"sophisticatedbackpacks:smithing_backpack_upgrade"}
RECOLOR = "refinedstorage:recoloring"
STORAGE = "refinedstorage:storage_container_upgrade"
WRAPPED = SHAPED | SHAPELESS | SMITHING | {RECOLOR, STORAGE}
DYES = {"white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
        "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"}


def sample(value):
    """Return the input layout and base output for the release serializer."""
    kind = value["type"]
    fields = value.keys() - CONDITIONS - {"type", "result"}
    if kind in SHAPED and fields == {"key", "pattern"}:
        return dict(value, type="minecraft:crafting_shaped")
    if kind in SHAPELESS and fields == {"ingredients"}:
        return dict(value, type="minecraft:crafting_shapeless")
    if kind in SMITHING and fields == {"template", "base", "addition"}:
        return dict(value, type="minecraft:smithing_transform")
    if kind == RECOLOR and fields == {"color", "ingredient"}:
        color = value["color"]
        if not isinstance(color, str) or color not in DYES:
            raise ValueError("invalid recoloring dye")
        # Use the actual dye so an empty or incomplete live dye tag cannot hide a gap.
        inputs = [value["ingredient"], f"minecraft:{color}_dye"]
    elif kind == STORAGE and fields == {"sources", "part"}:
        sources = value["sources"]
        if not isinstance(sources, list) or not 1 <= len(sources) <= 256:
            raise ValueError("expected 1 to 256 storage sources")
        inputs = [[item(source) for source in sources], item(value["part"])]
    else:
        raise ValueError(f"review fields of {kind!r}")
    return dict(type="minecraft:crafting_shapeless", ingredients=inputs,
                result={"id": item(value.get("result"))})

# A finisher runs only after the packaged grid recipe matches. These descriptors do not
# create a recipe, evaluate an enable/disable condition, or grant an output.
FINISH_MODULE = "src/release_finishers.rs"
NEXT = "sophisticatedcore:upgrade_next_tier"
BOOK = "refinedstorage:upgrade_with_enchanted_book"


def finisher_rows(release, policy):
    if not isinstance(policy, dict) or set(policy) != {"source_sha256", "namespace", "recipe_namespace", "serializers", "plain_sources"}:
        raise ValueError("expected finisher namespace, recipe_namespace, serializers and plain_sources")
    if policy["source_sha256"] != release.sha256:
        raise ValueError("expected the recorded gameplay release, not the metadata/config release")
    owner, namespace = policy["namespace"], policy["recipe_namespace"]
    if not isinstance(owner, str) or not isinstance(namespace, str):
        raise ValueError("expected finisher namespaces")
    item(owner + ":x")
    item(namespace + ":x")
    kinds, plain = policy["serializers"], policy["plain_sources"]
    if (not isinstance(kinds, list) or not kinds or not all(isinstance(k, str) for k in kinds)
            or not set(kinds) <= {NEXT, BOOK, RECOLOR, STORAGE} or len(kinds) != len(set(kinds))
            or not isinstance(plain, list) or not all(item(k).startswith(owner + ":") for k in plain)):
        raise ValueError("invalid finisher serializers or plain sources")
    prefix = owner + "/recipe/"
    # A conflicting canonical alias keeps the last decoded value in Release.data.
    # Check before serializer selection: that value can hide a known finisher.
    for member, issue in sorted(release.issues.items()):
        if member.startswith(prefix) and issue == "conflicting plural and singular resources":
            raise ValueError(f"{member}: {issue}")
    rows, seen, skipped = [], set(), set()
    for member, (value, _) in resource_items(release.data, "recipe", namespace=owner, ordered=True):
        if not member.endswith(".json") or not isinstance(value, dict):
            continue
        kind = value.get("type")
        if not isinstance(kind, str) or kind not in kinds:
            continue
        seen.add(kind)
        recipe = item(namespace + ":" + member[len(prefix):-5])
        def result():
            raw = value["result"]
            if isinstance(raw, dict):
                if raw.keys() - {"id", "count"} or type(raw.get("count", 1)) is not int or raw.get("count", 1) != 1:
                    raise ValueError("expected a single declared item")
                raw = raw.get("id")
            return item(raw)
        try:
            out = result()
            fields = set(value) - {"type", "result"}
            if kind == NEXT:
                # Only the matching release condition is understood. It remains owned by
                # the loader; our registration cannot enable even one formerly absent recipe.
                if (fields != {"key", "pattern", "neoforge:conditions"}
                        or value["neoforge:conditions"] != [{"type":"sophisticatedcore:item_enabled", "itemRegistryName":out}]):
                    raise ValueError("review next-tier shape or item-enabled condition")
                key, pattern = value["key"], value["pattern"]
                if (not isinstance(key, dict) or not isinstance(pattern, list) or not 1 <= len(pattern) <= 3
                        or not all(isinstance(r,str) and 1 <= len(r) <= 3 for r in pattern)
                        or len({len(r) for r in pattern}) != 1
                        or set(key) != set("".join(pattern)) - {" "}
                        or not all(isinstance(v, str) and item(v.removeprefix("#")) for v in key.values())):
                    raise ValueError("review next-tier ingredient selection")
                # The release carries the installed upgrade, not a base material or arbitrary grid stack.
                primary = [(k,v) for k,v in key.items() if v.startswith(owner + ":")]
                if len(primary) != 1 or "".join(pattern).count(primary[0][0]) != 1:
                    raise ValueError("ambiguous next-tier source")
                source = primary[0][1]
                if source in plain:
                    skipped.add(source)
                    continue
                selector, extra = [source], None
            elif kind == STORAGE:
                if fields != {"part","sources"} or not isinstance(value["sources"],list) or not 1 <= len(value["sources"]) <= 256:
                    raise ValueError("review storage container source or part")
                selector, extra = [item(k) for k in value["sources"]], item(value["part"])
                if len(set(selector)) != len(selector):
                    raise ValueError("duplicate storage source")
            elif kind == BOOK:
                level = value.get("level")
                if fields != {"enchantment","level"} or type(level) is not int or not 0 <= level <= 255:
                    raise ValueError("review enchanted-book predicate")
                selector, extra = ["minecraft:enchanted_book"], (item(value["enchantment"]),level)
            else:
                source, color = value.get("ingredient"), value.get("color")
                if (fields != {"ingredient","color"} or not isinstance(source,str) or not source.startswith("#")
                        or not isinstance(color,str) or color not in DYES):
                    raise ValueError("review recoloring ingredient or color")
                selector, extra = ["#" + item(source[1:])], color
        except (ValueError, KeyError, TypeError) as error:
            raise ValueError(f"{member}: {error}") from error
        rows.append((recipe, kind, selector, out, extra))
    if seen != set(kinds) or skipped != set(plain) or not rows:
        raise ValueError("selected released finisher family or reviewed plain source missing")
    return rows


def finisher_module(rows):
    # Repeated color selectors are compact data, not one handwritten matcher per color.
    from collections import defaultdict
    q = json.dumps
    head = ["//! Generated post-match crafting selectors from the pinned release. Do not edit.",
            "use moddedmc_api::crafting::{FinisherKind as K, ReleasedFinisher as F, ReleasedFinishers};", ""]
    lines, colors = [], defaultdict(dict)
    for recipe, kind, sources, out, extra in rows:
        if kind == RECOLOR:
            ns, path = recipe.split(":")
            if "/" not in path:
                raise ValueError("review ungrouped recoloring path")
            folder, name = path.rsplit("/", 1)
            if not name.startswith(extra+"_") or out != ns+":"+name:
                lines.append(f"    F::new({q(recipe)}, &[{q(sources[0])}], {q(out)}, K::Recolor),")
                continue
            family = name[len(extra)+1:]
            group = colors[(ns+":"+folder+"/", ns+":", family, sources[0])]
            if extra in group:
                raise ValueError("duplicate recoloring family member")
            group[extra] = True
            continue
        parameters = ({NEXT: lambda: "K::CarryUpgrade", STORAGE: lambda: f"K::Storage({q(extra)})",
                       BOOK: lambda: f"K::Book({q(extra[0])}, {extra[1]})"})[kind]()
        values = ", ".join(map(q,sources))
        lines.append(f"    F::new({q(recipe)}, &[{values}], {q(out)}, {parameters}),")
    if colors:
        # A nested macro expands declared colors only. A future partial family must not invent recipes.
        head += ["macro_rules! records {", "    ([$($row:expr,)*] $(($recipe:literal, $ns:literal, $family:literal, $tag:literal; $($color:literal),+)),* $(,)?) => {",
                 "        &[$($row,)* $($(F::new(concat!($recipe, $color, \"_\", $family), &[$tag], concat!($ns, $color, \"_\", $family), K::Recolor),)+)*]",
                 "    };", "}", "#[rustfmt::skip]", "pub(crate) const RECIPES: &[F] = records!([", *lines, "]"]
        for (prefix,ns,family,tag), group in sorted(colors.items()):
            head.append("    (" + ", ".join(map(q,[prefix,ns,family,tag])) + "; " + ", ".join(map(q,sorted(group))) + "),")
        head += [");"]
    else:
        head += ["#[rustfmt::skip]", "pub(crate) const RECIPES: &[F] = &[", *lines, "];"]
    head += ["", "pub(crate) static FINISHERS: ReleasedFinishers = ReleasedFinishers::new(RECIPES);"]
    return ("\n".join(head) + "\n").encode()

if __name__ == "__main__":
    import argparse
    from pathlib import Path
    from port_jar import Release, decode, safe_path, write_files

    parser = argparse.ArgumentParser(description="Generate reviewed post-match selectors from the exact recorded gameplay JAR.")
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    try:
        rules = safe_path(args.port / "finish-rules.json")
        policy, _ = decode(rules.read_bytes(), rules)
        rows = finisher_rows(Release(args.jar, normalize=False), policy)
        output = safe_path(args.port / FINISH_MODULE)
        data = finisher_module(rows)
        changed = not output.exists() or data != output.read_bytes()
        if changed and args.write:
            write_files({output: data})
        print(f"{len(rows)} released finishing selectors: {output} ({'updated' if changed and args.write else 'differs' if changed else 'matches'})")
        raise SystemExit(int(changed and not args.write))
    except (OSError, ValueError) as error:
        parser.error(str(error))
