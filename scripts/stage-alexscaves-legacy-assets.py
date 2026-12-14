"""Stage the original legacy spawn egg layers for the Alex's Caves 2.0.2 port.

Original Minecraft artwork stays in the ignored, local asset pack. Colors are
the integer arguments to ACItemRegistry.spawnEgg in the pinned release.
"""

import argparse
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from legacy_spawn_eggs import egg_assets, release_colors


def stage(release_jar, legacy_client, output, base_pack=None):
    colors = release_colors("alexscaves", "alexscaves", release_jar)
    catalog = Path(__file__).resolve().parents[1] / "mods/alexscaves/entity-rules.json"
    eggs = {row["egg"] for row in json.loads(catalog.read_text()).values() if row.get("egg")}
    expected = {f"alexscaves:{item}" for item in colors}
    if eggs != expected:
        raise ValueError(f"Spawn egg catalog mismatch: {eggs ^ expected}")
    files = {}
    if base_pack is not None:
        with ZipFile(base_pack) as base:
            files.update((name, base.read(name)) for name in base.namelist() if not name.endswith("/"))
    files.update(egg_assets("alexscaves", colors, legacy_client, "1.20.1"))
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
        for name, data in sorted(files.items()):
            pack.writestr(name, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("legacy_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    parser.add_argument("--base-pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.legacy_client_jar, args.local_asset_pack, args.base_pack)
