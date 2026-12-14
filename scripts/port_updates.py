#!/usr/bin/env python3
"""Prepare verified release pairs for port_batch without changing port pins or source."""

import argparse
import hashlib
import importlib
import json
import re
import subprocess
import sys
from pathlib import Path

from port_jar import MAX_TOTAL, safe_path, write_files

progress = importlib.import_module("port-progress")


def artifact(version, directories, fetch, *, snapshot=False):
    file = progress.primary_file(version)
    digest, size = file["hashes"]["sha512"], file["size"]
    if type(size) is not int or not re.fullmatch(r"[0-9a-f]{128}", digest) or not 0 < size <= MAX_TOTAL:
        raise ValueError(f"{version['id']}: missing digest or invalid artifact size")
    # A release can reuse a filename. A frozen intake also supports data packs.
    suffix = Path(file["filename"]).suffix
    if suffix != ".jar" and not (snapshot and suffix == ".zip"):
        raise ValueError(f"{version['id']}: expected a primary jar" + (" or zip" if snapshot else ""))
    path = safe_path(progress.JARS / "updates" / (digest + suffix))
    # Compare directory entry names literally. Metadata never supplies a filesystem path.
    candidates = (candidate for directory in [*directories, progress.JARS] if directory.is_dir()
                  for candidate in directory.iterdir() if candidate.name == file["filename"])
    for candidate in (path, *candidates):
        if candidate.is_file() and candidate.stat().st_size == size:
            with candidate.open("rb") as stream:
                if hashlib.file_digest(stream, "sha512").hexdigest() != digest:
                    continue
                if not snapshot or candidate == path:
                    return candidate
                stream.seek(0)
                raw = stream.read(size + 1)
                if len(raw) != size or hashlib.sha512(raw).hexdigest() != digest:
                    raise ValueError(f"{candidate}: changed while caching")
                write_files({path: raw})
                return path
    if not fetch:
        raise ValueError(f"{version['id']}: no matching SHA-512 for {file['filename']}. Supply --jars or --fetch")
    if not file["url"].startswith("https://cdn.modrinth.com/"):
        raise ValueError(f"{version['id']}: expected the Modrinth CDN")
    raw = progress.get(file["url"], max_bytes=size)
    if len(raw) != size or hashlib.sha512(raw).hexdigest() != digest:
        raise ValueError(f"{version['id']}: downloaded artifact failed size or SHA-512 verification")
    write_files({path: raw})
    return path


def pair(slug, pin, port, versions, directories, fetch):
    row = progress.release_status(slug, pin, versions)
    matches = row.get("matches", [])
    if len(matches) != 1:
        ids = ", ".join(m["id"] for m in matches)
        raise ValueError(f"{slug}: need one baseline ID for {pin} ({row['status']}). Candidates: {ids or 'none'}")
    before = matches[0]
    if before["id"] == row["id"]:
        print(f"{slug}: current ({row['id']})")
        return None
    changed = [k for k in ("loaders", "minecraft") if set(before[k]) != set(row[k])]
    print(f"{slug}: {before['id']} -> {row['id']} ({row['version']})")
    for key in changed:
        print(f"  Review {key}: {','.join(before[key])} -> {','.join(row[key])}")
    by_id = {v["id"]: v for v in versions}
    old = artifact(by_id[before["id"]], directories, fetch)
    new = artifact(by_id[row["id"]], directories, fetch)
    return {"port": port.as_posix(), "against": old.as_posix(), "jar": new.as_posix()}


def targets(ports, projects):
    result = {}
    for key in ports:
        matches = [(slug, pin, crate) for _, slug, pin, _, crate in progress.PORTS
                   if key in (slug, crate) and slug and crate and pin]
        if not matches:
            raise ValueError(f"{key}: no public pinned port, supply --project SLUG ID PORT")
        for slug, pin, crate in matches:
            result[slug] = (pin, Path("mods", crate))
    for slug, pin, port in projects:
        if not re.fullmatch(r"[A-Za-z0-9_-]+", slug) or slug in result:
            raise ValueError(f"invalid or repeated project: {slug}")
        result[slug] = (pin, Path(port))
    if not result:
        raise ValueError("select a crate, slug or --project")
    for _, port in result.values():
        if not (port / "Cargo.toml").is_file():
            raise ValueError(f"{port}: expected a Rust port with Cargo.toml")
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ports", nargs="*", help="crate or slug from the pack")
    parser.add_argument("--project", nargs=3, action="append", default=[], metavar=("SLUG", "ID", "PORT"),
                        help="compare an exact baseline in this or another port")
    parser.add_argument("--jars", type=Path, action="append", default=[], help="additional read-only jar directory")
    parser.add_argument("--fetch", action="store_true", help="download missing jars into the ignored cache")
    parser.add_argument("--manifest", type=Path, required=True, help="output JSON under cache/")
    args = parser.parse_args(argv)
    try:
        out = safe_path(args.manifest)
        if out.suffix != ".json" or not out.resolve().is_relative_to(Path("cache").resolve()):
            raise ValueError("manifest must be a .json file under cache/")
        entries = []
        for slug, (pin, port) in targets(args.ports, args.project).items():
            entry = pair(slug, pin, port, progress.project_versions(slug), args.jars, args.fetch)
            if entry:
                entries.append(entry)
        write_files({out: (json.dumps(entries, indent=2) + "\n").encode()})
    except (OSError, ValueError, TypeError, KeyError, IndexError, subprocess.CalledProcessError) as error:
        print(f"port_updates: {error}", file=sys.stderr)
        return 1
    if entries:
        print(f'Compare {len(entries)} pairs with python scripts/port_batch.py "{out}" --methods')
    else:
        print("No changed releases.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
