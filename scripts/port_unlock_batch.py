"""Plan, import and exercise plain recipe unlocks across existing native ports."""

import argparse
import json
import sys
import zipfile
from collections import Counter
from pathlib import Path

import port_batch
import port_crafting
import port_jar
import port_project
import port_unlocks


def plan(entries, extra):
    if not isinstance(entries, list) or not entries:
        raise ValueError("expected a nonempty port manifest")
    packages, sources, tasks, reports = {}, {}, {}, []
    for entry in entries:
        port_batch.validate(entry)
        if "against" in entry:
            raise ValueError("use port_jar.py for release updates")
        root = Path(entry["port"])
        if not port_jar.safe_path(root / "Cargo.toml").is_file():
            raise ValueError(f"{root}: expected a Rust crate")
        package = port_project.installed_name(entry)
        if package in packages and packages[package] != root:
            raise ValueError(f"ambiguous package {package}")
        packages[package] = root
        sources[root] = port_crafting.tag_examples(root)
    for package in extra:
        if port_project.installed_name({"port": package}) != package or package in packages:
            raise ValueError(f"invalid or duplicate additional package {package}")
        packages[package] = Path("mods") / package
        sources[packages[package]] = port_crafting.tag_examples(packages[package])
    tags = {}
    for source in sources.values():
        tags.update(source)
    for entry in entries:
        release = port_jar.Release(entry["jar"])
        port = Path(entry["port"])
        examples = tags | sources[port]
        paths = sorted(p for p, (v, _) in release.data.items() if port_unlocks.recipe_unlock(p, v))
        cases, review = [], []
        for row, local in port_jar.plan(release, None, port, paths, set()):
            path = row["path"]
            if row["status"] not in {"add", "match", "update"}:
                review.append(row)
                continue
            value, raw = release.data[path]
            try:
                if len(tasks) >= 4096:
                    raise ValueError("advancement scenario limit")
                case = port_unlocks.example(path, value, examples)
            except ValueError as error:
                review.append(dict(path=path, status=str(error)[:512]))
                continue
            advancement = case["advancement"]
            if advancement in tasks:
                raise ValueError(f"ambiguous advancement {advancement}")
            cases.append(dict(case, status=row["status"]))
            tasks[advancement] = (local or port / "resources/data" / path, raw, row["status"])
        reports.append(dict(entry, sha256=release.sha256, cases=cases, review=review))
    changes = {path: raw for path, raw, state in tasks.values() if state != "match"}
    return list(packages), reports, changes


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--with-package", action="append", default=[], help="additional test and tag dependency")
    parser.add_argument("--scenario", type=Path, help="write a new pickup scenario for the reviewed selection")
    parser.add_argument("--json", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="apply only clean additions and canonical conversions")
    mode.add_argument("--check", action="store_true", help="fail on missing or outdated supported unlocks")
    args = parser.parse_args(argv)
    try:
        entries = port_jar.decode(args.manifest.read_bytes(), args.manifest)[0]
        packages, reports, changes = plan(entries, args.with_package)
        cases = [c for r in reports for c in r["cases"]]
        pending = changes.copy() if args.write else {}
        if args.scenario:
            if not cases or args.scenario.exists() or args.scenario.suffix != ".txt":
                raise ValueError("select a nonempty batch and a new .txt scenario")
            pending[args.scenario] = port_project.scenario(packages, {}, {}, {}, [port_unlocks.steps(cases)])
        if args.json:
            print(json.dumps(reports, sort_keys=True, indent=2))
        else:
            for result in reports:
                counts = Counter(c["status"] for c in result["cases"])
                print(result["port"], dict(counts), len(result["review"]), "for review")
            print(f"{len(cases)} pickup checks, {len(changes)} changes. Use --json to inspect skipped cases.")
        port_jar.write_files(pending)
        drift = any(row["status"] in {"local edit", "missing staged reward"}
                    for r in reports for row in r["review"])
        return int(args.check and bool(changes or drift))
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
