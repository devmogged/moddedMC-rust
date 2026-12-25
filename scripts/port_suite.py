#!/usr/bin/env python3
"""Generate isolated native projects from releases and verify each supported subset."""

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import copy
import threading
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

import port_art
import port_batch
import port_catalog
import port_creatures
import port_effects
import port_filter_probe
import port_item_probe
import port_jar
import port_materials
import port_native
import port_project
import port_recipe_probe
import port_recipes
import port_sync
import port_tags
import port_trial

ERRORS = (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile)
# A saved project workspace and its sources are shared, unlike generated trial directories.
_PROJECT_LOCK = threading.Lock()
ACCEPT = {"recipes": {"matched", "stonecutter output", "smithing output"},
          "tags": port_tags.ACCEPT, "filters": {"enabled", "disabled"}, "materials": {"matches"}}
PROBES = {"recipes": port_recipe_probe, "tags": port_tags, "filters": port_filter_probe,
          "materials": port_materials, "items": port_item_probe}
NO_OPTIONAL_INPUT = "no registered members of an optional ingredient tag"


def inputs(paths):
    entries = []
    for path in paths:
        if path.is_dir():
            entries.extend({"jar": str(p)} for p in sorted(path.iterdir())
                           if p.is_file() and p.suffix.lower() in {".jar", ".zip"})
        elif path.suffix.lower() == ".json":
            manifest = port_jar.decode(path.read_bytes(), path)[0]
            if not isinstance(manifest, list):
                raise ValueError("expected a list of port entries")
            for entry in manifest:
                if not (isinstance(entry, dict) and entry.keys() == {"jar"}
                        and isinstance(entry["jar"], str) and entry["jar"]):
                    port_batch.validate(entry)
                entries.append(entry)
        else:
            entries.append({"jar": str(path)})
    if not entries:
        raise ValueError("no .jar or .zip releases found")
    return entries


def analyze(entries, basin_bucket=None, providers=None):
    """Keep the batch reader. Isolate a bad archive without dropping its neighbors."""
    done = 0
    try:
        pairs = port_native.release_pairs(entries, ("items", "blocks", "crops"), basin_bucket=basin_bucket, providers=providers)
        for pair in pairs:
            yield entries[done], pair
            done += 1
    except ERRORS as error:
        left = entries[done:]
        if not left:
            raise
        if len(left) == 1:
            yield left[0], error
        else:
            mid = len(left) // 2
            yield from analyze(left[:mid], basin_bucket, providers)
            yield from analyze(left[mid:], basin_bucket, providers)


def save(path, content):
    port_jar.write_files({path: (json.dumps(content, sort_keys=True, indent=2) + "\n").encode()})


def summarize(row, report):
    reasons = Counter((r["kind"], r["reason"]) for r in report["review"])
    recipes = {p for p in report["resources"] if p.split("/")[1] == "recipe"}
    stations = {r["path"] for r in (*report["cases"], *report.get("examples", ()))}
    row.update(package=report["package"], sha256=report["sha256"], items=len(report["items"]),
               mobs=len(report.get("creatures", {})), crops=len(report.get("crops", {})),
               mob_goals=sum(map(len, report.get("creature_goals", {}).values())),
               mob_sounds=sum(map(len, report.get("creature_sounds", {}).values())),
               foods=sum("minecraft:food" in i["components"] for i in report["items"].values()),
               compostables=len(report.get("item_maps", {}).get("compost", {})),
               fuels=sum(len(report.get("item_maps", {}).get(k, {})) for k in ("block_fuels", "item_fuels")),
               blocks=len(report["blocks"]), recipes=len(recipes) if "generated" in report or "installed" in report else 0,
               active_data=report["active_data"], unselected=len(report["unselected"]),
               station_recipes=len(recipes & stations), matcher_only=len(recipes - stations),
               inactive=sum(not d["active"] for d in report["conditions"].values()),
               guarded=len(report["conditions"].keys() & set(report["resources"])),
               active_path_checks=len(report.get("filters", ())),
               matcher_checks=len(report.get("recipes", ())),
               ingredient_review=len(report.get("ingredient_review", ())),
               identical_in_dependencies=len(report.get("identical_in_dependencies", ())),
               player_recipes=len(report["cases"]) + len(report.get("examples", ())),
               tag_members=len(report.get("tags", ())), unlocks=len(report.get("unlocks", ())),
               java_files=len(report["java"]), other_data=len(report["other_data"]),
               review=len(report["review"]),
               missing_integrations=sum(r["reason"] == "live check: " + NO_OPTIONAL_INPUT for r in report["review"]),
               common_gaps=[dict(kind=k, reason=r, count=n) for (k, r), n in reasons.most_common(5)])


def missing_products(script, log, cases):
    """Attribute only isolated, completed machine roll checks. Fail closed on setup or bot errors."""
    paths = {c["path"] for c in cases}
    labels = {}
    lines = script.splitlines()
    for i, line in enumerate(lines):
        if (i and lines[i - 1].startswith("# ") and re.fullmatch(
                r"cmd execute if score #hit[0-9_]+ port_(hits|basin|fan) matches 1\.\.", line)):
            path, _, product = lines[i - 1][2:].partition(" ")
            if path in paths:
                labels["> " + line] = path, product
    failures = {}
    lines = log.splitlines()
    if not lines or not re.match(r"\d+ check\(s\) failed; log:", lines[-1]):
        return {}
    count = 0
    for i, line in enumerate(lines):
        if not line.startswith("  FAIL:"):
            continue
        if (i < 2 or lines[i - 2] not in labels or lines[i - 1] != "> await 3 ^Test passed$"
                or line != "  FAIL: no line matches /^Test passed$/"):
            return {}
        count += 1
        path, product = labels[lines[i - 2]]
        failures[path] = f"no observed machine output for {product or path}"
    return failures if count == int(lines[-1].split()[0]) else {}


def optional_inputs(report):
    """Correlate two independent probes from the same boot. Keep every base recipe check."""
    absent, other, missing_items = set(), set(), set()
    for tag in report.get("tags", ()):
        if tag["registry"] != "item":
            continue
        key = "#" + tag["tag"]
        if not tag["required"] and tag["status"] == "optional absent":
            absent.add(key)
            missing_items.add(tag["member"])
        else:
            other.add(key)
    empty = absent - other
    unavailable = {}
    for check in report.get("recipes", ()):
        variation = check.get("variation")
        if variation and variation.get("optional") and variation["choice"] in missing_items:
            nested = variation["choice"].startswith("#")
            if check["status"] == ("unresolved ingredient tag" if nested else "unknown input"):
                check["status"] = "optional absent"
        if not variation and check["status"] == "unresolved ingredient tag":
            # One entire slot must be unavailable. A missing alternative alone
            # is insufficient when another item can satisfy that same slot.
            tags = {cell for cell in check["inputs"] if cell and set(cell.split(",")) <= empty}
            if tags:
                unavailable[check["path"]] = sorted(tags)
    return unavailable


def discrepancies(report, checks, log):
    for kind, groups in checks.items():
        PROBES[kind].apply_results(log, groups)
    unavailable = optional_inputs(report)
    report["unavailable"] = unavailable
    issues = {p: "missing packaged recipe" for p in report.get("unpackaged", ())}
    issues.update((p, "missing or changed reward") for p in report.get("reward_errors", ()))
    for kind, groups in checks.items():
        if kind == "items":
            for result in groups:
                if result["status"] not in {"registered", "match"}:
                    issues.setdefault(result["id"], f'{result["field"]}: {result["status"]}')
            continue
        for group in groups:
            for result in group:
                status, path = result["status"], result["path"]
                if kind == "recipes":
                    if status == "optional absent":
                        continue
                    if status == "selectable conflict" and "polymorph" in report["dependencies"]:
                        continue
                    if status == "unresolved ingredient tag" and path in unavailable:
                        continue
                if status not in ACCEPT[kind]:
                    issues.setdefault(path, status)
    # Still exclude dormant recipes from the verified artifact. An installed
    # package cannot pass verification by depending on an unavailable input.
    for path in unavailable:
        issues.setdefault(path, NO_OPTIONAL_INPUT)
    return issues


def dependency_effects(args):
    providers = port_effects.providers(args.dependency_jar, args.dependency,
                                      plain_pins=getattr(args, "plain_properties_provider", ()))
    args.asset_jar.extend(p for p in args.dependency_jar if p not in args.asset_jar)
    return providers


def asset_options(parser):
    parser.add_argument("--dependency-jar", type=Path, action="append", default=[],
                        help="Java release for a trusted --dependency, supplying item profiles, effects and assets")
    parser.add_argument("--plain-properties-provider", action="append", default=[],
                        metavar="MOD_ID:JAVA_SHA256:MMC_SHA256",
                        help="explicitly pin both canonical dependency artifacts before importing plain block items")
    parser.add_argument("--asset-jar", type=Path, action="append", default=[], help="local assets of a dependency")
    parser.add_argument("--asset-library", type=Path, action="append", default=[],
                        help="search a local directory or release manifest for referenced textures and models")


def select_assets(args, report, trial, members):
    if not trial.catalog:
        return
    sources = [member["jar"] for member, _ in members.values()] + args.asset_jar
    library = [entry["jar"] for entry in inputs(args.asset_library)] if args.asset_library else []
    selected = port_art.resolve(report, sources, args.dependency, library)
    if selected:
        report["asset_dependencies"] = [str(p) for p in selected]
        for path in selected:
            print(f"Using referenced assets from {path.name}", flush=True)


def verify(directory, report, trial, args, project=None, *, members=None):
    if members is None:
        members = {report["package"]: (report, trial.resources)}
        select_assets(args, report, trial, members)
    stage = directory
    builds = trial.packages[1:] if "installed" in report else trial.packages
    manifests = {}
    if project:
        # Explicitly trusted source. Reuse the verifier packages but never the trial library.
        stage = directory / (directory.name + "-project")
        mods = stage / "mods"
        mods.mkdir(parents=True)
        for name in [*report["dependencies"], *trial.packages[1:]]:
            path = directory / "mods" / f"{name}.mmc"
            port_recipes.copy_dependency(path, mods / path.name, trial.native_pins.get(name))
        builds = [report["package"]]
        manifests[report["package"]] = project / "Cargo.toml"

    def check(path):
        if path.stem in members:
            member, expected = members[path.stem]
            if project:
                expected = {p: port_sync.read(project / "resources/data" / p) for p in expected}
            port_recipes.compare_package(path, expected, allow_extra=bool(project))
            with zipfile.ZipFile(path) as archive:
                counts = Counter(archive.namelist())
                for name, digest in member["generated"].items():
                    if not name.startswith("resources/assets/"):
                        continue
                    asset = name.removeprefix("resources/")
                    if counts[asset] != 1 or hashlib.sha256(archive.read(asset)).hexdigest() != digest:
                        raise ValueError(f"{path}: packaged asset differs for {asset}")

    assets = []
    for member, _ in members.values():
        with Path(member["jar"]).open("rb") as release:
            if hashlib.file_digest(release, "sha256").hexdigest() != member["sha256"]:
                raise ValueError("release changed between generation and verification")
        assets.append(member["jar"])
    assets.extend(args.asset_jar)
    assets.extend(report.get("asset_dependencies", ()))

    def inspect_pack(run):
        port_catalog.capture(run, stage, trial.catalog, report)

    capture = inspect_pack if trial.catalog else None
    scenario = directory / ("checks.txt" if trial.checks else "gameplay.txt")
    for name, expected in trial.native_pins.items():
        port_recipes.check_dependency_pin(stage / "mods" / f"{name}.mmc", expected)
    port_trial.build_and_run(stage, builds, scenario, args, assets, report["dependencies"], check, manifests=manifests,
                             capture=None if trial.checks else capture)
    log = (stage / "scenario.log").read_text(encoding="utf-8", errors="replace")
    issues = discrepancies(report, trial.checks, log)
    if trial.checks and not issues:
        # The final gameplay check must pass without the disposable query mods.
        play = stage / (stage.name + "-play")
        mods = play / "mods"
        mods.mkdir(parents=True)
        for name in [*report["dependencies"], *members]:
            path = stage / "mods" / f"{name}.mmc"
            port_recipes.copy_dependency(path, mods / path.name, trial.native_pins.get(name))
        port_trial.build_and_run(play, [], directory / "gameplay.txt", args, assets, capture=capture)
    if project and not issues:
        custom = port_jar.safe_path(project / "tests/extension.txt")
        if custom.is_file():
            extra = stage / (stage.name + "-extra")
            extra.mkdir()
            port_recipes.stage_dependencies([stage / "mods" / f"{p}.mmc"
                                             for p in [*report["dependencies"], *members]], extra, None,
                                            native_pins=trial.native_pins)
            port_trial.build_and_run(extra, [], custom, args, assets)
    return issues


def checked_issues(directory, report, trial, args, *, members=None):
    try:
        return verify(directory, report, trial, args, members=members)
    except RuntimeError:
        play = directory / (directory.name + "-play") if trial.checks else directory
        log = play / "scenario.log"
        if not log.is_file():
            raise
        issues = missing_products((directory / "gameplay.txt").read_text(encoding="utf-8"),
                                  log.read_text(encoding="utf-8", errors="replace"), report["cases"])
        if not issues:
            raise
        return issues


def attempt(root, row, pair, args, *, native_pins=None):
    if isinstance(pair, Exception):
        raise pair
    excluded = {}
    # Removing a bad tag can expose more dependent recipes on the next boot.
    for attempt_no in range(3):
        directory = Path(tempfile.mkdtemp(prefix="case-", dir=root))
        row["attempts"].append(directory.name)
        port_trial.workspace(directory)
        report, trial = port_project.generate(directory, pair, args.dependency, excluded,
                                              installed=args.verify_installed, all_stations=args.all_stations,
                                              catalog=args.catalog, native_pins=native_pins,
                                              mixed_repeats=getattr(args, "probe_mixed_repeats", False))
        if "installed" in report:
            row["installed"] = report["installed"]
        port_tags.show_preflight(report)
        save(directory / "evidence.json", report)
        summarize(row, report)
        if not trial:
            row["status"] = "review"
            return
        if not (args.verify or args.verify_installed):
            row["status"] = "generated"
            return
        issues = checked_issues(directory, report, trial, args)
        row["selectable_checks"] = sum(r.get("status") == "selectable conflict" for r in report.get("recipes", ()))
        row["optional_absent"] = sum(r.get("status") == "optional absent" for r in report.get("tags", ()))
        row["optional_variants_absent"] = sum(r.get("status") == "optional absent" for r in report.get("recipes", ()))
        report["discrepancies"] = issues
        if "tag_preflight" in report:
            report["tag_comparison"] = port_tags.compare_preflight(report["tag_preflight"], issues)
        save(directory / "evidence.json", report)
        if issues:
            if changed := issues.keys() & report["items"].keys():
                key = min(changed)
                raise ValueError(f"{key} {issues[key]} in {directory.name}/evidence.json")
            if changed := issues.keys() & report["blocks"].keys():
                raise ValueError(f"review material for {min(changed)} in {directory.name}/evidence.json")
            if args.verify_installed or attempt_no == 2 or issues.keys() & excluded.keys():
                raise ValueError(f"{len(issues)} discrepancies remain in {directory.name}/evidence.json")
            excluded.update({path: "live check: " + reason for path, reason in issues.items()})
            row["excluded_after_check"] = len(excluded)
            continue
        if args.verify_installed:
            row["status"] = "verified installed subset"
            return
        stage = directory
        if args.projects:
            with _PROJECT_LOCK:
                row["project"] = port_sync.sync(args.projects, directory, report, args.write)
                project = row["project"]
                print(f"{project['directory']}  {len(project['changes'])} file changes, "
                      f"preserved {len(project['preserved'])} custom entry points", flush=True)
                if args.trust_projects and (args.write or not project["changes"]):
                    errors = verify(directory, report, trial, args, Path(project["directory"]))
                    save(directory / "project-evidence.json", dict(report, discrepancies=errors))
                    if errors:
                        raise ValueError(f"saved project differs on {len(errors)} resources, see project-evidence.json")
                    stage = directory / (directory.name + "-project")
                    project["tested"] = True
        source = stage / "mods" / (report["package"] + ".mmc")
        result = directory / "verified" / source.name
        result.parent.mkdir()
        shutil.copyfile(source, result)
        with result.open("rb") as file:
            row["artifact_sha256"] = hashlib.file_digest(file, "sha256").hexdigest()
        row.update(status="verified subset", artifact=result.relative_to(root).as_posix())
        return


def follow_up(root, results):
    """Give the planner just the remaining releases and rank shared gaps by distinct ports."""
    gaps = defaultdict(lambda: defaultdict(list))
    plan, retry = [], []
    for row in results:
        entry = {k: row[k] for k in ("port", "jar", "against") if k in row}
        if row["status"] == "failed":
            retry.append(entry)
            continue
        port = entry.setdefault("port", "mods/" + row["package"].removeprefix("generated-"))
        if (row["status"] == "review" or any(row[k] for k in
                ("java_files", "other_data", "review", "ingredient_review", "inactive", "unselected", "matcher_only"))):
            plan.append(entry)
        evidence = root / row["attempts"][-1] / "evidence.json"
        report = json.loads(evidence.read_bytes())
        for issue in report["review"]:
            gaps[issue["kind"], issue["reason"]][port].append(issue["path"])
        for issue in report.get("sample_review", ()):
            gaps["station/" + issue["kind"], issue["reason"]][port].append(issue["path"])
    work = [dict(kind=kind, reason=reason, entries=sum(map(len, ports.values())),
                 examples={p: paths[0] for p, paths in ports.items()}) for (kind, reason), ports in gaps.items()]
    work.sort(key=lambda job: (-len(job["examples"]), -job["entries"], job["kind"], job["reason"]))
    save(root / "work.json", work)
    if plan:
        save(root / "plan.json", plan)
    if retry:
        save(root / "retry.json", retry)


def run(args):
    entries = inputs(args.sources)
    jobs = max(1, int(getattr(args, "jobs", 1) or 1))
    if jobs > 1 and len(entries) > 1:
        base_port = int(getattr(args, "port_number", 25565))
        last_port = base_port + (min(len(entries), port_native.MAX_BATCH) - 1) * 4
        if not 1 <= base_port or last_port + 1 > 65535:
            raise ValueError("port range exhausted for parallel --jobs")
    providers = dependency_effects(args)
    creatures = port_creatures.bind(entries, args.creatures)
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="suite-", dir=parent))
    results = []
    start = time.monotonic()
    print(f"Output {root}", flush=True)
    fields = ("items", "foods", "blocks", "crops", "mobs", "recipes", "guarded", "inactive", "player_recipes", "unlocks", "tag_members",
              "java_files", "review")
    summary_lock = threading.Lock()
    totals = Counter()

    def _run_one(entry, pair, port_offset):
        row = dict(entry, attempts=[])
        worker_args = args
        if port_offset:
            worker_args = copy.copy(args)
            base_port = int(getattr(args, "port_number", 25565))
            worker_args.port_number = base_port + port_offset
        try:
            if not isinstance(pair, Exception):
                port_creatures.attach(pair, creatures)
            attempt(root, row, pair, worker_args, native_pins=providers.native_pins)
        except ERRORS as error:
            row.update(status="failed", error=str(error)[:1024])
        detail = row["error"] if "error" in row else " ".join(f"{k}={row[k]}" for k in fields)
        with summary_lock:
            results.append(row)
            print(f"{row['status']}: {row.get('package', row['jar'])} {detail}", flush=True)
            totals.clear()
            totals.update(r["status"] for r in results)
            save(root / "summary.json", dict(releases=results, totals=totals,
                                              seconds=round(time.monotonic() - start, 2)))

    for first in range(0, len(entries), port_native.MAX_BATCH):
        batch = list(analyze(entries[first:first + port_native.MAX_BATCH], args.basin_bucket, providers))
        if jobs == 1 or len(batch) <= 1:
            for entry, pair in batch:
                _run_one(entry, pair, 0)
        else:
            with ThreadPoolExecutor(max_workers=min(jobs, len(batch))) as pool:
                futs = [
                    pool.submit(_run_one, entry, pair, idx * 4)
                    for idx, (entry, pair) in enumerate(batch)
                ]
                for fut in as_completed(futs):
                    fut.result()
    follow_up(root, results)
    print(f"{len(results)} releases, {dict(totals)}. See {root / 'summary.json'} for exceptions.")
    drift = not args.write and any(r.get("project", {}).get("changes") for r in results)
    if args.projects and (totals["review"] or drift):
        return 1
    if args.verify_installed and totals["review"]:
        return 1
    return 1 if totals["failed"] or (args.verify and not totals["verified subset"]) else 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    port_creatures.arguments(parser)
    parser.add_argument("sources", nargs="+", type=Path, help="release JAR, ZIP, flat directory or port_batch manifest")
    parser.add_argument("--all-stations", action="store_true", help="exercise every supported workstation recipe")
    parser.add_argument("--probe-mixed-repeats", action="store_true",
                        help="verify one mixed concrete choice for each repeated crafting ingredient with proven tags")
    parser.add_argument("--catalog", action="store_true", help="list generated items in the companion Server Mods tab")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--verify", action="store_true", help="build and run generated checks on a fresh native server")
    mode.add_argument("--verify-installed", type=Path, metavar="MODS",
                      help="replay generated checks against trusted .mmc files named by a local port manifest")
    parser.add_argument("--projects", type=Path, help="compare verified source with a persistent workspace")
    parser.add_argument("--write", action="store_true", help="apply safe changes to --projects after verification")
    parser.add_argument("--trust-projects", action="store_true",
                        help="also build and execute the saved Rust code and its optional tests/extension.txt")
    parser.add_argument("--basin-bucket", type=int, choices=(1000, 81000),
                        help="confirmed units per bucket for separate fluid inputs and inline Fabric fluids")
    parser.add_argument("--dependency", type=Path, action="append", default=[], help="trusted local native .mmc")
    asset_options(parser)
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--port-number", type=int, default=25565)
    parser.add_argument("-j", "--jobs", type=int, default=1, help="parallel suite workers (each gets an isolated port)")
    args = parser.parse_args(argv)
    if args.probe_mixed_repeats and not (args.verify or args.verify_installed):
        parser.error("--probe-mixed-repeats requires --verify or --verify-installed")
    if args.catalog and args.verify_installed:
        parser.error("--catalog generates assets and cannot change installed mods")
    if args.asset_library and not (args.catalog and args.verify):
        parser.error("--asset-library requires --catalog and --verify")
    if (args.write or args.trust_projects) and not args.projects:
        parser.error("--write and --trust-projects require --projects")
    if args.projects and not args.verify:
        parser.error("--projects requires --verify")
    if not (args.verify or args.verify_installed) and (args.bin_dir or args.asset_jar):
        parser.error("--bin-dir and --asset-jar require verification")
    try:
        return run(args)
    except ERRORS as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
