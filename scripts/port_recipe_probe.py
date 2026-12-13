"""Compare fixed-output Java release recipes with a running pack's native matchers."""

from collections import defaultdict
from functools import partial

import port_probe
from port_conditions import enabled, mod_list
from port_cooking import STATIONS, station
from port_crafting import TYPES, crafting_grid, item, simple_result, stonecut_result
from port_jar import CONDITIONS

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
    return (kind, key, output, str(count), str(ticks), str(xp), *cells)


def prepare(entries, directory, packages, patterns, *, mods=None):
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
            size += sum(len(field) + 1 for field in fields)
            total += 1
            if total > 50_000 or size > 16 << 20:
                raise ValueError("more than 50000 recipes or 16 MiB of inputs, narrow the selection")
            check = dict(path=path, type=fields[0], output=fields[2], count=int(fields[3]),
                         inputs=list(fields[6:]))
            if condition:
                check["condition_review"] = condition
            if fields[0] in STATIONS:
                check.update(ticks=int(fields[4]), experience=float(fields[5]))
            checks.append(check)
            groups[fields].append(check)
        reports.append(dict(report, checks=checks, review=review, disabled=disabled,
                            loaded_mods=sorted(mods) if mods is not None else None))
    rows = ("\t".join(fields) + "\n" for fields in groups)
    port_probe.build_probe(directory, PROBE, "recipes", rows, b'fastnbt = "2.6.3"\n')
    return reports, list(groups.values())


def apply_results(log, queries):
    for group, status in port_probe.responses("recipes", log, queries, RESULTS):
        for check in group:
            check["status"] = "conditional " + status if "condition_review" in check else status


def verify(entries, args):
    mods = None if args.loaded_mods is None else mod_list(args.loaded_mods)
    return port_probe.run("recipes", PROBE, entries, args, partial(prepare, mods=mods), apply_results,
                          {"matched", "stonecutter output", "smithing output"})
