"""Compare fixed-output Java release recipes with a running pack's native matchers."""

from collections import defaultdict
from functools import partial

import port_probe
import port_recipe_shapes as shapes
from port_conditions import enabled, mod_list
from port_cooking import STATIONS, station
from port_crafting import TYPES, crafting_grid, item, simple_result, stonecut_result
from port_ingredients import members, tag_path
from port_jar import CONDITIONS, Release

PROBE = "port-recipe-probe"
RESULTS = {
    "Y": "matched", "S": "stonecutter output", "C": "selectable conflict",
    "A": "same output under different ID", "U": "unknown input", "T": "unresolved ingredient tag",
    "R": "unknown output", "N": "no match", "W": "wrong result", "D": "different cooking time",
    "X": "different experience", "L": "truncated choices", "E": "probe error", "M": "smithing output",
}


def alternatives(value):
    """Encode only direct item and tag choices, never a loader predicate or component."""
    choices = value if isinstance(value, list) else [value]
    if not 1 <= len(choices) <= 256:
        raise ValueError("expected 1 to 256 alternatives")
    result = []
    for choice in choices:
        if isinstance(choice, dict) and choice.keys() == {"tag"}:
            choice = "#" + item(choice["tag"])
        if isinstance(choice, dict) and choice.keys() == {"item"}:
            choice = choice["item"]
        if isinstance(choice, str) and choice.startswith("#"):
            result.append("#" + item(choice[1:]))
        else:
            result.append(item(choice))
    return ",".join(result)


def query(path, value):
    kind = value.get("type") if isinstance(value, dict) else None
    if not isinstance(kind, str):
        raise ValueError("missing recipe type")
    namespace, _, tail = path[:-5].split("/", 2)
    key = item(f"{namespace}:{tail}")
    ticks, xp = 0, 0
    serializer = kind
    if kind in shapes.WRAPPED:
        value = shapes.sample(value)
        kind = value["type"]
    if kind in TYPES:
        grid = crafting_grid(value)
        cells = [alternatives(grid[i]) if i in grid else "" for i in range(9)]
        output, count = simple_result(value)
    elif kind == "minecraft:stonecutting":
        cells = [alternatives(value.get("ingredient"))]
        output, count = stonecut_result(value)
    elif kind == "minecraft:smithing_transform":
        cells = [alternatives(value.get(role)) for role in ("template", "base", "addition")]
        output, count = simple_result(value)
    elif kind in STATIONS and kind != "minecraft:campfire_cooking":
        _, ticks = station(value)
        xp = value.get("experience", 0)
        if type(xp) not in (float, int) or not 0 <= xp <= 3.4028234e38:
            raise ValueError("invalid cooking experience")
        cells = [alternatives(value.get("ingredient"))]
        output, count = simple_result(value)
    else:
        raise ValueError(f"review recipe type {kind!r}")
    return (serializer, key, output, str(count), str(ticks), str(xp), *cells)


def ingredient_choices(cells, loader, path, review, *, recolor=None, live_optional=None, union_options=()):
    """Collect literal alternatives and tag members for each distinct input."""
    for spec in dict.fromkeys(cells):
        if not spec or ("," not in spec and not spec.startswith("#")):
            continue
        items = set()
        optional = set() if live_optional is not None else None
        branches = spec.split(",")
        union = optional is not None and frozenset(branches) in union_options
        optional_branches = set()
        for choice in branches:
            if union and choice.startswith("#"):
                # Test the branch against the live tag even when a sibling,
                # dependency or the engine supplies it. The union tag probe
                # independently decides whether this branch is actually absent.
                items.add(choice)
                optional_branches.add(choice)
            if not choice.startswith("#"):
                items.add(choice)
            elif tag_path(choice[1:]) in loader.data:
                try:
                    items.update(members(choice[1:], loader, {}, {}, probe_optional=optional))
                except ValueError as error:
                    review.append(dict(path=path, ingredient=choice, reason=str(error)[:512]))
            if len(items) > 50_000:
                raise ValueError("more than 50000 alternatives, narrow the selection")
        if recolor and spec == cells[0]:
            items.discard(recolor)
        if live_optional is not None:
            # A literal alternative is still required if a tag also mentions it.
            live_optional[spec] = optional.difference(branches) | optional_branches
        yield spec, sorted(items)


def required_mixed_pair(spec, loader, *, literal_only=False):
    """Only direct items or fully required local tag trees can supply this witness."""
    candidates = set()
    for choice in spec.split(","):
        if choice.startswith("#"):
            if literal_only:
                continue
            try:
                candidates.update(members(choice[1:], loader, {}, {}))
            except ValueError:
                # Optional or unresolved branches are not inputs for a mixed proof.
                continue
        else:
            candidates.add(choice)
        if len(candidates) > 50_000:
            raise ValueError("more than 50000 required alternatives, narrow the selection")
    if len(candidates) >= 2:
        return sorted(candidates)[:2]


def witnesses(fields, loader, path, review, *, live_tags=False, union_options=(), mixed_repeats=False):
    """Vary one ingredient at a time, including every occurrence of a repeated key."""
    yield fields, None
    if loader is None:
        return
    cells = fields[6:]
    recolor = fields[2] if fields[0] == shapes.RECOLOR else None
    optional = {} if live_tags else None
    for spec, choices in ingredient_choices(cells, loader, path, review, recolor=recolor,
                                            live_optional=optional, union_options=union_options):
        for choice in choices:
            inputs = tuple(choice if cell == spec else cell for cell in cells)
            variation = dict(ingredient=spec, choice=choice)
            if live_tags and choice in optional[spec]:
                variation["optional"] = True
            yield fields[:6] + inputs, variation
        if mixed_repeats and fields[0] in TYPES:
            slots = [index for index, cell in enumerate(cells) if cell == spec]
            # Lowered tag alternatives deliberately make each tag branch optional.
            literal_only = live_tags and frozenset(spec.split(",")) in union_options
            if len(slots) > 1 and (pair := required_mixed_pair(spec, loader, literal_only=literal_only)):
                first, second = pair
                inputs = list(cells)
                for slot in slots:
                    inputs[slot] = first
                inputs[slots[0]] = second
                yield (fields[:6] + tuple(inputs), dict(
                    ingredient=spec, choice=second,
                    mixed_repeats=dict(other=first, slot=slots[0], slots=slots)))


def prepare(entries, directory, packages, patterns, *, mods=None, loader=None):
    reports, groups = [], defaultdict(list)
    total, size = 0, 0
    for report, release, paths in port_probe.stage(
            entries, directory, packages, patterns, PROBE, lambda p: p.split("/")[1] == "recipe"):
        checks, review, disabled = [], [], []
        for path in paths:
            value = release.data[path][0]
            condition = None
            try:
                if path in release.issues:
                    raise ValueError(release.issues[path])
                if isinstance(value, dict) and value.keys() & CONDITIONS:
                    # The matchers are read-only. An unknown flag still permits testing the
                    # input, but the result cannot establish whether Java enables this recipe.
                    try:
                        if mods is None:
                            raise ValueError("loader conditions require --loaded-mods")
                        if not enabled(value, mods):
                            disabled.append(path)
                            continue
                    except ValueError as error:
                        condition = str(error)[:512]
                fields = query(path, value)
            except ValueError as error:
                review.append(dict(path=path, reason=str(error)[:512]))
                continue
            for row, variation in witnesses(fields, loader, path, review):
                size += sum(len(field) + 1 for field in row)
                total += 1
                if total > 50_000 or size > 16 << 20:
                    raise ValueError("more than 50000 queries or 16 MiB of inputs, narrow the selection")
                check = dict(path=path, type=row[0], output=row[2], count=int(row[3]),
                             inputs=list(row[6:]))
                if variation:
                    check["variation"] = variation
                if row[0] in shapes.WRAPPED:
                    check["scope"] = "base inputs and output only"
                if condition:
                    check["condition_review"] = condition
                if row[0] in STATIONS:
                    check.update(ticks=int(row[4]), experience=float(row[5]))
                checks.append(check)
                groups[row].append(check)
        if loader is not None:
            report["ingredient_tags_sha256"] = loader.sha256
        reports.append(dict(report, checks=checks, review=review, disabled=disabled,
                            loaded_mods=sorted(mods) if mods is not None else None))
    rows = ("\t".join(fields) + "\n" for fields in groups)
    port_probe.build_probe(directory, PROBE, "recipes", rows, b'fastnbt = "2.6.3"\n')
    return reports, list(groups.values())


def apply_results(log, queries):
    for group, status in port_probe.responses("recipes", log, queries, RESULTS):
        for check in group:
            check["status"] = "conditional " + status if "condition_review" in check else status


def changed_inputs(checks):
    baseline = {c["path"]: c["status"] for c in checks if "variation" not in c}
    return [dict(c["variation"], path=c["path"], status=c["status"], baseline=baseline[c["path"]])
            for c in checks if "variation" in c and c["status"] != baseline[c["path"]]]


def verify(entries, args):
    mods = None if args.loaded_mods is None else mod_list(args.loaded_mods)
    loader = Release(args.ingredient_tags) if args.ingredient_tags else None
    prepare_inputs = partial(prepare, mods=mods, loader=loader)
    return port_probe.run("recipes", PROBE, entries, args, prepare_inputs, apply_results,
                          {"matched", "stonecutter output", "smithing output"},
                          changes=changed_inputs if loader is not None else None)
