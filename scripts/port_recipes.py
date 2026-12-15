#!/usr/bin/env python3
"""Generate an isolated recipe add-on and exercise its recipes in one server session."""

import argparse
import fnmatch
import json
import shutil
import sys
import time
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

from port_basin import BASIN_TYPES
from port_cooking import STATIONS
from port_conditions import bind, evaluate, mod_list, predicate
from port_crafting import TYPES, opening, scenario
from port_depot import TYPES as DEPOT_TYPES
from port_processing import FAN_TYPES, GRIND_TYPES
from port_mechanical import TYPE as MECHANICAL
from port_pot import TYPE as POT
from port_board import TYPE as BOARD
from port_jar import CONDITIONS, Release, decode, plan, scaffold, target_recipe, write_files
from port_trial import build_and_run, new_workspace

FAMILIES = {
    "craft": TYPES, "stonecut": {"minecraft:stonecutting"}, "cook": set(STATIONS),
    "smith": {"minecraft:smithing_transform"},
    "basin": BASIN_TYPES, "grind": GRIND_TYPES, "fan": FAN_TYPES, "depot": DEPOT_TYPES,
    "mechanical": {MECHANICAL}, "pot": {POT}, "board": {BOARD},
}


def stage_dependencies(paths, directory, package):
    """Only explicitly supplied native packages may join the generated package."""
    dependencies = {}
    mods = directory / "mods"
    mods.mkdir()
    for path in paths:
        name = path.stem
        if path.suffix != ".mmc" or name in dependencies or name == package:
            raise ValueError(f"expected a distinct .mmc dependency, got {path}")
        staged = mods / path.name
        shutil.copyfile(path, staged)
        dependency = Release(staged)
        with zipfile.ZipFile(staged) as archive:
            if "mod.json" not in archive.namelist():
                raise ValueError(f"missing mod.json in {path}")
            metadata, _ = decode(archive.read("mod.json"), path)
        if not isinstance(metadata, dict) or metadata.get("id") != name:
            raise ValueError(f"{path} must be named after its package ID")
        dependencies[name] = dependency
    return dependencies


def compare_package(path, expected, *, allow_extra=False):
    # Compare the bytes from the normalized release, including all random weights.
    with zipfile.ZipFile(path) as archive:
        names = [n[5:] for n in archive.namelist() if n.startswith("data/")]
        paths = set(names)
        if len(paths) != len(names) or expected.keys() - paths or (not allow_extra and paths - expected.keys()):
            raise ValueError(f"{path}: packaged resource list differs from selection")
        for name, raw in expected.items():
            if archive.read("data/" + name) != raw:
                raise ValueError(f"{path}: packaged data changed for {name}")


def resolve_conditions(release, selected, mods, basin_bucket, *, aliases=None):
    # Use a disposable release here. Native projects also emit a startup
    # predicate for every selected resource to honor a later pack change.
    decisions = {}
    if mods is None:
        return decisions
    for name in sorted(selected):
        value = release.data[name][0]
        if (name in release.issues or name.split("/")[1] != "recipe"
                or not isinstance(value, dict) or not value.keys() & CONDITIONS):
            continue
        try:
            node = predicate(value)
            active = evaluate(bind(node, aliases) if aliases is not None else node, mods)
            decisions[name] = {"active": active, "conditions": {k: value[k] for k in sorted(value.keys() & CONDITIONS)}}
            if active:
                target = target_recipe({k: v for k, v in value.items() if k not in CONDITIONS}, basin_bucket)
                raw = (json.dumps(target, indent=2, ensure_ascii=False) + "\n").encode()
                _, release.converted[name] = decode(raw, name)
                release.data[name] = target, raw
        except ValueError as error:
            release.issues[name] = str(error)
    return decisions


def identical_recipes(release, tested, dependencies):
    overlaps = defaultdict(list)
    for package, dependency in dependencies.items():
        for (category, name), digest in dependency.hashes.items():
            if category == "data" and name.split("/")[1] == "recipe":
                overlaps[dependency.converted.get(name, digest)].append(f"{package}/{name}")
    duplicates = {}
    for name in tested:
        digest = release.converted.get(name, release.hashes["data", name])
        if digest in overlaps:
            duplicates[name] = overlaps[digest]
    return duplicates


def family_cases(port, dependencies, release, family, paths, ingredient=(), fluid=(), *, check_item=None):
    options = argparse.Namespace(
        port=port, mod=list(dependencies), ingredient=ingredient, fluid=fluid,
        tag_sources=dependencies.values(), check_item=check_item,
        item_alias=[], polymorph=family == "craft" and "polymorph" in dependencies,
        filtered_pack=None, retry_failed=None, partial=True,
        **{kind: kind == family for kind in FAMILIES},
    )
    return scenario(options, release, paths, CONDITIONS, body_only=True)


def generate(args, release, directory, dependencies):
    port = directory / "crates" / ("trial-" + release.sha256[:16])
    header = opening([*dependencies, port.name])
    files = scaffold(port)
    selected = set(release.data) if not args.select else set()
    for pattern in args.select:
        found = fnmatch.filter(release.data, pattern)
        if not found:
            raise ValueError(f"no release data matched {pattern!r}")
        selected.update(found)
    decisions = resolve_conditions(release, selected, args.loaded_mods, args.basin_bucket)
    active = sorted(name for name in selected if name not in decisions or decisions[name]["active"])
    groups, skipped, resources = defaultdict(list), [], {}
    by_type = {kind: family for family, kinds in FAMILIES.items() for kind in kinds}
    for row, _ in plan(release, None, None, active, set(by_type)):
        name = row["path"]
        value, raw = release.data[name]
        if row["status"] != "add":
            skipped.append({"path": name, "reason": row["status"]})
        elif name.split("/")[1] == "tags":
            resources[name] = raw
        elif name.split("/")[1] == "recipe" and value["type"] in by_type:
            groups[by_type[value["type"]]].append(name)
        else:
            skipped.append({"path": name, "reason": "no recipe check"})
    if groups.keys() & {"basin", "grind", "fan", "depot", "mechanical"} and "create" not in dependencies:
        raise ValueError("Create recipes require --dependency <path>/create.mmc")
    # Write tags first so generated checks can choose examples from the new release.
    data = port / "resources/data"
    files.update({data / key: raw for key, raw in resources.items()})
    write_files(files)
    script, cases = ["\n".join(header) + "\n"], {}
    for family in FAMILIES:
        if family not in groups:
            continue
        steps, checked, omitted, _ = family_cases(port, dependencies, release, family, groups[family],
                                                  args.ingredient, args.fluid)
        skipped.extend(omitted)
        if checked:
            cases[family] = checked
            script.append(steps)
    tested = [case["path"] for batch in cases.values() for case in batch]
    duplicates = identical_recipes(release, tested, dependencies)
    evidence = {
        "sha256": release.sha256, "dependencies": {name: dep.sha256 for name, dep in dependencies.items()},
        "cases": cases, "skipped": skipped, "tags": sorted(resources), "identical_in_dependencies": duplicates,
        "unselected": sorted(set(release.data) - selected),
        "loaded_mods": sorted(args.loaded_mods) if args.loaded_mods else None, "conditions": decisions,
        "review": [e for e in release.changes(None) if e["kind"] in {"class", "mixin", "nested"}],
    }
    report = directory / "recipes.json"
    report.write_text(json.dumps(evidence, sort_keys=True, indent=2), encoding="utf-8")
    if not tested:
        raise ValueError(f"no recipes can be exercised, see {report}")
    if skipped and not args.partial:
        raise ValueError(f"{len(skipped)} unsupported entries, see {report} or use --partial")
    script.append("bot quit\nstop\n")
    recipe = directory / "recipes.txt"
    write_files({recipe: "".join(script).encode(),
                 **{data / name: release.data[name][1] for name in tested}})
    resources.update({name: release.data[name][1] for name in tested})
    return port.name, recipe, resources, evidence


def run(args):
    start = time.monotonic()
    release = Release(args.jar, basin_bucket=args.basin_bucket)
    directory = new_workspace("recipes-")
    dependencies = stage_dependencies(args.dependency, directory, "trial-" + release.sha256[:16])
    package, recipe, resources, report = generate(args, release, directory, dependencies)
    generated = time.monotonic()
    result = {
        "status": "generated", "output": str(directory), "sha256": release.sha256,
        "recipes": {name: len(batch) for name, batch in report["cases"].items()},
        "identical_in_dependencies": len(report["identical_in_dependencies"]),
        "inactive": sum(not row["active"] for row in report["conditions"].values()),
        "tags": len(report["tags"]), "skipped": len(report["skipped"]), "unselected": len(report["unselected"]),
        "review": dict(Counter(e["kind"] for e in report["review"])),
        "seconds": {"extract": round(generated - start, 2)},
    }
    if args.trial:
        built = build_and_run(directory, [package], recipe, args, [args.jar, *args.asset_jar], dependencies,
                              lambda path: compare_package(path, resources))
        end = time.monotonic()
        result["status"] = "pass"
        result["seconds"].update(build=round(built - generated, 2), verify=round(end - built, 2),
                                 total=round(end - start, 2))
    (directory / "summary.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print(json.dumps(result, indent=2))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--dependency", type=Path, action="append", default=[], help="trusted local .mmc package")
    parser.add_argument("--asset-jar", type=Path, action="append", default=[], help="local asset source for a dependency")
    parser.add_argument("--select", action="append", default=[], help="data path glob, default all")
    parser.add_argument("--ingredient", action="append", default=[], help="tag example in namespace:tag=namespace:item form")
    parser.add_argument("--fluid", action="append", default=[], help="fluid tag example for basins")
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000))
    parser.add_argument("--loaded-mods", type=mod_list, help="complete comma-separated Java mod IDs for this trial")
    parser.add_argument("--partial", action="store_true", help="skip unsupported entries and list them in recipes.json")
    parser.add_argument("--trial", action="store_true", help="build and run the generated checks")
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--port-number", type=int, default=25565)
    args = parser.parse_args(argv)
    if not args.trial and (args.bin_dir or args.asset_jar):
        parser.error("--bin-dir and --asset-jar require --trial")
    try:
        run(args)
    except (OSError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
