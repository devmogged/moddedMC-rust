"""Stage local Alex's Caves 2.0.2 armor textures for pack-mod.ps1 -AssetPack."""

import argparse
import hashlib
import io
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from alexscaves_equipment_assets import write_equipment

RELEASE_SHA256 = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"


def stage(source: Path, output: Path):
    with source.open("rb") as release:
        if hashlib.file_digest(release, "sha256").hexdigest() != RELEASE_SHA256:
            raise ValueError("Expected the original Alex's Caves 2.0.2 JAR")
    staged = io.BytesIO()
    with ZipFile(source) as original, ZipFile(staged, "w", compression=ZIP_DEFLATED) as pack:
        write_equipment(original, pack)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("xb") as pack:
        pack.write(staged.getbuffer())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.local_asset_pack)
