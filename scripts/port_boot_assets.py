"""Review pack placeholder paths against one pinned release without copying assets."""

import argparse
import hashlib
import json
import re
import zipfile
import zlib
from pathlib import Path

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


ITEM_MODEL = re.compile(r"assets/([a-z0-9_.-]+)/models/item/([a-z0-9_./-]+)\.json")
MISSING_REF = re.compile(r"^missing (assets/[a-z0-9_.-]+/(?:models|textures)/[a-z0-9_./-]{1,230}\.(?:json|png)) in ")


def source_review(jar, sha256, models):
    """Explain an item-model example, not which provider the server actually chose."""
    import port_art

    if not 1 <= len(models) <= MAX_EXAMPLES or len(set(models)) != len(models):
        raise ValueError(f"provide 1–{MAX_EXAMPLES} distinct item model paths")
    items = []
    for path in models:
        match = ITEM_MODEL.fullmatch(path) if len(path) <= 256 else None
        if not match or not all(port_jar.identifier(p) for p in [match[1], *match[2].split("/")]):
            raise ValueError("expected a safe assets/<namespace>/models/item/<name>.json path")
        items.append(f"{match[1]}:{match[2]}")
    if not re.fullmatch("[0-9a-f]{64}", sha256):
        raise ValueError("expected a lowercase SHA-256 for the local release")
    jar = port_jar.safe_path(jar)
    if jar.suffix.lower() != ".jar" or not jar.is_file() or jar.stat().st_size > port_jar.MAX_TOTAL:
        raise ValueError("expected a local release JAR within the import size limit")

    def verify_hash():
        with jar.open("rb") as source:
            if hashlib.file_digest(source, "sha256").hexdigest() != sha256:
                raise ValueError("release JAR SHA-256 does not match")

    verify_hash()
    rows = []
    for path, item in zip(models, items, strict=True):
        row = {"path": path, "status": "source-references-present"}
        try:
            # The resolver reads model JSON and checks other entries by filename only.
            port_art.resolve({"items": {item: {}}, "blocks": {}}, [jar], [], [])
        except (OSError, ValueError, RuntimeError, EOFError, KeyError, zipfile.BadZipFile, zlib.error) as error:
            # Do not include exception payloads, archive paths, or untrusted model content.
            match = MISSING_REF.match(str(error))
            if match and all(port_jar.identifier(p) for p in match[1].split("/")):
                row.update(status="missing-source-reference", reference=match[1])
            else:
                row["status"] = "unresolved"
        rows.append(row)
    verify_hash()
    return {"release_sha256": sha256, "review_only": True, "models": rows}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--sha256", required=True, help="exact local release SHA-256")
    parser.add_argument("models", nargs="+", help="item model paths from placeholder_refs.examples")
    args = parser.parse_args(argv)
    try:
        print(json.dumps(source_review(args.jar, args.sha256, args.models), indent=2))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
