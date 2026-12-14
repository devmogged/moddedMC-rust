"""Check the server's active recipes against explicit Java pack membership."""

import zipfile
from collections import defaultdict
from functools import partial

import port_probe
from port_conditions import enabled, mod_list
from port_jar import CONDITIONS

PROBE = "port-filter-probe"


def prepare(entries, directory, packages, patterns, *, mods):
    reports, groups = [], defaultdict(list)
    staged = port_probe.stage(entries, directory, packages, patterns, PROBE,
                              lambda p: p.split("/")[1] == "recipe", normalize=False)
    for report, release, paths in staged:
        with zipfile.ZipFile(directory / "mods" / (report["package"] + ".mmc")) as package:
            files = set(package.namelist())
        checks, review = [], []
        for path in paths:
            recipe = release.data[path][0]
            if path in release.issues:
                review.append(dict(path=path, reason=release.issues[path]))
                continue
            if not isinstance(recipe, dict) or not recipe.keys() & CONDITIONS:
                continue
            try:
                expected = enabled(recipe, mods)
                if "data/" + path not in files:
                    raise ValueError("no packaged recipe to switch")
            except ValueError as error:
                review.append(dict(path=path, reason=str(error)))
                continue
            check = dict(path=path, expected=expected)
            groups[path].append(check)
            checks.append(check)
        reports.append(dict(report, checks=checks, review=review, loaded_mods=sorted(mods)))
    return reports, build(directory, groups)


def build(directory, groups):
    rows = [path.replace("/", ":", 1) + "\n" for path in groups]
    port_probe.build_probe(directory, PROBE, "filters", rows)
    return list(groups.values())


def apply_results(log, queries):
    for group, actual in port_probe.responses("filters", log, queries, {"Y": True, "N": False}):
        for check in group:
            if actual == check["expected"]:
                check["status"] = "enabled" if actual else "disabled"
            else:
                check["status"] = "unexpected recipe" if actual else "missing recipe"


def verify(entries, args):
    stage = partial(prepare, mods=mod_list(args.loaded_mods))
    return port_probe.run("filters", PROBE, entries, args, stage, apply_results, {"enabled", "disabled"})
