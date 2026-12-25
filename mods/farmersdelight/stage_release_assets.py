"""Stage the pinned, local Farmer's Delight pie textures or verify the pack actually served."""

import argparse
import hashlib
import json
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


def preflight(jar, expected, required):
    # Inspect the same open file whose digest was verified; no alternate sources.
    with jar.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise ValueError("release input does not match the declared SHA-256")
        with ZipFile(source) as archive:
            require_members(archive, required)


def stage(jar):
    expected = pinned_digest()
    preflight(jar, expected, TEXTURES.values())
    report, files = port_art.stage(PORT, [jar])
    if report["sources"] != {str(jar): expected} or set(files) != set(TEXTURES.values()):
        raise ValueError("release or missing artwork changed; review the staged dependency set")
    return files


def verify(pack, files, *, served):
    # A host can replace a missing reference even when the model and the pack both load.
    with ZipFile(pack) as archive:
        members = {}
        for entry in archive.infolist():
            if entry.filename.startswith(PREFIX):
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
            archive, "farmersdelight", (PORT / "LICENSE.md").read_bytes(), served=served
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="Pinned local 1.3.4 release")
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--out", type=Path, help="New -AssetPack ZIP under cache/")
    action.add_argument("--verify", type=Path, help="Check a packaged .mmc or the server's resource-pack-*.zip")
    action.add_argument("--preflight", action="store_true", help="Verify the declared local input without staging output")
    args = parser.parse_args()
    try:
        if args.preflight:
            preflight(args.jar, pinned_digest(), TEXTURES.values())
            print(f"Verified pinned archive digest and {len(TEXTURES)} required members; no output written")
            return
        files = stage(args.jar)
        if args.out:
            if args.out.suffix != ".zip" or not args.out.resolve().is_relative_to((ROOT / "cache").resolve()):
                raise ValueError("choose a new ZIP under cache/")
            port_art.write_pack(args.out, files)
            print(f"Staged {len(files)} local textures in {args.out}")
        else:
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
