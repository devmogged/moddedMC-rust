"""Bounded filename-only diagnostics for generated resource packs. Never retain the ZIP."""

import hashlib
import re
import zipfile
import zlib

import port_jar

WARNING = "WARN moddedmc: some content pack assets are missing; using a placeholder"
SERVED = re.compile(r"INFO +moddedmc: serving resource pack on port \d+ \(SHA-1 ([0-9a-f]{40})\)")
BUILTIN = "assets/moddedmc/models/block/placeholder.json"
MAX_BYTES = 128 << 20
MAX_EXAMPLES = 8


def unavailable(reason):
    return {"status": "unavailable", "reason": reason}


def scan(world, digest):
    """Inspect only the archive named by the server, never a stale neighbour."""
    if not re.fullmatch("[0-9a-f]{40}", digest):
        return unavailable("invalid SHA-1")
    path = world / "cache/moddedmc" / f"resource-pack-{digest}.zip"
    try:
        path = port_jar.safe_path(path)
        if not path.is_file():
            return unavailable("served archive not present")
        if path.stat().st_size > MAX_BYTES:
            return unavailable("archive exceeds limit")
        with path.open("rb") as raw:
            if hashlib.file_digest(raw, "sha1").hexdigest() != digest:
                return unavailable("served archive hash mismatch")
            raw.seek(0)
            with zipfile.ZipFile(raw) as pack:
                return scan_members(pack)
    except (ValueError, OSError, RuntimeError, EOFError, zipfile.BadZipFile, zlib.error):
        # Never echo arbitrary member names, exceptions, or resource bytes in a receipt.
        return unavailable("unreadable served archive")


def scan_members(pack):
    entries = pack.infolist()
    if len(entries) > port_jar.MAX_ENTRIES:
        return unavailable("archive entry limit")
    seen, examples = set(), []
    total = matches = 0
    for info in entries:
        name = info.filename
        if not name.startswith("assets/") or not name.endswith(".json") or name == BUILTIN:
            continue
        if (len(name) > 256 or info.orig_filename != name
                or not re.fullmatch(r"assets/[\w.-]+/(?:[\w.-]+/)*[\w.-]+\.json", name, re.ASCII)
                or set(name.split("/")) & {".", ".."}):
            return unavailable("invalid asset path")
        if name in seen:
            return unavailable("ambiguous asset path")
        seen.add(name)
        total += info.file_size
        if info.file_size > port_jar.MAX_MEMBER or total > MAX_BYTES:
            return unavailable("asset JSON exceeds limit")
        if info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            return unavailable("unsupported asset compression")
        if b'"moddedmc:block/placeholder"' in pack.read(info):
            matches += 1
            if len(examples) < MAX_EXAMPLES:
                examples.append(name)
    return {"status": "scanned", "files": len(seen), "matches": matches, "examples": examples}


def annotate(world, boots):
    """An absent hint or zero matches must never turn the warning into a pass."""
    reports = {}
    for boot in boots:
        if not boot.get("placeholder_warning"):
            continue
        if "served_sha1" not in boot:
            report = unavailable("no served SHA-1 in log")
        elif not (digest := boot["served_sha1"]):
            report = unavailable("multiple served SHA-1s")
        else:
            if digest not in reports:
                reports[digest] = scan(world, digest)
            report = reports[digest]
        boot["placeholder_refs"] = report
