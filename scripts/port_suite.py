#!/usr/bin/env python3
"""Generate isolated native projects from releases and verify each supported subset."""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from collections import Counter
from pathlib import Path

import port_batch
import port_jar
import port_native
import port_project
import port_recipe_probe
import port_recipes
import port_tags
import port_trial

ERRORS = (OSError, ValueError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile)
ACCEPT = {"recipes": {"matched", "stonecutter output", "smithing output"},
          "tags": {"present", "optional absent"}}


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
                port_batch.validate(entry)
                entries.append(entry)
        else:
            entries.append({"jar": str(path)})
    if not entries:
        raise ValueError("no .jar or .zip releases found")
    return entries


def analyze(entries):
    """Keep the batch reader. Isolate a bad archive without dropping its neighbors."""
    try:
        pairs = list(port_native.release_pairs(entries, ("items", "blocks")))
    except ERRORS as error:
        if len(entries) == 1:
            yield entries[0], error
        else:
            mid = len(entries) // 2
            yield from analyze(entries[:mid])
            yield from analyze(entries[mid:])
    else:
        yield from zip(entries, pairs, strict=True)


def save(path, content):
    port_jar.write_files({path: (json.dumps(content, sort_keys=True, indent=2) + "\n").encode()})


def summarize(row, report):
    reasons = Counter((r["kind"], r["reason"]) for r in report["review"])
    row.update(package=report["package"], sha256=report["sha256"], items=len(report["items"]),
               foods=sum("minecraft:food" in i["components"] for i in report["items"].values()),
               blocks=len(report["blocks"]), recipes=sum(p.split("/")[1] == "recipe" for p in report["resources"])
               if "generated" in report else 0, matcher_checks=len(report.get("recipes", ())),
               player_recipes=len(report["cases"]) + len(report.get("examples", ())),
               tag_members=len(report.get("tags", ())),
               java_files=len(report["java"]), other_data=len(report["other_data"]),
               review=len(report["review"]),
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


def verify(directory, report, trial, args):
    package = report["package"]

    def check(path):
        if path.stem == package:
            port_recipes.compare_package(path, trial.resources)

    assets = [report["jar"], *args.asset_jar]
    scenario = directory / ("checks.txt" if trial.checks else "gameplay.txt")
    port_trial.build_and_run(directory, trial.packages, scenario, args, assets, report["dependencies"], check)
    log = (directory / "scenario.log").read_text(encoding="utf-8", errors="replace")
    issues = {}
    for kind, groups in trial.checks.items():
        probe = port_recipe_probe if kind == "recipes" else port_tags
        probe.apply_results(log, groups)
        for group in groups:
            for result in group:
                if result["status"] not in ACCEPT[kind]:
                    issues[result["path"]] = result["status"]
    if trial.checks and not issues:
        # The final gameplay check must pass without the disposable query mods.
        play = directory / (directory.name + "-play")
        mods = play / "mods"
        mods.mkdir(parents=True)
        for name in [*report["dependencies"], package]:
            shutil.copyfile(directory / "mods" / f"{name}.mmc", mods / f"{name}.mmc")
        port_trial.build_and_run(play, [], directory / "gameplay.txt", args, assets)
    return issues


def attempt(root, row, pair, args):
    if isinstance(pair, Exception):
        raise pair
    excluded = {}
    # Removing a bad tag can expose more dependent recipes on the next boot.
    for attempt_no in range(3):
        directory = Path(tempfile.mkdtemp(prefix="case-", dir=root))
        row["attempts"].append(directory.name)
        port_trial.workspace(directory)
        report, trial = port_project.generate(directory, pair, args.dependency, excluded)
        save(directory / "evidence.json", report)
        summarize(row, report)
        if not trial:
            row["status"] = "review"
            return
        if not args.verify:
            row["status"] = "generated"
            return
        try:
            issues = verify(directory, report, trial, args)
        except RuntimeError:
            play = directory / (directory.name + "-play") if trial.checks else directory
            log = play / "scenario.log"
            if not log.is_file():
                raise
            issues = missing_products((directory / "gameplay.txt").read_text(encoding="utf-8"),
                                      log.read_text(encoding="utf-8", errors="replace"), report["cases"])
            if not issues:
                raise
        report["discrepancies"] = issues
        save(directory / "evidence.json", report)
        if issues:
            if attempt_no == 2 or issues.keys() & excluded.keys():
                raise ValueError(f"{len(issues)} discrepancies remain in {directory.name}/evidence.json")
            excluded.update({path: "live check: " + reason for path, reason in issues.items()})
            row["excluded_after_check"] = len(excluded)
            continue
        source = directory / "mods" / (report["package"] + ".mmc")
        result = directory / "verified" / source.name
        result.parent.mkdir()
        shutil.copyfile(source, result)
        with result.open("rb") as file:
            row["artifact_sha256"] = hashlib.file_digest(file, "sha256").hexdigest()
        row.update(status="verified subset", artifact=result.relative_to(root).as_posix())
        return


def run(args):
    entries = inputs(args.sources)
    parent = port_trial.ROOT / "cache/port-trials"
    parent.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="suite-", dir=parent))
    results = []
    start = time.monotonic()
    print(f"Output {root}", flush=True)
    for first in range(0, len(entries), 8):
        for entry, pair in analyze(entries[first:first + 8]):
            row = dict(entry, attempts=[])
            results.append(row)
            try:
                attempt(root, row, pair, args)
            except ERRORS as error:
                row.update(status="failed", error=str(error)[:1024])
            detail = row.get("error") or " ".join(f"{k}={row[k]}" for k in
                                                    ("items", "foods", "blocks", "recipes", "tag_members",
                                                     "java_files", "review"))
            print(f"{row['status']}: {row.get('package', row['jar'])} {detail}", flush=True)
            totals = Counter(r["status"] for r in results)
            save(root / "summary.json", dict(releases=results, totals=totals,
                                              seconds=round(time.monotonic() - start, 2)))
    print(f"{len(results)} releases, {dict(totals)}. See {root / 'summary.json'} for exceptions.")
    return 1 if totals["failed"] else 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sources", nargs="+", type=Path, help="release JAR, ZIP, flat directory or port_batch manifest")
    parser.add_argument("--verify", action="store_true", help="build and run generated checks on a fresh native server")
    parser.add_argument("--dependency", type=Path, action="append", default=[], help="trusted local native .mmc")
    parser.add_argument("--asset-jar", type=Path, action="append", default=[], help="local assets of dependencies")
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--port-number", type=int, default=25565)
    args = parser.parse_args(argv)
    if not args.verify and (args.bin_dir or args.asset_jar):
        parser.error("--bin-dir and --asset-jar require --verify")
    try:
        return run(args)
    except ERRORS as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
