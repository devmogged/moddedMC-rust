"""Offline, content-pinned release inventory and importer work queue."""

import graphlib
import hashlib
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
from port_hooks import LOADERS
from port_jar import MAX_ENTRIES, MAX_MEMBER, MAX_TOTAL, canonical, category, decode, identifier, safe_path, write_files
from port_native import MAX_BATCH
from port_updates import progress

MAX_DESCRIPTOR = 1 << 20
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


def snapshot(source, digest, size):
    """Never link a mutable input file into a lock or overwrite an existing pin."""
    path = cached(digest)
    if path.exists():
        if checksum(path) != (digest, size):
            raise ValueError(f"cached SHA-256 mismatch for {digest}")
        return path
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
        try:
            os.link(temp.name, path)
        except FileExistsError:
            if checksum(path) != (digest, size):
                raise ValueError(f"cached SHA-256 mismatch for {digest}") from None
        return path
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
                or not isinstance(depends, dict) or len(provides) + len(depends) > 512):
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
    if (not isinstance(records, list) or not 1 <= len(records) <= 64
            or not all(isinstance(r, dict) for r in records) or not isinstance(dependencies, dict)):
        raise ValueError(f"invalid {path} declarations")
    mods = sorted(mod_id(r.get("modId")) for r in records)
    if len(set(mods)) != len(mods):
        raise ValueError(f"duplicate mod ID in {path}")
    required, client = set(), set()
    for owner, entries in dependencies.items():
        if owner not in mods or not isinstance(entries, list) or len(entries) > 512:
            raise ValueError(f"invalid {path} dependency group")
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
            if loader := LOADERS.get(name):
                if member.file_size > MAX_DESCRIPTOR:
                    raise ValueError(f"oversized {name}")
                loaders[loader] = descriptor(archive.read(member), name, loader)
        if not loaders:
            raise ValueError("no supported Fabric, Forge or NeoForge descriptor")
        if broken := archive.testzip():
            raise ValueError(f"corrupt archive member {broken!r}")
    mods = sorted({mod for meta in loaders.values() for mod in meta["mods"]})
    return dict(mods=mods, loaders=loaders, members=len(entries), expanded=expanded,
                classes=counts["class"], data=counts["data"], nested=counts["nested"])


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
            digest, size = checksum(source)
            if digest in rows:
                report["duplicates"].append(dict(path=source.as_posix(), sha256=digest))
                continue
            path = snapshot(source, digest, size)
            row = inventory(path)
            rows[digest] = dict(row, filename=source.name, size=size, sha256=digest, port=port_for(row["mods"]))
        except ARCHIVE_ERRORS as error:
            report["rejected"].append(dict(path=source.as_posix(), reason=str(error)[:512]))
    return rows


def replay(document, limit):
    pins = document.get("releases")
    if (document.get("source") != "local" or type(document["format"]) is not int
            or not isinstance(pins, list) or not 1 <= len(pins) <= limit):
        raise ValueError("expected a nonempty local intake lock")
    rows = {}
    for pin in pins:
        digest, size, filename = pin["sha256"], pin["size"], pin["filename"]
        path = cached(digest)
        if (digest in rows or type(size) is not int or not isinstance(filename, str)
                or len(filename) > 512 or not filename.lower().endswith(".jar")
                or not filename.isprintable() or any(c in filename for c in "/\\:")
                or checksum(path) != (digest, size)):
            raise ValueError(f"invalid or mismatched local pin {digest}")
        row = inventory(path)
        if row["mods"] != pin["mods"]:
            raise ValueError(f"mod identity differs from local pin {digest}")
        rows[digest] = dict(row, filename=filename, size=size, sha256=digest, port=port_for(row["mods"]))
    return rows


def order(rows, report):
    owners, providers = defaultdict(set), defaultdict(set)
    for digest, row in rows.items():
        for mod in row["mods"]:
            owners[mod].add(digest)
        for loader, meta in row["loaders"].items():
            for mod in [*meta["mods"], *meta.get("provides", [])]:
                providers[loader, mod].add(digest)
    report["conflicts"] = {key: sorted(values) for key, values in owners.items() if len(values) > 1}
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
    files, batch, libraries = [], [], set()
    members = expanded = 0
    for entry in entries:
        row = rows[Path(entry["jar"]).stem]
        library = Path(entry["port"]).name.replace("-", "_")
        if batch and (len(batch) >= MAX_BATCH or library in libraries or members + row["members"] > MAX_ENTRIES
                      or expanded + row["expanded"] > MAX_TOTAL):
            batch, libraries = [], set()
            members = expanded = 0
        if not batch:
            name = f"{directory}/{len(files) + 1:04}.json"
            files.append(name)
            outputs[name] = batch
        batch.append(entry)
        libraries.add(library)
        members += row["members"]
        expanded += row["expanded"]
    return files


def save(out, paths, locked, previous, limit):
    report = dict(format=1, rejected=[], duplicates=[], missing_dependencies=[])
    rows = replay(locked, limit) if locked else scan(paths, limit, report)
    before = replay(previous, limit) if previous else {}
    old = defaultdict(list)
    for digest, row in before.items():
        old[tuple(row["mods"])].append(digest)
    ordered = order(rows, report)
    manifest, changes, alternatives = [], [], []
    for digest in ordered:
        row = rows[digest]
        prior = old.get(tuple(row["mods"]), [])
        entry = dict(port=row["port"], jar=cached(digest).as_posix())
        row["change"] = "unchanged" if digest in before else "changed" if prior else "new"
        if row["conflict"] or (len(prior) > 1 and digest not in before):
            row["review"] = "select one release" if row["conflict"] else "select one baseline"
            alternatives.append(entry)
            continue
        manifest.append(entry)
        if row["change"] == "unchanged":
            continue
        if prior:
            entry = dict(entry, against=cached(prior[0]).as_posix())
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
    write_files({out / name: (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()
                 for name, value in outputs.items()}, missing_only=True)
    print(f"{len(rows)} distinct local releases, {len(changes)} queued in {len(report['batches'])} batches, "
          f"{len(alternatives)} alternatives, {len(report['duplicates'])} duplicates, "
          f"{len(report['rejected'])} rejected. See {out / 'work.json'}.")
    if changes:
        print(f'python scripts/port_suite.py "{out / "changed.json"}"')
        print(f'python scripts/port_batch.py "{out / report["batches"][0]}" --plan --limit 5')
    return 0 if rows else 1
