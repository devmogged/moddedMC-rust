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


def scan(world, digest, *, strict=False):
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
                return scan_members(pack, strict=True) if strict else scan_members(pack)
    except (ValueError, OSError, RuntimeError, EOFError, RecursionError, zipfile.BadZipFile, zlib.error):
        # Never echo arbitrary member names, exceptions, or resource bytes in a receipt.
        return unavailable("unreadable served archive")


def contains_placeholder(value):
    # JSON nesting is capped by the decoder. Walk values, not key spellings.
    if isinstance(value, str):
        return value == "moddedmc:block/placeholder"
    if isinstance(value, dict):
        return any(contains_placeholder(child) for child in value.values())
    if isinstance(value, list):
        return any(contains_placeholder(child) for child in value)
    return False


def scan_members(pack, *, strict=False):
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
        raw = pack.read(info)
        if (contains_placeholder(json.loads(raw, object_pairs_hook=manifest_pairs)) if strict else b'"moddedmc:block/placeholder"' in raw):
            matches += 1
            if len(examples) < MAX_EXAMPLES:
                examples.append(name)
    return {"status": "scanned", "files": len(seen), "matches": matches, "examples": examples}


def annotate(world, boots, *, require_clean=False):
    """An absent hint or zero matches must never turn the warning into a pass."""
    reports = {}
    for boot in boots:
        if not require_clean and not boot.get("placeholder_warning"):
            continue
        if "served_sha1" not in boot:
            report = unavailable("no served SHA-1 in log")
        elif not (digest := boot["served_sha1"]):
            report = unavailable("multiple served SHA-1s")
        else:
            if digest not in reports:
                reports[digest] = scan(world, digest, strict=True) if require_clean else scan(world, digest)
            report = reports[digest]
        boot["placeholder_refs"] = report


SOURCE_MODEL = re.compile(r"assets/([a-z0-9_.-]+)/models/(item|block)/([a-z0-9_./-]+)\.json")
MISSING_OTHER_PROVIDER = re.compile(r"^missing (assets/[a-z0-9_.-]+/(?:models|textures)/[a-z0-9_./-]{1,230}\.(?:json|png)), check --asset-jar and --asset-library$")
MISSING_REF = re.compile(r"^missing (assets/[a-z0-9_.-]+/(?:models|textures)/[a-z0-9_./-]{1,230}\.(?:json|png)) in ")


def model_ids(models, *, allow_blocks=False):
    if not 1 <= len(models) <= MAX_EXAMPLES or len(set(models)) != len(models):
        raise ValueError(f"provide 1–{MAX_EXAMPLES} distinct item model paths")
    ids = []
    for path in models:
        match = SOURCE_MODEL.fullmatch(path) if len(path) <= 256 else None
        if (not match or (match[2] != "item" and not allow_blocks)
                or not all(port_jar.identifier(p) for p in [match[1], *match[3].split("/")])):
            kinds = "item or block" if allow_blocks else "item"
            raise ValueError(f"expected a safe assets/<namespace>/models/{kinds}/<name>.json path")
        ids.append((match[1], match[2], match[3]))
    return ids


def source_review(jar, sha256, models, *, allow_blocks=False):
    """Explain an item-model example, not which provider the server actually chose."""
    import port_art

    ids = model_ids(models, allow_blocks=allow_blocks)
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
    for path, (namespace, kind, name) in zip(models, ids, strict=True):
        row = {"path": path, "status": "source-references-present"}
        try:
            # The resolver reads model JSON and checks other entries by filename only.
            if kind == "block":
                port_art.resolve({"items": {}, "blocks": {}}, [jar], [], [],
                                 explicit_models=(f"{namespace}:block/{name}",))
            else:
                port_art.resolve({"items": {f"{namespace}:{name}": {}}, "blocks": {}}, [jar], [], [])
        except (OSError, ValueError, RuntimeError, EOFError, KeyError, zipfile.BadZipFile, zlib.error) as error:
            # Do not include exception payloads, archive paths, or untrusted model content.
            match = MISSING_REF.match(str(error))
            if not match and allow_blocks:
                match = MISSING_OTHER_PROVIDER.fullmatch(str(error))
            if match and all(port_jar.identifier(p) for p in match[1].split("/")):
                row.update(status="missing-source-reference", reference=match[1])
            else:
                row["status"] = "unresolved"
        rows.append(row)
    verify_hash()
    return {"release_sha256": sha256, "review_only": True, "models": rows}


MAX_MANIFEST_BYTES = 32 << 10
MAX_RELEASES = 64


def manifest_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate key in source manifest")
        result[key] = value
    return result


def pinned_reference_names(jar, sha256, references):
    """Inspect only names in a separately pinned dependency, not its asset bytes."""
    import port_art

    jar = port_jar.safe_path(jar)
    if jar.suffix.lower() != ".jar" or not jar.is_file() or jar.stat().st_size > port_jar.MAX_TOTAL:
        raise ValueError("expected a bounded local release JAR")

    def verify_hash():
        with jar.open("rb") as source:
            if hashlib.file_digest(source, "sha256").hexdigest() != sha256:
                raise ValueError("release JAR SHA-256 does not match")

    verify_hash()
    with zipfile.ZipFile(jar) as archive:
        port_art.namespaces(archive)  # Bounded count and no ambiguous duplicate names.
        present = {entry.filename for entry in archive.infolist()
                   if entry.filename in references and not entry.is_dir()}
    verify_hash()
    return present


def manifest_review(manifest, models):
    """Join served example names to explicit local pins, not runtime providers."""
    ids = model_ids(models, allow_blocks=True)
    try:
        manifest = port_jar.safe_path(manifest)
        if not manifest.is_file():
            raise ValueError("not a regular source manifest")
        with manifest.open("rb") as stream:
            raw = stream.read(MAX_MANIFEST_BYTES + 1)
    except (OSError, ValueError):
        raise ValueError("cannot read local source manifest") from None
    if len(raw) > MAX_MANIFEST_BYTES:
        raise ValueError("source manifest exceeds size limit")
    try:
        data = json.loads(raw.decode("utf-8"), object_pairs_hook=manifest_pairs)
    except (UnicodeError, json.JSONDecodeError, RecursionError):
        raise ValueError("invalid source manifest JSON") from None
    if (not isinstance(data, dict) or set(data) != {"schema", "releases"}
            or type(data["schema"]) is not int or data["schema"] != 1
            or not isinstance(data["releases"], list) or not 1 <= len(data["releases"]) <= MAX_RELEASES):
        raise ValueError("expected source manifest schema 1 and a bounded releases list")

    releases = {}
    for row in data["releases"]:
        if not isinstance(row, dict) or set(row) != {"namespace", "jar", "sha256"}:
            raise ValueError("expected each release to name a namespace, local JAR and SHA-256")
        name, jar, sha = row["namespace"], row["jar"], row["sha256"]
        if (not isinstance(name, str) or not re.fullmatch(r"[a-z0-9_.-]{1,128}", name)
                or not port_jar.identifier(name)
                or not isinstance(jar, str) or not 1 <= len(jar) <= 1024 or "\x00" in jar
                or not isinstance(sha, str) or not re.fullmatch("[0-9a-f]{64}", sha)):
            raise ValueError("invalid namespace, local JAR path or SHA-256 in source manifest")
        if name in releases:
            raise ValueError(f"duplicate release namespace: {name}")
        releases[name] = (manifest.parent / jar, sha)

    grouped = {}
    for (namespace, _, _), model in zip(ids, models, strict=True):
        if namespace not in releases:
            raise ValueError(f"no pinned release for model namespace: {namespace}")
        grouped.setdefault(namespace, []).append(model)

    reviewed = {}
    for namespace, paths in grouped.items():
        jar, sha = releases[namespace]
        try:
            source = source_review(jar, sha, paths, allow_blocks=True)
        except (OSError, ValueError) as error:
            if str(error) == "release JAR SHA-256 does not match":
                raise ValueError(f"release JAR SHA-256 does not match for {namespace}") from None
            raise ValueError(f"unavailable pinned local JAR for {namespace}") from None
        for row in source["models"]:
            reviewed[row["path"]] = {**row, "release_sha256": sha}
    dependencies = {}
    for path, row in reviewed.items():
        if reference := row.get("reference"):
            ns = reference.split("/")[1]
            if ns != path.split("/")[1]:
                dependencies.setdefault(ns, []).append(row)
    for ns, rows in dependencies.items():
        if ns not in releases:
            for row in rows:
                row["dependency_source"] = {"status": "no-pin"}
            continue
        jar, sha = releases[ns]
        try:
            present = pinned_reference_names(jar, sha, {row["reference"] for row in rows})
        except (OSError, ValueError, RuntimeError, EOFError, IndexError, zipfile.BadZipFile, zlib.error):
            # A wrong/missing dependency input is not evidence the asset is absent.
            for row in rows:
                row["dependency_source"] = {"status": "unverified-pin"}
            continue
        for row in rows:
            row["dependency_source"] = {
                "status": "member-listed" if row["reference"] in present else "member-not-listed",
                "release_sha256": sha,
            }
    return {"review_only": True, "models": [reviewed[path] for path in models]}


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog=('Manifest format: {"schema":1,"releases":[{"namespace":"modid",'
                '"jar":"local-release.jar","sha256":"<64 lowercase hex>"}]}. '
                "Relative JAR paths are resolved next to the manifest. "
                "Keep the manifest and archives local; this does not verify what the server loaded."))
    parser.add_argument("source", type=Path, help="local release JAR or source manifest")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--sha256", help="exact local release SHA-256")
    mode.add_argument("--source-manifest", action="store_true", help="match model namespaces to local release pins")
    parser.add_argument("models", nargs="+", help="item or (manifest only) block model paths from placeholder_refs.examples")
    args = parser.parse_args(argv)
    try:
        report = (manifest_review(args.source, args.models) if args.source_manifest
                  else source_review(args.source, args.sha256, args.models))
        print(json.dumps(report, indent=2))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
