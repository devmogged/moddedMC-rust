#!/usr/bin/env python3
"""Rank shared work and test generated native ports without modifying existing ports."""

import argparse
import json
import subprocess
import sys
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

from port_jar import Release, decode, local_data, plan, reason


def family(path, value):
    _, kind, rest = path.split("/", 2)
    if kind in {"tags", "worldgen"}:
        return kind + "/" + rest.split("/", 1)[0]
    if isinstance(value, dict):
        if kind == "advancement" and rest.startswith("recipes/"):
            return "advancement/recipes"
        if kind in {"recipe", "loot_table"} and isinstance(value.get("type"), str):
            return kind + "/" + value["type"]
    return kind


def validate(entry):
    if (not isinstance(entry, dict) or not {"port", "jar"} <= entry.keys()
            or entry.keys() - {"port", "jar", "against"}
            or not all(isinstance(v, str) and v for v in entry.values())):
        raise ValueError("expected port, jar and optionally against as paths")


def inspect(entry, allowed):
    validate(entry)
    port = Path(entry["port"])
    if not (port / "Cargo.toml").is_file():
        raise ValueError(f"{port}: expected a Rust port with Cargo.toml")
    release = Release(entry["jar"])
    before = Release(entry["against"]) if "against" in entry else None
    changes = list(release.changes(before))
    data = [row["path"] for row in changes if row["kind"] == "data"]
    if before:
        # Compare previous and current releases against local edits exactly as --write would.
        rows = [row for row, _ in plan(release, before, port, data, allowed)]
    else:
        # A pack scan only reports absent paths. A hand port may have adapted the schema.
        local = local_data(port)
        rows = []
        for name in data:
            if name in local and name not in release.issues:
                continue
            status = release.issues.get(name) or reason(name, release.data[name][0], allowed) or "add"
            rows.append({"path": name, "status": status})
    candidates = []
    for row in rows:
        if row["status"] in {"match", "absent"}:
            continue
        name = row["path"]
        value = (release.data if name in release.data else before.data)[name][0]
        candidates.append(dict(row, family=family(name, value)))
    return dict(entry, sha256=release.sha256, previous_sha256=before.sha256 if before else None,
                entries=dict(Counter(row["kind"] for row in changes)), candidates=candidates)


def scan(entries, allowed):
    if not isinstance(entries, list) or not entries:
        raise ValueError("expected a nonempty JSON array of releases")
    reports, groups, seen = [], defaultdict(Counter), set()
    for entry in entries:
        report = inspect(entry, allowed)
        key = (Path(report["port"]).resolve(), report["sha256"])
        if key in seen:
            raise ValueError(f"duplicate release for {entry['port']}: {entry['jar']}")
        seen.add(key)
        reports.append(report)
        for row in report["candidates"]:
            groups[row["family"], row["status"]][report["port"]] += 1
    families = [dict(family=kind, status=status, total=sum(ports.values()), ports=dict(ports))
                for (kind, status), ports in sorted(groups.items())]
    families.sort(key=lambda g: (-len(g["ports"]), -g["total"]))
    return {"families": families, "releases": reports}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path, help="JSON list of {port, jar, [against]} relative to the working directory")
    parser.add_argument("--recipe-type", action="append", default=[], help="allow a reviewed serializer")
    parser.add_argument("--json", action="store_true", help="include exact candidate paths and release digests")
    parser.add_argument("--limit", type=int, default=20, help="maximum number of summary rows")
    parser.add_argument("--trial", action="store_true", help="build and exercise isolated generated ports")
    parser.add_argument("--blocks", action="store_true", help="trial generated blocks with placement, loot and restart")
    parser.add_argument("--eat", action="store_true", help="also verify nutrition and saturation in Survival")
    parser.add_argument("--bin-dir", type=Path, help="directory containing pack-dev and moddedmc-bot")
    parser.add_argument("--port-number", type=int, default=25565, help="trial server port")
    args = parser.parse_args(argv)
    if args.limit < 1:
        parser.error("--limit must be positive")
    if (args.blocks or args.eat or args.bin_dir) and not args.trial:
        parser.error("--blocks, --eat and --bin-dir require --trial")
    if args.blocks and args.eat:
        parser.error("--eat requires an item trial")
    if args.trial and args.recipe_type:
        parser.error("--recipe-type is for data scans")
    try:
        entries, _ = decode(args.manifest.read_bytes(), args.manifest)
        if args.trial:
            from port_trial import trial
            if not isinstance(entries, list) or not entries:
                raise ValueError("expected a nonempty JSON array of releases")
            for entry in entries:
                validate(entry)
            return trial(entries, args)
        report = scan(entries, set(args.recipe_type))
    except (OSError, ValueError, zipfile.BadZipFile, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(report, sort_keys=True, indent=2))
    else:
        print(f"{len(entries)} releases. Missing paths and release changes are candidates, not gameplay failures.")
        print("Ports  Files  Family, status and examples")
        for row in report["families"][:args.limit]:
            ports = Counter(row["ports"])
            examples = ", ".join(f"{Path(p).name} ({n})" for p, n in ports.most_common(3))
            print(f"{len(ports):5}  {row['total']:5}  {row['family']} [{row['status']}]  {examples}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
