#!/usr/bin/env python3
"""Generate a set of native ports and test their interactions in one server pack."""

import argparse
import json
import shutil
import sys
import tempfile
import time
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path

import port_basin
import port_board
import port_cooking
import port_creatures
import port_depot
import port_mechanical
import port_fan
import port_grinding
import port_jar
import port_native
import port_pot
import port_project
import port_recipes
import port_server
import port_suite
import port_sync
import port_tags
import port_trial


@dataclass
class Providers:
    packages: frozenset
    aliases: dict
    registered: set
    tag_paths: set


def catalog(entries, basin_bucket, rules=(), effects=None):
    if not 1 <= len(entries) <= port_native.MAX_BATCH:
        raise ValueError(f"choose 1 to {port_native.MAX_BATCH} releases for a joint trial")
    releases = {}
    count = size = 0
    libraries = set()
    creatures = port_creatures.bind(entries, rules)
    for pair in port_native.release_pairs(entries, ("items", "blocks", "crops"), basin_bucket=basin_bucket, providers=effects):
        entry, release, _, _ = pair
        port_creatures.attach(pair, creatures)
        count += len(release.hashes)
        size += sum(len(raw) for _, raw in release.data.values())
        if count > port_jar.MAX_ENTRIES or size > port_jar.MAX_TOTAL:
            raise ValueError("split a large pack into smaller trials")
        source = port_project.identity(entry, release)
        package = port_project.package_id(entry, source)
        if not port_jar.identifier(package) or len(package) > 63:
            raise ValueError(f"invalid native package name {package!r}")
        library = package.replace("-", "_")
        if library in libraries:
            raise ValueError(f"duplicate native library {library}")
        libraries.add(library)
        releases[package] = (source, pair)
    return dict(sorted(releases.items()))


def providers(releases, active, dependencies):
    # Java IDs govern loader predicates. Only actual declarations supply items.
    aliases, registered, tag_paths = {}, set(), set()
    if conflict := releases.keys() & dependencies.keys():
        raise ValueError(f"supplied dependency conflicts with {min(conflict)}")
    for package, (source, (_, release, declarations, _)) in releases.items():
        tag_paths.update(p for p in release.data if "/tags/item/" in p)
        for key in source.get("mods", ()):
            if key in aliases or key in dependencies or key in releases or key == "minecraft":
                raise ValueError(f"ambiguous provider of {key}")
            aliases[key] = package
        if package in active:
            keys = declarations["items"][0].keys() | declarations["blocks"][0].keys() | port_creatures.eggs(declarations)
            if conflict := registered & keys:
                raise ValueError(f"duplicate native item {min(conflict)}")
            registered.update(keys)
    return Providers(active, aliases, registered, tag_paths)


def overlaps(releases, group, dependencies):
    # Pack ordering must not decide which mod changes a vanilla recipe.
    owners = defaultdict(list)
    for name, dependency in dependencies.items():
        for path in dependency.data:
            if path.split("/")[1] in {"recipe", "advancement"}:
                owners[path].append(name)
    conflicts = {}
    for package, (source, (_, release, _, _)) in releases.items():
        view, _, _ = port_project.for_pack(release, source, package, dependencies, group)
        for path in view.data:
            if path.split("/")[1] in {"recipe", "advancement"} and path not in view.issues:
                names = owners[path]
                names.append(package)
                if len(names) > 1:
                    conflicts[path] = "review resource shared by " + ", ".join(names)
    return conflicts


def combined_tag(path, first, second):
    # Each .mmc keeps its declarations. The combined probe must enforce a
    # required membership even when another mod calls the same member optional.
    required = {}
    for raw in (first, second):
        for entry in port_jar.decode(raw, path)[0]["values"]:
            key, mandatory = port_jar.tag_member(entry)
            required[key] = mandatory or required.get(key, False)
    entries = [k if v else {"id": k, "required": False} for k, v in required.items()]
    return json.dumps({"values": entries}).encode()


def machine_conflicts(reports):
    inputs = defaultdict(list)
    for report in reports.values():
        for case in report["cases"]:
            if case.get("machine") == port_mechanical.TYPE:
                for grid in port_mechanical.orientations(case):
                    inputs[(port_mechanical.TYPE, grid)].append(case["path"])
                continue
            if case.get("machine") == port_pot.TYPE:
                key = (port_pot.TYPE, tuple(sorted(case["inputs"])))
            elif "input" in case:
                machine = case.get("machine", case.get("station"))
                # The Deployer tries polishing, deploying and item application on the same pair.
                if machine in port_depot.HELD or machine == port_depot.POLISH:
                    machine = "create:deploying"
                selector = case["output"] if machine == "create:cutting" else case.get("tool")
                key = (machine, case["input"], selector)
            else:
                key = (case["machine"], case["heat"], tuple(sorted(case["items"].items())),
                       json.dumps(case["fluids"], sort_keys=True))
            inputs[key].append(case["path"])
    conflicts = {}
    for key, paths in inputs.items():
        if len(paths) > 1:
            reason = f"review shared {key[0]} inputs: " + ", ".join(paths)
            conflicts.update((p, reason[:512]) for p in paths)
    return conflicts


def machines(cases):
    # One batch per family keeps all scoreboard counters distinct.
    groups = defaultdict(list)
    for case in cases:
        machine = case.get("machine", "minecraft:campfire_cooking")
        family = next(f for f, types in port_recipes.FAMILIES.items() if machine in types)
        groups[family].append(case)
    for family, steps in (("cook", port_cooking.cooking_steps), ("basin", port_basin.basin_steps),
                          ("grind", port_grinding.grinding_steps), ("fan", port_fan.fan_steps),
                          ("mechanical", port_mechanical.mechanical_steps), ("pot", port_pot.pot_steps),
                          ("board", port_board.board_steps)):
        if groups[family]:
            yield "\n".join(steps(groups[family])) + "\n"


def combine(directory, dependencies, reports, selected, *, native_pins=None):
    grouped = port_project.Selection({}, {}, [], {})
    shared = dict(items={}, blocks={}, crops={}, creatures={}, unlocks=[], cases=[], filters=[], materials=[],
                  recipe_unions={}, dependencies={k: v.sha256 for k, v in dependencies.items()})
    for package, selection in selected.items():
        report = reports[package]
        grouped.files.update(selection.files)
        shared["items"].update(report["items"])
        shared["blocks"].update(report["blocks"])
        shared["crops"].update(report.get("crops", {}))
        shared["materials"].extend(report.get("materials", ()))
        shared["recipe_unions"].update(report.get("recipe_unions", {}))
        shared["creatures"].update(report.get("creatures", {}))
        shared["unlocks"].extend(report["unlocks"])
        shared["cases"].extend(report["cases"])
        if len(shared["unlocks"]) > 4096:
            raise ValueError("split the pack at 4096 recipe advancement checks")
        grouped.queries.update(selection.queries)
        if grouped.steps and selection.steps and "polymorph" in dependencies:
            grouped.steps.append("wait 2\n")
        grouped.steps.extend(selection.steps)
        for path, raw in selection.resources.items():
            kind = path.split("/")[1]
            if path in grouped.resources:
                if kind != "tags":
                    raise ValueError(f"duplicate packaged resource {path}")
                raw = combined_tag(path, grouped.resources[path], raw)
            elif kind == "recipe":
                shared["filters"].append(dict(path=path, expected=True))
            grouped.resources[path] = raw
    if len(selected) > 1:
        grouped.steps.extend(machines(shared["cases"]))
    port_jar.write_files(grouped.files)
    trial = port_project.finish(directory, selected, dependencies, shared, grouped, native_pins=native_pins)
    shared["tag_preflight"] = port_tags.preflight(shared, reports, dependencies.values())
    port_trial.workspace(directory, members=trial.packages)
    return shared, trial


def generate(root, releases, paths, excluded, *, all_stations=False, creative=False, native_pins=None):
    """Resolve presence again if a release has no usable native output in this set."""
    active = frozenset(releases)
    seen, conflicts = set(), {}
    while (active, len(conflicts)) not in seen:
        seen.add((active, len(conflicts)))
        if len(seen) > 2 * len(releases) + 1:
            break
        directory = Path(tempfile.mkdtemp(prefix="pack-", dir=root))
        dependencies = port_recipes.stage_dependencies(paths, directory, None, native_pins=native_pins)
        group = providers(releases, active, dependencies)
        blocked = overlaps(releases, group, dependencies) | conflicts
        reports, selected = {}, {}
        for package, (source, pair) in releases.items():
            report, selection = port_project.prepare(directory, pair, source, package, dependencies,
                                                     blocked | excluded.get(package, {}), siblings=group,
                                                     all_stations=all_stations, catalog=creative)
            reports[package] = report
            if selection:
                selected[package] = selection
        if selected.keys() != active:
            active = frozenset(selected)
            continue
        if competing := machine_conflicts(reports):
            conflicts.update(competing)
            continue
        if not selected:
            return directory, reports, {}, {}, None
        shared, trial = combine(directory, dependencies, reports, selected, native_pins=native_pins)
        members = {p: (reports[p], s.resources) for p, s in selected.items()}
        return directory, reports, members, shared, trial
    raise ValueError("unstable mod-presence conditions, review affected releases individually")


def save_attempt(directory, reports, shared):
    for name, report in reports.items():
        port_suite.save(directory / name / "evidence.json", report)
    port_suite.save(directory / "checks.json", shared)


def exclude_failed(directory, members, shared, issues, excluded):
    if changed := issues.keys() & shared.get("items", {}).keys():
        key = min(changed)
        raise ValueError(f"{key} {issues[key]} in {directory.name}/checks.json")
    # The probe sees the merged tag, including the strongest required flag.
    # Attribute each failed member to its original declarations before retrying.
    failed = defaultdict(dict)
    for check in shared.get("tags", ()):
        if check.get("status") and check["status"] not in port_tags.ACCEPT:
            failed[check["path"]][check["member"]] = check["status"]
    for path, reason in issues.items():
        owners = {p: resources[path] for p, (_, resources) in members.items() if path in resources}
        if len(owners) > 1 and path in failed:
            affected = {}
            remaining = set(failed[path])
            for package, raw in owners.items():
                for entry in port_jar.decode(raw, path)[0]["values"]:
                    key, required = port_jar.tag_member(entry)
                    status = failed[path].get(key)
                    if status and port_tags.member_status(status, required) not in port_tags.ACCEPT:
                        remaining.discard(key)
                        affected.setdefault(package, f"{status} {key}")
            if remaining:
                raise ValueError(f"unattributed tag failure in {directory.name}/checks.json: {path}")
        elif len(owners) == 1:
            affected = {next(iter(owners)): reason}
        else:
            raise ValueError(f"review {path} in {directory.name}/checks.json before retrying")
        for package, detail in affected.items():
            paths = excluded.setdefault(package, {})
            if path in paths:
                raise ValueError(f"review {path} in {directory.name}/checks.json before retrying")
            paths[path] = "live check: " + detail


def assemble(root, releases, args, *, native_pins=None):
    excluded, history = {}, []
    for _ in range(3):
        case = generate(root, releases, args.dependency, excluded, all_stations=args.all_stations,
                        creative=args.catalog, native_pins=native_pins)
        directory, reports, members, shared, trial = case
        attempt = dict(directory=directory.name, status="generated" if trial else "review",
                       releases={p: r["sha256"] for p, r in reports.items()},
                       resources={p: len(data) for p, (_, data) in members.items()},
                       excluded={p: sorted(paths) for p, paths in excluded.items()},
                       dependencies=shared.get("dependencies", {}))
        history.append(attempt)
        port_tags.show_preflight(shared)
        save_attempt(directory, reports, shared)
        port_suite.save(root / "attempts.json", history)
        if not trial or not args.verify:
            return case, history
        print(f"Verifying {len(members)} packages together in {directory.name}", flush=True)
        try:
            port_suite.select_assets(args, shared, trial, members)
            shared["runtime"] = port_server.pin(args, members, shared)
            if trial.checks:
                shared["checks_sha256"] = port_server.digest(directory / "checks.txt")
            issues = port_suite.checked_issues(directory, shared, trial, args, members=members)
            shared["discrepancies"] = issues
            shared["tag_comparison"] = port_tags.compare_preflight(shared["tag_preflight"], issues)
            attempt["packages"] = port_server.played(directory / "scenario.log")
            if not issues:
                play = directory / (directory.name + "-play") if trial.checks else directory
                shared["played"] = port_server.gameplay_packages(play, members, shared, attempt["packages"])
                if (port_server.pin(args, members, shared) != shared["runtime"]
                        or port_server.digest(directory / "gameplay.txt") != shared["gameplay_sha256"]
                        or trial.checks and port_server.digest(directory / "checks.txt") != shared["checks_sha256"]):
                    raise ValueError("runtime or scenarios changed during verification")
                attempt["status"] = "verified subset"
                return case, history
            attempt["status"] = "discrepancies"
            attempt["failures"] = dict(Counter(issues.values()))
            first = next(iter(issues))
            attempt["first"] = dict(path=first, reason=issues[first])
            print(f"Failed paths in {directory.name}: {len(issues)}. First: {first} ({issues[first]})")
            exclude_failed(directory, members, shared, issues, excluded)
        except port_suite.ERRORS as error:
            attempt.update(status="failed", error=str(error)[:1024])
            raise
        finally:
            save_attempt(directory, reports, shared)
            port_suite.save(root / "attempts.json", history)
    raise ValueError(f"{len(issues)} discrepancies remain in {directory.name}/checks.json")


def artifacts(root, directory, members, shared):
    # Copy only generated libraries. Dependencies and release assets remain local inputs.
    records = {}
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        target = Path(tmp) / "verified"
        (target / "mods").mkdir(parents=True)
        for name, (report, _) in members.items():
            path = directory / "mods" / (name + ".mmc")
            dest = target / "mods" / path.name
            shutil.copyfile(path, dest)
            if port_server.digest(dest) != shared["played"][name]:
                raise ValueError(f"{name} differs from the gameplay package")
            records[name] = dict(release=report["sha256"], sha256=shared["played"][name])
        port_suite.save(target / "pack.json", dict(packages=records, dependencies=shared["dependencies"],
                                                  gameplay=shared["gameplay_sha256"]))
        target.rename(root / "verified")


def run(args):
    start = time.monotonic()
    entries = port_suite.inputs(args.sources)
    effects = port_suite.dependency_effects(args)
    releases = catalog(entries, args.basin_bucket, args.creatures, effects)
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="joint-", dir=parent))
    print(f"Output {root}", flush=True)
    (directory, reports, members, shared, trial), history = assemble(root, releases, args,
                                                                     native_pins=effects.native_pins)
    rows = []
    status = "verified subset" if args.verify else "generated"
    for name, report in reports.items():
        row = {k: report[k] for k in ("jar", "port", "against") if k in report}
        row.update(attempts=[f"{a['directory']}/{name}" for a in history],
                   status=status if name in members else "review")
        port_suite.summarize(row, report)
        if name in members:
            owned = members[name][1]
            row["optional_variants_absent"] = sum(r["path"] in owned and r.get("status") == "optional absent"
                                                  for r in shared.get("recipes", []))
            for field, key in (("matcher_checks", "recipes"), ("tag_members", "tags"),
                               ("ingredient_review", "ingredient_review"), ("active_path_checks", "filters")):
                row[field] = sum(r["path"] in owned for r in shared.get(key, []))
        rows.append(row)
        print(f"{row['status']}: {name} items={row['items']} blocks={row['blocks']} recipes={row['recipes']} "
              f"mobs={row['mobs']} crops={row['crops']} compostables={row['compostables']} fuels={row['fuels']} "
              f"java_files={row['java_files']} review={row['review']}")
    port_suite.follow_up(root, rows)
    summary = dict(releases=rows, selected=len(members), verified=len(members) if args.verify else 0,
                   checks={k: len(shared.get(k, [])) for k in
                           ("recipes", "tags", "filters", "unlocks", "creatures", "crops", "materials", "item_checks")},
                   seconds=round(time.monotonic() - start, 2))
    if args.verify and trial:
        summary["recipe_status"] = dict(Counter(check["status"] for check in shared.get("recipes", [])))
        summary["tag_status"] = dict(Counter(check["status"] for check in shared.get("tags", [])))
        if args.projects:
            projects = []
            for report, _ in members.values():
                report["gameplay_sha256"] = shared["gameplay_sha256"]
                projects.append(port_sync.sync(args.projects, directory, report, False))
            if args.write:
                projects = [port_sync.sync(args.projects, directory, report, True) for report, _ in members.values()]
            summary["projects"] = projects
        artifacts(root, directory, members, shared)
        if args.local_server:
            play = directory / (directory.name + "-play") if trial.checks else directory
            server = port_server.stage(root, directory, play, args, members, shared)
            print(f'Local server ready. Check it with python scripts/port_server.py "{server}"')
    port_suite.save(root / "summary.json", summary)
    print(f"{len(members)} of {len(rows)} releases contributed native content. "
          "See summary.json, work.json and attempts.json.")
    changed = any(p["changes"] for p in summary.get("projects", ()))
    return int(not trial or (not args.write and changed))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    port_creatures.arguments(parser)
    parser.add_argument("sources", nargs="+", type=Path, help="JAR, ZIP, directory or batch manifest")
    parser.add_argument("--verify", action="store_true", help="build and test on a fresh native server")
    parser.add_argument("--all-stations", action="store_true", help="exercise every supported workstation recipe")
    parser.add_argument("--catalog", action="store_true", help="list generated items in the companion Server Mods tab")
    parser.add_argument("--local-server", action="store_true",
                        help="also stage the tested binaries, mods and local asset archives for private use")
    parser.add_argument("--projects", type=Path, help="compare generated sources and the joint scenario")
    parser.add_argument("--write", action="store_true", help="sync generated sources after the joint trial passes")
    parser.add_argument("--dependency", type=Path, action="append", default=[], help="trusted native .mmc")
    port_suite.asset_options(parser)
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000))
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--port-number", type=int, default=25565)
    args = parser.parse_args(argv)
    if args.write and not args.projects:
        parser.error("--write requires --projects")
    if args.asset_library and not (args.catalog and args.verify):
        parser.error("--asset-library requires --catalog and --verify")
    if (args.projects or args.asset_jar or args.bin_dir or args.local_server or args.plain_properties_provider) and not args.verify:
        parser.error("--projects, --asset-jar, --bin-dir and --local-server require --verify")
    try:
        return run(args)
    except port_suite.ERRORS as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
