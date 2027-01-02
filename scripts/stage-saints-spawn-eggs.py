"""Add Saint's Dragons release spawn eggs to the in-progress resource pack."""

import argparse
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from legacy_spawn_eggs import egg_assets, release_colors


def stage(release, client, pack):
    colors = release_colors("saints-dragons", "saintsdragons", release)
    entries = egg_assets("saintsdragons", colors, client, "1.20.1")
    if not pack.is_file() or pack.samefile(client) or pack.samefile(release):
        raise ValueError("Expected a separate staging ZIP")
    with ZipFile(pack, "a", compression=ZIP_DEFLATED) as archive:
        if set(entries).intersection(archive.namelist()):
            raise ValueError("Duplicate spawn egg assets")
        for path, data in sorted(entries.items()):
            archive.writestr(path, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    parser.add_argument("client", type=Path)
    parser.add_argument("pack", type=Path)
    args = parser.parse_args()
    stage(args.release, args.client, args.pack)
