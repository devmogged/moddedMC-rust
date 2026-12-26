#!/usr/bin/env python3
"""Freeze local JARs, exact Modrinth releases or a server pack into importer manifests."""

import argparse
import datetime
import hashlib
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path
from urllib.parse import quote, unquote

import port_updates
from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, decode, identifier, safe_path, write_files

progress = port_updates.progress
ID = re.compile(r"[A-Za-z0-9_-]{1,64}")
CDN = re.compile(r"https://cdn\.modrinth\.com/data/([A-Za-z0-9_-]+)/versions/([A-Za-z0-9_-]+)/([^/?#]+)")
LIMIT = 4096


def key(value):
    if not isinstance(value, str) or not ID.fullmatch(value):
        raise ValueError(f"invalid Modrinth ID {value!r}")
    return value


def name(value):
    if (not isinstance(value, str) or not value or len(value) > 512 or value in {".", ".."}
            or any(c in value for c in '/\\:\x00') or not value.isprintable()):
        raise ValueError("invalid download name")
    return value


def cdn(url):
    match = CDN.fullmatch(url)
    if not match:
        raise ValueError("expected a Modrinth CDN release URL")
    project, version, leaf = match.groups()
    # Only the verified CDN and an escaped, single path component reach curl.
    leaf = name(unquote(leaf, errors="strict"))
    return key(project), key(version), f"https://cdn.modrinth.com/data/{project}/versions/{version}/{quote(leaf)}"


def index(pack, include_optional):
    """Read the index only. Configs, overrides and third-party downloads stay visible."""
    with zipfile.ZipFile(pack) as archive:
        entries = archive.infolist()
        indexes = [e for e in entries if e.orig_filename == "modrinth.index.json"]
        if len(entries) > MAX_ENTRIES or len(indexes) != 1 or indexes[0].file_size > MAX_MEMBER:
            raise ValueError("expected a single bounded modrinth.index.json")
        data, _ = decode(archive.read(indexes[0]), pack)
        overrides = sorted(e.filename for e in entries if not e.is_dir() and e not in indexes)
    if (not isinstance(data, dict) or type(data.get("formatVersion")) is not int or data["formatVersion"] != 1
            or data.get("game") != "minecraft" or not isinstance(data.get("files"), list)
            or not isinstance(data.get("dependencies"), dict) or not data["dependencies"].get("minecraft")
            or len(data["files"]) > LIMIT):
        raise ValueError("expected a Minecraft format 1 pack with at most 4096 files")
    releases, skipped, seen = [], [], set()
    for entry in data["files"]:
        path = entry["path"]
        parts = path.split("/")
        if path.casefold() in seen or len(path) > 1024:
            raise ValueError(f"duplicate or invalid pack path {path!r}")
        for part in parts:
            name(part)
        seen.add(path.casefold())
        side = entry.get("env", {}).get("server", "required")
        if side not in ("unsupported", "optional", "required"):
            raise ValueError(f"invalid server side for {path}")
        if side == "unsupported" or (side == "optional" and not include_optional):
            skipped.append(dict(path=path, reason=f"server {side}"))
            continue
        if not ((parts[:-1] == ["mods"] and path.endswith(".jar"))
                or (parts[:-1] in (["datapacks"], ["world", "datapacks"]) and path.endswith(".zip"))):
            skipped.append(dict(path=path, reason="review other pack content"))
            continue
        if not isinstance(entry.get("downloads"), list):
            raise ValueError(f"invalid download list for {path}")
        urls = [u for u in entry["downloads"] if isinstance(u, str) and CDN.fullmatch(u)]
        if not urls:
            skipped.append(dict(path=path, reason="no Modrinth CDN file"))
            continue
        project, version, url = cdn(urls[0])
        releases.append(dict(project=project, version=version, filename=parts[-1], url=url,
                             sha512=entry["hashes"]["sha512"], size=entry["fileSize"], server=side))
    return dict(releases=releases, skipped=skipped, overrides=overrides, environment=data["dependencies"])


def listed(resource, ids):
    """Use bulk lookups, never a search result or an approximate version string."""
    found = {}
    for start in range(0, len(ids), 50):
        batch = ids[start:start + 50]
        params = quote(json.dumps(batch, separators=(",", ":")))
        url = f"https://api.modrinth.com/v2/{resource}?ids={params}"
        for record in decode(progress.get(url, max_bytes=MAX_MEMBER), resource)[0]:
            identity = key(record["id"])
            if identity in found or identity not in batch:
                raise ValueError(f"unexpected {resource} response for {identity}")
            found[identity] = record
        if missing := set(batch) - found.keys():
            raise ValueError(f"missing {resource} response for {min(missing)}")
    return found


def catalog(ids, slugs, minecraft, loader):
    if len(ids) + len(slugs) > LIMIT:
        raise ValueError("too many inputs")
    ids = [key(v) for v in ids]
    versions = listed("versions", ids)
    chosen = [versions[v] for v in ids]
    for slug in slugs:
        options = [v for v in progress.project_versions(key(slug))
                   if v["status"] == "listed" and v["version_type"] == "release"
                   and (not minecraft or minecraft in v["game_versions"])
                   and (not loader or loader in v["loaders"])]
        if not options:
            raise ValueError(f"{slug}: no stable release matches the requested environment")
        chosen.append(max(options, key=lambda v: (datetime.datetime.fromisoformat(
            v["date_published"].replace("Z", "+00:00")), v["id"])))
    projects = listed("projects", sorted({key(v["project_id"]) for v in chosen}))
    releases, skipped = [], []
    for version in chosen:
        project = projects[version["project_id"]]
        if project.get("server_side") == "unsupported":
            skipped.append(dict(project=project["slug"], version=version["id"], reason="server unsupported"))
            continue
        file = progress.primary_file(version)
        required = [dict(project=d.get("project_id"), version=d.get("version_id"))
                    for d in version["dependencies"] if d["dependency_type"] == "required"]
        releases.append(dict(project=project["id"], version=version["id"], slug=project["slug"],
                             license=project["license"]["id"], filename=file["filename"], url=file["url"],
                             sha512=file["hashes"]["sha512"], size=file["size"], required=required,
                             loader=version["loaders"], minecraft=version["game_versions"]))
    return dict(releases=releases, skipped=skipped)


def validate(row):
    project, version, _ = cdn(row["url"])
    if project != row["project"] or version != row["version"]:
        raise ValueError(f"{project}: release identity differs from its CDN URL")
    if not name(row["filename"]).endswith((".jar", ".zip")):
        raise ValueError(f"{project}: expected a JAR or data pack ZIP")
    if type(row["size"]) is not int or not 0 < row["size"] <= MAX_TOTAL:
        raise ValueError(f"{project}: invalid artifact size")
    if not re.fullmatch(r"[a-f0-9]{128}", row["sha512"]):
        raise ValueError(f"{project}: expected a SHA-512 digest")
    return project


def records(document):
    rows = document["releases"]
    if not isinstance(rows, list) or not 0 < len(rows) <= LIMIT:
        raise ValueError("expected 1 to 4096 server releases")
    result = {validate(row): row for row in rows}
    if len(result) != len(rows):
        raise ValueError("select one release per project")
    if sum(row["size"] for row in rows) > 4 << 30:
        raise ValueError("over 4 GiB of artifacts, split this intake")
    return result


def cached(row, args):
    _, _, url = cdn(row["url"])
    file = dict(filename=row["filename"], url=url, hashes={"sha512": row["sha512"]}, size=row["size"], primary=True)
    version = dict(id=row["version"], files=[file])
    return port_updates.artifact(version, args.jars, args.fetch, snapshot=True)


def port_name(row):
    # A project ID is stable even if the pack installer changes local filenames.
    slug = row.get("slug")
    for _, project, _, _, crate in progress.PORTS:
        if slug and slug == project and crate:
            return crate
    if slug and re.fullmatch(r"[a-z][a-z0-9_-]{0,51}", slug) and identifier(slug):
        return slug
    return "mr-" + hashlib.sha256(row["project"].encode()).hexdigest()[:16]


def unresolved(rows):
    by_version = {r["version"]: r for r in rows.values()}
    gaps = []
    for project, row in rows.items():
        for dep in row.get("required", []):
            found = rows.get(dep["project"]) if dep["project"] else by_version.get(dep["version"])
            if not found or (dep["version"] and dep["version"] != found["version"]):
                gaps.append(dict(source=project, **dep))
    return gaps


def frozen(path):
    if path.stat().st_size > MAX_MEMBER:
        raise ValueError("oversized intake lock")
    data = decode(path.read_bytes(), path)[0]
    if not isinstance(data, dict) or type(data.get("format")) is not int or data["format"] != 1:
        raise ValueError(f"{path}: expected an intake lock")
    return data


def save(document, args):
    current = records(document)
    before = records(frozen(args.against)) if args.against else {}
    manifest, changes = [], []
    for project, row in current.items():
        previous = before.get(project)
        entry = dict(port="mods/" + port_name(row), jar=cached(row, args).as_posix())
        manifest.append(entry)
        if previous:
            if previous["sha512"] == row["sha512"]:
                continue
            entry["against"] = cached(previous, args).as_posix()
        changes.append(entry)
    pending = unresolved(current)
    lock = dict(document, format=1, missing_dependencies=pending, removed=sorted(before.keys() - current.keys()))
    outputs = {"intake.lock.json": lock, "manifest.json": manifest, "changed.json": changes}
    write_files({args.out / k: (json.dumps(v, sort_keys=True, indent=2) + "\n").encode()
                 for k, v in outputs.items()})
    print(f"{len(manifest)} verified archives, {len(changes)} new or changed, {len(lock['removed'])} removed.")
    print(f"{len(document['skipped'])} skipped, {len(document.get('overrides', []))} embedded files, "
          f"{len(pending)} unresolved required dependencies. See {args.out / 'intake.lock.json'}.")
    if args.plan:
        import port_intake_plan
        return port_intake_plan.run(args.out, port_intake_plan.groups(changes),
                                    dict(skipped=len(document["skipped"]), removed=len(lock["removed"]),
                                         missing_dependencies=len(pending), overrides=len(lock.get("overrides", []))))
    print(f'python scripts/port_suite.py "{args.out / "manifest.json"}"')
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("versions", nargs="*", help="exact Modrinth version IDs")
    parser.add_argument("--project", action="append", default=[], help="latest listed stable release by slug or ID")
    parser.add_argument("--minecraft", help="require this game version for --project")
    parser.add_argument("--loader", help="require this loader for --project")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--local", type=Path, action="append", metavar="JAR_OR_DIR",
                      help="queue local JARs offline (repeat for multiple files or flat directories)")
    mode.add_argument("--mrpack", type=Path, help="read a local pack's Modrinth index")
    mode.add_argument("--locked", type=Path, help="replay a prior intake without metadata requests")
    parser.add_argument("--include-optional", action="store_true", help="include optional server mods in --mrpack")
    parser.add_argument("--against", type=Path, help="previous intake.lock.json to compare")
    parser.add_argument("--plan", action="store_true", help="run full read-only plans on new and changed releases")
    parser.add_argument("--jars", type=Path, action="append", default=[], help="search another local archive directory")
    parser.add_argument("--fetch", action="store_true", help="fetch missing artifacts from the Modrinth CDN")
    parser.add_argument("--out", required=True, type=Path, help="new directory under cache/")
    args = parser.parse_args(argv)
    if bool(args.versions or args.project) == bool(args.local or args.mrpack or args.locked):
        parser.error("provide release IDs or --project, --local, --mrpack, or --locked")
    if (args.minecraft or args.loader) and not args.project:
        parser.error("--minecraft and --loader only filter --project")
    if args.include_optional and not args.mrpack:
        parser.error("--include-optional requires --mrpack")
    try:
        safe_path(args.out / "manifest.json")
        if args.out.exists() or not args.out.resolve().is_relative_to(Path("cache").resolve()):
            raise ValueError("--out must be a new directory under cache/")
        locked = frozen(args.locked) if args.locked else None
        if args.local or (locked and locked.get("source") == "local"):
            import port_intake_local
            if args.fetch or args.jars:
                raise ValueError("local intake is offline and does not use --jars or --fetch")
            previous = frozen(args.against) if args.against else None
            return port_intake_local.save(args.out, args.local, locked, previous, LIMIT, plan=args.plan)
        if args.mrpack:
            document = index(args.mrpack, args.include_optional)
        elif locked:
            document = locked
        else:
            document = catalog(args.versions, args.project, args.minecraft, args.loader)
        return save(document, args)
    except (OSError, ValueError, TypeError, KeyError, IndexError, AttributeError,
            zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        detail = " ".join(str(error)[:512].splitlines())
        print(f"port_intake: {detail}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    import port_audit
    sys.exit(port_audit.run(main, "intake"))
