"""Verify bundled Farmer's Delight pie assets in a native package or the served ZIP."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from zipfile import BadZipFile, ZipFile

PORT = Path(__file__).resolve().parent
ROOT = PORT.parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import port_art
import port_asset_notice


PIES = ("apple_pie", "chocolate_pie", "pumpkin_pie", "sweet_berry_cheesecake")
SUFFIXES = ("", "_slice1", "_slice2", "_slice3")
PREFIX = "assets/farmersdelight/"
TEXTURES = {face: PREFIX + f"textures/block/pie_{face}.png" for face in ("side", "bottom")}

# Independently checked against the pinned source files and released 1.3.4 JAR.
SHA256 = {
    "side": "0f88aa89c706e035d94ff18dc9cb8ce3a97907f9989465930151c1bccb9f1f07",
    "bottom": "e078e3c2949f8e79d00f1bdc3f209c84b8a699bc5b7dc4a5419f2c76e025606d",
}


def bounded_bytes(path):
    path = port_art.safe_path(path)
    with path.open("rb") as source:
        data = source.read(port_art.ASSET_LIMIT + 1)
    if not 0 < len(data) <= port_art.ASSET_LIMIT:
        raise ValueError(f"empty or oversized local asset: {path}")
    return data


def bundled():
    result = {}
    for face, name in TEXTURES.items():
        data = bounded_bytes(PORT / "resources" / name)
        if hashlib.sha256(data).hexdigest() != SHA256[face]:
            raise ValueError(f"bundled texture differs from the verified 1.3.4 source: {name}")
        result[name] = data
    return result



def pinned_digest():
    return json.loads((PORT / "module-lock.json").read_text(encoding="utf-8"))["sha256"]


def require_members(archive, required):
    """Check only declared ZIP members; never search alternatives or read payloads."""
    required = set(required)
    members = {}
    duplicate = set()
    for entry in archive.infolist():
        name = entry.filename
        if name not in required:
            continue
        if entry.orig_filename != name:
            raise ValueError(f"noncanonical required path: {name}")
        if name in members:
            duplicate.add(name)
        members[name] = entry
    missing = required - members.keys()
    invalid = {name for name, entry in members.items()
               if entry.is_dir() or not 0 < entry.file_size <= port_art.ASSET_LIMIT}
    errors = [
        f"{reason}: {', '.join(sorted(names))}"
        for reason, names in (("missing", missing), ("duplicate", duplicate), ("empty or oversized", invalid))
        if names
    ]
    if errors:
        raise ValueError("; ".join(errors))
    return members


def read_release(jar, expected, required):
    # Inspect the same open file whose digest was verified; no alternate sources.
    # Check it again after reading the selected members to detect in-place changes.
    def identity(source):
        stat = os.fstat(source.fileno())
        return (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns)

    with port_art.safe_path(jar).open("rb") as source:
        initial = identity(source)
        if hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise ValueError("release input does not match the declared SHA-256")
        with ZipFile(source) as archive:
            members = require_members(archive, required)
            files = {name: archive.read(entry) for name, entry in members.items()}
        source.seek(0)
        if (hashlib.file_digest(source, "sha256").hexdigest() != expected
                or identity(source) != initial):
            raise ValueError("release input changed while verifying selected members")
        return files


def preflight(jar, expected, required):
    read_release(jar, expected, required)


def stage(jar):
    expected = pinned_digest()
    original = read_release(jar, expected, TEXTURES.values())
    report, files = port_art.stage(PORT, [jar])
    if report["sources"] != {str(jar): expected} or not set(files) <= original.keys():
        raise ValueError("release or missing artwork changed; review the staged dependency set")
    # The importer omits files already shipped by the port. Only accept that
    # omission after proving the local file contains the released bytes.
    for name, expected_bytes in original.items():
        local = PORT / "resources" / name
        if name in files:
            if local.exists() or files[name] != expected_bytes:
                raise ValueError(f"unexpected staged texture: {name}")
        elif not local.is_file() or bounded_bytes(local) != expected_bytes:
            raise ValueError(f"bundled texture differs from pinned release: {name}")
    return files


def verify(pack, files, *, served):
    if set(files) != set(TEXTURES.values()):
        raise ValueError("expected both exact pie textures for verification")
    # A host can replace a missing reference even when the model and the pack both load.
    with ZipFile(pack) as archive:
        members = {}
        for entry in archive.infolist():
            if entry.filename.startswith(PREFIX):
                if entry.orig_filename != entry.filename:
                    raise ValueError(f"noncanonical pack member: {entry.filename}")
                if entry.filename in members:
                    raise ValueError(f"duplicate pack member: {entry.filename}")
                members[entry.filename] = entry

        required = set(TEXTURES.values()) | {
            PREFIX + f"models/block/{pie}{suffix}.json" for pie in PIES for suffix in SUFFIXES
        }
        require_members(archive, required)

        def read(name):
            return archive.read(members[name])

        for pie in PIES:
            for suffix in SUFFIXES:
                path = PREFIX + f"models/block/{pie}{suffix}.json"
                textures = json.loads(read(path))["textures"]
                for face in TEXTURES:
                    if textures.get(face) != f"farmersdelight:block/pie_{face}":
                        raise ValueError(f"{path}: wrong or substituted {face} texture")
        for name, expected in files.items():
            if read(name) != expected:
                raise ValueError(f"{name}: wrong texture bytes")
        return port_asset_notice.verify(
            archive, "farmersdelight", bounded_bytes(PORT / "LICENSE.md"), served=served
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", nargs="?", type=Path, help="Optional pinned 1.3.4 release for an independent comparison")
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--out", type=Path, help="New -AssetPack ZIP under cache/")
    action.add_argument("--verify", type=Path, help="Check a packaged .mmc or the server's resource-pack-*.zip")
    action.add_argument("--preflight", action="store_true", help="Verify the declared local input without staging output")
    args = parser.parse_args()
    try:
        if (args.preflight or args.out) and args.jar is None:
            raise ValueError("--preflight and --out require a pinned local release")
        if args.preflight:
            preflight(args.jar, pinned_digest(), TEXTURES.values())
            print(f"Verified pinned archive digest and {len(TEXTURES)} required members; no output written")
            return
        if args.out:
            files = stage(args.jar)
            if args.out.suffix != ".zip" or not args.out.resolve().is_relative_to((ROOT / "cache").resolve()):
                raise ValueError("choose a new ZIP under cache/")
            port_art.write_pack(args.out, files)
            print(f"Staged {len(files)} local textures in {args.out}")
        else:
            files = bundled()
            if args.jar and read_release(args.jar, pinned_digest(), TEXTURES.values()) != files:
                raise ValueError("bundled textures differ from the pinned release")
            suffix = args.verify.suffix.lower()
            if suffix not in (".mmc", ".zip"):
                raise ValueError("expected a native .mmc or a served resource .zip")
            notice = verify(args.verify, files, served=suffix == ".zip")
            print(f"Verified {len(PIES) * len(SUFFIXES)} pie models, both release textures "
                  f"and the original notice at {notice} in {args.verify}")
    except (OSError, KeyError, ValueError, BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
