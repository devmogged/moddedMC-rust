"""Stage Legendary Monsters 2.2.4 and the original 1.21.1 egg layers locally.

Use scripts/pack-legendary-monsters-release.ps1 to include the server templates.
Neither this zip nor a package built with it may be redistributed.
"""

import argparse
import hashlib
import os
import re
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

from legacy_spawn_eggs import egg_assets, release_colors
from port_jar import Release
import port_structures


CLIENT_SHA1 = "30c73b1c5da787909b2f73340419fdf13b9def88"
PREFIX = "assets/legendary_monsters/"


def stage(release, client, output):
    colors = release_colors("legendary-monsters", "legendary_monsters", release)
    with client.open("rb") as source:
        if hashlib.file_digest(source, "sha1").hexdigest() != CLIENT_SHA1:
            raise ValueError("Expected the original Minecraft 1.21.1 client JAR")
    source = Release(release, normalize=False)
    port = Path(__file__).resolve().parents[1] / "mods/legendary-monsters"
    report, _ = port_structures.inspect(source, port=port)
    for row in report["sets"]:
        if "review" in row:
            raise ValueError(f"{row['root']}: {row['review']}")
    with ZipFile(release) as reference:
        egg_models = {
            Path(name).stem for name in reference.namelist()
            if name.startswith(PREFIX + "models/item/") and name.endswith("_spawn_egg.json")
        }
        if egg_models != colors.keys():
            raise ValueError(f"Spawn egg catalog mismatch: {egg_models ^ colors.keys()}")
        eggs = egg_assets("legendary_monsters", colors, client, "1.21.1")
        output.parent.mkdir(parents=True, exist_ok=True)
        if os.path.lexists(output):
            raise FileExistsError(output)
        # A late template receipt failure must not publish a partial asset ZIP.
        # Use a private same-filesystem temporary archive and the same exclusive
        # hardlink publication used by port_jar.write_files(missing_only=True).
        # If this filesystem cannot publish a hardlink, fail closed.
        with TemporaryDirectory(prefix=".legendary-stage-", dir=output.parent) as directory:
            temporary = Path(directory) / "pack.zip"
            with ZipFile(temporary, "x", compression=ZIP_DEFLATED) as pack:
                for entry in reference.infolist():
                    name = entry.filename
                    # The release also includes unused editor files with invalid resource names.
                    if name.startswith(PREFIX) and re.fullmatch(r"[a-z0-9_./-]+\.(json|mcmeta|ogg|png)", name):
                        pack.writestr(name, reference.read(entry))
                for name, data in sorted(eggs.items()):
                    pack.writestr(name, data)
                for name, data in port_structures.templates(source, report):
                    pack.writestr(name, data)
            # Fail, rather than replace an existing or concurrently created file.
            os.link(temporary, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("legacy_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.legacy_client_jar, args.local_asset_pack)
