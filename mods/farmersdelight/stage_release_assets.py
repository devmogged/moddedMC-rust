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


PIES = ("apple_pie", "chocolate_pie", "pumpkin_pie", "sweet_berry_cheesecake")
SUFFIXES = ("", "_slice1", "_slice2", "_slice3")
PREFIX = "assets/farmersdelight/"
TEXTURES = {face: PREFIX + f"textures/block/pie_{face}.png" for face in ("side", "bottom")}


def stage(jar):
    expected = json.loads((PORT / "module-lock.json").read_text(encoding="utf-8"))["sha256"]
    with jar.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != expected:
            raise ValueError("expected the Farmer's Delight 1.21.1-1.3.4 JAR pinned in module-lock.json")
    report, files = port_art.stage(PORT, [jar])
    if report["sources"] != {str(jar): expected} or set(files) != set(TEXTURES.values()):
        raise ValueError("release or missing artwork changed; review the staged dependency set")
    return files


def verify(pack, files):
    # A host can replace a missing reference even when the model and the pack both load.
    with ZipFile(pack) as archive:
        members = {}
        for entry in archive.infolist():
            if entry.filename.startswith(PREFIX):
                if entry.filename in members:
                    raise ValueError(f"duplicate pack member: {entry.filename}")
                members[entry.filename] = entry

        def read(name):
            if name not in members or members[name].file_size > port_art.ASSET_LIMIT:
                raise ValueError(f"missing or oversized pack member: {name}")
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="Pinned local 1.3.4 release")
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--out", type=Path, help="New -AssetPack ZIP under cache/")
    action.add_argument("--verify", type=Path, help="Check a packaged .mmc or the server's resource-pack-*.zip")
    args = parser.parse_args()
    try:
        files = stage(args.jar)
        if args.out:
            if args.out.suffix != ".zip" or not args.out.resolve().is_relative_to((ROOT / "cache").resolve()):
                raise ValueError("choose a new ZIP under cache/")
            port_art.write_pack(args.out, files)
            print(f"Staged {len(files)} local textures in {args.out}")
        else:
            verify(args.verify, files)
            print(f"Verified {len(PIES) * len(SUFFIXES)} pie models and both release textures in {args.verify}")
    except (OSError, KeyError, ValueError, BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
