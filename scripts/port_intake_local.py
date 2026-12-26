"""Offline, content-pinned release inventory and importer work queue."""

import graphlib
import hashlib
import io
import json
import os
import re
import struct
import tempfile
import tomllib
import zipfile
import zlib
from collections import Counter, defaultdict
from pathlib import Path

from port_conditions import MOD_ID
from port_goals import GoalMethods
from port_hooks import LOADERS
from port_jar import (MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, RESERVED, canonical, category, decode, identifier, lang,
                      safe_path, write_files)
from port_native import MAX_BATCH
from port_updates import progress

MAX_DESCRIPTOR = 1 << 20
MAX_IDS = 64
MAX_DEPENDENCIES = 512
PLATFORM = {"minecraft", "java", "fabricloader", "neoforge", "forge"}
ARCHIVE_ERRORS = (OSError, ValueError, RuntimeError, OverflowError, EOFError, struct.error, zlib.error,
                  zipfile.BadZipFile)


def sources(paths, limit):
    files = []
    for path in paths:
        if path.is_dir():
            safe_path(Path(os.path.abspath(path)), directory=True)
            candidates = path.iterdir()
        elif path.suffix.lower() == ".jar":
            candidates = [path]
        else:
            raise ValueError(f"{path}: expected a JAR or directory")
        for jar in candidates:
            if jar.suffix.lower() == ".jar":
                files.append(jar)
                if len(files) > limit:
                    raise ValueError(f"select at most {limit} JARs")
    if not files:
        raise ValueError("no local JARs found")
    return sorted(files, key=lambda p: p.as_posix())


def valid_filename(name):
    return (isinstance(name, str) and name.lower().endswith(".jar") and len(name) <= 512
            and name.isprintable() and not any(c in name for c in "/\\:"))


def cached(digest):
    if not isinstance(digest, str) or not re.fullmatch("[a-f0-9]{64}", digest):
        raise ValueError("invalid local SHA-256 pin")
    return safe_path(progress.JARS / "local" / (digest + ".jar"))


def checksum(path):
    safe_path(Path(os.path.abspath(path)))
    size = path.stat().st_size
    if not 0 < size <= MAX_TOTAL:
        raise ValueError("invalid or oversized JAR")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest(), size


def checked(path, digest, size):
    if checksum(path) != (digest, size):
        raise ValueError(f"cached SHA-256 mismatch for {digest}")
    return inventory(path)


def snapshot(source, path, digest, size):
    """Publish only complete, admitted bytes independent of the mutable source."""
    if path.exists():
        return checked(path, digest, size)
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        copied = hashlib.sha256()
        with temp, source.open("rb") as stream:
            while chunk := stream.read(1 << 20):
                if temp.tell() + len(chunk) > size:
                    raise ValueError("JAR grew during intake")
                copied.update(chunk)
                temp.write(chunk)
            if temp.tell() != size or copied.hexdigest() != digest:
                raise ValueError("JAR changed during intake")
        row = inventory(temp.name)
        try:
            os.link(temp.name, path)
        except FileExistsError:
            if checksum(path) != (digest, size):
                raise ValueError(f"cached SHA-256 mismatch for {digest}") from None
        except OSError as error:
            raise ValueError(f"cannot publish local snapshot with a hard link: {error}") from error
        return row
    finally:
        Path(temp.name).unlink(missing_ok=True)


def mod_id(value):
    if not isinstance(value, str) or not MOD_ID.fullmatch(value):
        raise ValueError("invalid Java mod ID")
    return value


def descriptor(raw, path, loader):
    """Keep loader-specific claims separate, including aliases and client scope."""
    if loader == "fabric":
        data = decode(raw, path)[0]
        if not isinstance(data, dict):
            raise ValueError("invalid Fabric declaration")
        environment = data.get("environment", "*")
        provides, depends = data.get("provides", []), data.get("depends", {})
        if (environment not in ("*", "server", "client") or not isinstance(provides, list)
                or not isinstance(depends, dict) or len(provides) + len(depends) > MAX_DEPENDENCIES):
            raise ValueError("invalid Fabric environment, aliases or dependencies")
        required = []
        for key, versions in depends.items():
            specs = versions if isinstance(versions, list) else [versions]
            if not specs or not all(isinstance(v, str) and v for v in specs):
                raise ValueError("invalid Fabric version predicate")
            required.append(mod_id(key))
        return dict(mods=[mod_id(data.get("id"))], environment=environment,
                    provides=sorted({mod_id(alias) for alias in provides}), required=sorted(required))

    data = tomllib.loads(raw.decode("utf-8-sig"))
    records, dependencies = data.get("mods"), data.get("dependencies", {})
    if (not isinstance(records, list) or not 1 <= len(records) <= MAX_IDS
            or not all(isinstance(r, dict) for r in records) or not isinstance(dependencies, dict)):
        raise ValueError(f"invalid {path} declarations")
    mods = sorted(mod_id(r.get("modId")) for r in records)
    if len(set(mods)) != len(mods):
        raise ValueError(f"duplicate mod ID in {path}")
    required, client = set(), set()
    remaining = MAX_DEPENDENCIES
    for owner, entries in dependencies.items():
        if owner not in mods or not isinstance(entries, list) or len(entries) > remaining:
            raise ValueError(f"invalid {path} dependency group")
        remaining -= len(entries)
        for entry in entries:
            if not isinstance(entry, dict):
                raise ValueError(f"invalid {path} dependency")
            key = mod_id(entry.get("modId"))
            kind, mandatory, side = entry.get("type"), entry.get("mandatory"), entry.get("side", "BOTH")
            if (side not in ("BOTH", "CLIENT", "SERVER") or kind not in (None, "required", "optional",
                    "incompatible", "discouraged") or ("mandatory" in entry and type(mandatory) is not bool)
                    or (kind and mandatory is not None and mandatory != (kind == "required"))):
                raise ValueError(f"invalid {path} dependency for {key}")
            if kind == "required" or mandatory or (kind is None and mandatory is None and loader == "neoforge"):
                (client if side == "CLIENT" else required).add(key)
    return dict(mods=mods, required=sorted(required), client_required=sorted(client))


def bundled(archive, loaders):
    """Read only direct loader-declared descriptors. A match never admits a provider."""
    members, issues, leads = defaultdict(set), [], []
    for index, key, kinds in (("fabric.mod.json", "file", {"fabric"}),
                              ("META-INF/jarjar/metadata.json", "path", {"forge", "neoforge"})):
        kinds = kinds.intersection(loaders)
        if not kinds or index not in archive.NameToInfo:
            continue
        try:
            if archive.getinfo(index).file_size > MAX_DESCRIPTOR:
                raise ValueError("oversized bundle index")
            data = decode(archive.read(index), index)[0]
            jars = data.get("jars", []) if isinstance(data, dict) else None
            if not isinstance(jars, list) or len(jars) > MAX_DEPENDENCIES:
                raise ValueError("invalid bundle index")
            for item in jars:
                name = item.get(key) if isinstance(item, dict) else None
                if not isinstance(name, str) or not name.endswith(".jar") or name not in archive.NameToInfo:
                    issues.append(f"{index} has a missing or invalid bundled JAR reference")
                    continue
                members[name].update(kinds)
        except ARCHIVE_ERRORS as error:
            issues.append(f"{index}: {error}"[:300])
    entries, ids, remaining = MAX_ENTRIES, MAX_DEPENDENCIES, MAX_MEMBER
    for member, kinds in sorted(members.items()):
        try:
            with zipfile.ZipFile(io.BytesIO(archive.read(member))) as child:
                entries -= len(child.infolist())
                if entries < 0:
                    issues.append("bundled archive entry limit reached")
                    break
                for path, loader in LOADERS.items():
                    if loader not in kinds or path not in child.NameToInfo:
                        continue
                    entry = child.getinfo(path)
                    if (entry.orig_filename != path or entry.file_size > min(remaining, MAX_DESCRIPTOR) or entry.flag_bits & 1
                            or entry.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                            or sum(e.filename == path for e in child.infolist()) != 1):
                        raise ValueError(f"unsafe or ambiguous descriptor {path}")
                    remaining -= entry.file_size
                    meta = descriptor(child.read(entry), path, loader)
                    names = sorted(set(meta["mods"]).union(meta.get("provides", [])))
                    ids -= len(names)
                    if ids < 0:
                        issues.append("bundled mod ID limit reached")
                        return leads, issues
                    leads.append(dict(loader=loader, member=member, ids=names, environment=meta.get("environment")))
        except ARCHIVE_ERRORS as error:
            issues.append(f"{member}: {error}"[:300])
    return leads, issues


def inventory(path):
    """Check container limits, CRCs and importer paths without interpreting mod classes."""
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        expanded = sum(e.file_size for e in entries)
        if len(entries) > MAX_ENTRIES or expanded > MAX_TOTAL:
            raise ValueError("archive exceeds import limits")
        seen, loaders, counts = set(), {}, Counter()
        for member in entries:
            name = member.orig_filename
            if (len(name) > 1024 or member.file_size > MAX_MEMBER or name in seen
                    or "\\" in name or "\0" in name or any(p in {"", ".", ".."} for p in name.removesuffix("/").split("/"))
                    or member.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED) or member.flag_bits & 1):
                raise ValueError(f"duplicate, unsupported or unsafe archive member {name[:160]!r}")
            seen.add(name)
            if member.is_dir():
                continue
            kind = category(name)
            counts[kind] += 1
            if kind == "data":
                canonical(name[5:])
            # Registration and goal scans both parse these before per-port planning.
            if GoalMethods.LANG.fullmatch(name):
                lang(archive.read(member), name)
            if loader := LOADERS.get(name):
                if member.file_size > MAX_DESCRIPTOR:
                    raise ValueError(f"oversized {name}")
                loaders[loader] = descriptor(archive.read(member), name, loader)
        if not loaders:
            raise ValueError("no supported Fabric, Forge or NeoForge descriptor")
        if broken := archive.testzip():
            raise ValueError(f"corrupt archive member {broken!r}")
        leads, issues = bundled(archive, loaders)
    mods = sorted({mod for meta in loaders.values() for mod in meta["mods"]})
    if len(mods) > MAX_IDS:
        raise ValueError("too many loader IDs for one release")
    return dict(mods=mods, loaders=loaders, members=len(entries), expanded=expanded,
                classes=counts["class"], data=counts["data"], nested=counts["nested"],
                bundled=leads, bundle_issues=issues)


def port_for(mods):
    if len(mods) == 1:
        mod = mods[0]
        for _, _, _, java_id, crate in progress.PORTS:
            if java_id == mod and crate:
                return "mods/" + crate
        if len(mod) <= 53 and identifier(mod) and not mod.startswith("generated-"):
            return "mods/" + mod
    # No loader wins when the same archive declares different IDs.
    return "mods/local-" + hashlib.sha256(",".join(mods).encode()).hexdigest()[:16]


def scan(paths, limit, report):
    rows = {}
    for source in sources(paths, limit):
        try:
            if not valid_filename(source.name):
                raise ValueError("invalid local JAR filename")
            digest, size = checksum(source)
            if digest in rows:
                report["duplicates"].append(dict(path=source.as_posix(), sha256=digest))
                continue
            path = cached(digest)
            row = snapshot(source, path, digest, size)
            rows[digest] = dict(row, filename=source.name, path=source.as_posix(), size=size, sha256=digest,
                                port=port_for(row["mods"]), jar=path.as_posix())
        except ARCHIVE_ERRORS as error:
            report["rejected"].append(dict(path=source.as_posix(), reason=str(error)[:512]))
    return rows


def replay(document, limit, verified=None):
    pins = document.get("releases")
    if (document.keys() != {"source", "format", "releases"} or document["source"] != "local"
            or not isinstance(pins, list) or not 1 <= len(pins) <= limit):
        raise ValueError("expected a nonempty local intake lock")
    rows = {}
    for pin in pins:
        if not isinstance(pin, dict) or pin.keys() != {"filename", "size", "sha256", "mods"}:
            raise ValueError("expected a local JAR pin")
        digest, size, filename = pin["sha256"], pin["size"], pin["filename"]
        path = cached(digest)
        if (digest in rows or type(size) is not int or not 0 < size <= MAX_TOTAL or not valid_filename(filename)
                or not isinstance(pin["mods"], list) or not 1 <= len(pin["mods"]) <= MAX_IDS
                or not all(isinstance(m, str) and MOD_ID.fullmatch(m) for m in pin["mods"])):
            raise ValueError(f"invalid local pin {digest}")
        if verified and digest in verified:
            # The same bytes can have different names in the two original packs.
            row = dict(verified[digest], filename=filename)
            if row["size"] != size:
                raise ValueError(f"size differs from local pin {digest}")
        else:
            try:
                row = checked(path, digest, size)
            except ARCHIVE_ERRORS as error:
                raise ValueError(f"cannot replay local pin {digest}: {error}") from error
            row.update(filename=filename, size=size, sha256=digest, port=port_for(row["mods"]), jar=path.as_posix())
        if row["mods"] != pin["mods"]:
            raise ValueError(f"mod identity differs from local pin {digest}")
        rows[digest] = row
    return rows


def library(row):
    return Path(row["port"]).name.replace("-", "_")


def named_archives(rows):
    """Keep reviewed sibling JAR pins resolvable without mixing different intakes."""
    names = defaultdict(list)
    for digest, row in rows.items():
        names[row["filename"].casefold()].append(digest)
    # The same name can denote different builds. Never choose one for a sibling lookup.
    files = {digest + ".jar": digest for digest in rows}
    for key, digests in names.items():
        name = rows[digests[0]]["filename"]
        if (len(digests) == 1 and key not in files and not RESERVED.fullmatch(key)
                and re.fullmatch(r"[a-zA-Z0-9_+().-]{1,126}\.jar", name)):
            files[name] = digests[0]
    if len(files) == len(rows):
        return
    stamp = hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()
    directory = safe_path(progress.JARS / "local" / stamp, directory=True)
    directory.mkdir(parents=True, exist_ok=True)
    for name, digest in files.items():
        source = Path(rows[digest]["jar"])
        target = safe_path(directory / name)
        try:
            os.link(source, target)
        except FileExistsError:
            if not target.samefile(source):
                raise ValueError(f"unexpected local snapshot alias {target}") from None
    for digest, row in rows.items():
        row["jar"] = (directory / (digest + ".jar")).as_posix()


def order(rows, report):
    owners, providers, libraries = defaultdict(set), defaultdict(set), defaultdict(set)
    for digest, row in rows.items():
        libraries[library(row)].add(digest)
        for mod in row["mods"]:
            owners[mod].add(digest)
        for loader, meta in row["loaders"].items():
            for mod in [*meta["mods"], *meta.get("provides", [])]:
                providers[loader, mod].add(digest)
    report["conflicts"] = {key: sorted(values) for key, values in owners.items() if len(values) > 1}
    report["shared_libraries"] = {key: sorted(values) for key, values in libraries.items() if len(values) > 1}
    conflicts = {digest for values in report["conflicts"].values() for digest in values}
    graph, consumers = {}, Counter()
    for digest, row in rows.items():
        after = set()
        for loader, meta in sorted(row["loaders"].items()):
            for mod in meta["required"]:
                if mod in PLATFORM:
                    continue
                candidates = providers.get((loader, mod), set())
                if len(candidates) == 1 and candidates.isdisjoint(conflicts):
                    after.update(candidates - {digest})
                else:
                    reason = "ambiguous" if candidates else "other loader" if mod in owners else "not in set"
                    report["missing_dependencies"].append(dict(source=digest, loader=loader, id=mod, reason=reason))
        row.update(after=sorted(after), conflict=digest in conflicts)
        graph[digest] = after
        consumers.update(after)

    def priority(digest):
        return -consumers[digest], rows[digest]["mods"], digest

    # Ready waves keep shared providers first. A cycle must not stall unrelated work.
    sorter = graphlib.TopologicalSorter(graph)
    try:
        sorter.prepare()
    except graphlib.CycleError:
        pass
    ordered = []
    while ready := sorter.get_ready():
        ordered.extend(sorted(ready, key=priority))
        sorter.done(*ready)
    report["cycle_or_blocked"] = sorted(rows.keys() - set(ordered), key=priority)
    return ordered + report["cycle_or_blocked"]


def batches(outputs, rows, entries, directory):
    files, batch, libraries, mods = [], [], set(), set()
    members = expanded = 0
    for entry in entries:
        row = rows[Path(entry["jar"]).stem]
        if batch and (len(batch) >= MAX_BATCH or library(row) in libraries or not mods.isdisjoint(row["mods"])
                      or members + row["members"] > MAX_ENTRIES or expanded + row["expanded"] > MAX_TOTAL):
            batch, libraries, mods = [], set(), set()
            members = expanded = 0
        if not batch:
            name = f"{directory}/{len(files) + 1:04}.json"
            files.append(name)
            outputs[name] = batch
        batch.append(entry)
        libraries.add(library(row))
        mods.update(row["mods"])
        members += row["members"]
        expanded += row["expanded"]
    return files


def save(out, paths, locked, previous, limit, *, plan=False):
    report = dict(format=1, rejected=[], duplicates=[], missing_dependencies=[])
    rows = replay(locked, limit) if locked else scan(paths, limit, report)
    before = replay(previous, limit, rows) if previous else {}
    named_archives(rows)
    if before.keys() - rows.keys():
        named_archives(before)
    old = defaultdict(list)
    for digest, row in before.items():
        old[tuple(row["mods"])].append(digest)
    ordered = order(rows, report)
    manifest, changes, alternatives = [], [], []
    for digest in ordered:
        row = rows[digest]
        prior = old.get(tuple(row["mods"]), [])
        entry = dict(port=row["port"], jar=row["jar"])
        row["change"] = "unchanged" if digest in before else "changed" if prior else "new"
        if row["conflict"] or (len(prior) > 1 and digest not in before):
            row["review"] = "select one release" if row["conflict"] else "select one baseline"
            alternatives.append(entry)
            continue
        manifest.append(entry)
        if row["change"] == "unchanged":
            continue
        if prior:
            entry = dict(entry, against=before[prior[0]]["jar"])
        changes.append(entry)
    current_ids = {tuple(row["mods"]) for row in rows.values()}
    report["removed"] = sorted(digest for ids, pins in old.items() if ids not in current_ids for digest in pins)
    report["releases"] = [rows[digest] for digest in ordered]
    pins = [{k: row[k] for k in ("filename", "size", "mods", "sha256")} for row in report["releases"]]
    outputs = {"intake.lock.json": dict(format=1, source="local", releases=pins),
               "manifest.json": manifest, "changed.json": changes, "work.json": report}
    report["batches"] = batches(outputs, rows, changes, "batches")
    report["alternatives"] = batches(outputs, rows, alternatives, "alternatives")
    report["counts"] = dict(releases=len(rows), queued=len(changes), alternatives=len(alternatives),
                            duplicates=len(report["duplicates"]), rejected=len(report["rejected"]),
                            removed=len(report["removed"]), batches=len(report["batches"]))
    out.mkdir(parents=True)
    write_files({out / name: (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()
                 for name, value in outputs.items()})
    print(f"{len(rows)} distinct local releases, {len(changes)} queued in {len(report['batches'])} batches, "
          f"{len(alternatives)} alternatives, {len(report['duplicates'])} duplicates, "
          f"{len(report['rejected'])} rejected. See {out / 'work.json'}.")
    if report["missing_dependencies"]:
        print(f'python scripts/mmc_port.py pack "{out}" --view dependencies')
    if (alternatives or report["rejected"] or report["cycle_or_blocked"] or report["removed"]
            or report["shared_libraries"] or any(row["bundle_issues"] for row in rows.values())):
        print(f'python scripts/mmc_port.py pack "{out}" --view review')
    if plan:
        import port_intake_plan
        review = {key: len(report[key]) for key in ("rejected", "removed", "missing_dependencies",
                                                     "cycle_or_blocked", "shared_libraries")}
        review["alternatives"] = len(alternatives)
        return port_intake_plan.run(out, (outputs[name] for name in report["batches"]), review)
    if changes:
        print(f'python scripts/port_suite.py "{out / "changed.json"}"')
        print(f'python scripts/port_batch.py "{out / report["batches"][0]}" --plan --limit 5')
    return 0 if rows else 1
