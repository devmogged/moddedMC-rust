"""Stage Legendary Monsters 2.2.4 and the original 1.21.1 egg layers locally.

Pass the output to scripts/pack-mod.ps1 -Crate legendary-monsters -AssetPack.
Neither this zip nor a package built with it may be redistributed.
"""

import argparse
import hashlib
import re
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from legacy_spawn_eggs import egg_assets


RELEASE_SHA256 = "5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136"
CLIENT_SHA1 = "30c73b1c5da787909b2f73340419fdf13b9def88"
PREFIX = "assets/legendary_monsters/"

# ModItems registers SpawnEggItem with signed ARGB or RGB. Only RGB affects the layers.
COLORS = {
    "ambusher_spawn_egg": (0x5B4F46, 0x554139),
    "ancient_guardian_spawn_egg": (0x52473E, 0x7A675F),
    "annihilation_pursuer_spawn_egg": (0x132E37, 0x579143),
    "beheaded_knight_spawn_egg": (0x758085, 0xC73333),
    "bomber_spawn_egg": (0xDDCE86, 0x9E9964),
    "chorusling_spawn_egg": (0x312933, 0x473147),
    "cloud_golem_spawn_egg": (0xFFFFFF, 0xCCFFFF),
    "dune_sentinel_spawn_egg": (0x837C5C, 0xC9C37E),
    "endersent_spawn_egg": (0x000000, 0x990099),
    "flame_drifter_spawn_egg": (0xD7DA94, 0x88C35A),
    "flameborn_guard_spawn_egg": (0x161616, 0x427367),
    "flameborn_warrior_spawn_egg": (0x161616, 0x579143),
    "fractured_apostle_spawn_egg": (0xC73333, 0xDBA213),
    "fractured_spawn_egg": (0x28707F, 0x39BEC5),
    "frostbitten_golem_spawn_egg": (0x678191, 0x33CCFF),
    "haunted_guard_spawn_egg": (0x666666, 0xFFCC33),
    "haunted_knight_spawn_egg": (0x666666, 0xCCCCCC),
    "hovering_hurricane_spawn_egg": (0xA3E5FF, 0x4E739C),
    "lava_eater_spawn_egg": (0x333333, 0xCC6600),
    "mossy_golem_spawn_egg": (0x666666, 0x009933),
    "overgrown_colossus_spawn_egg": (0x999999, 0x669900),
    "posessed_paladin_spawn_egg": (0x666666, 0x660099),
    "resurrected_knight_spawn_egg": (0x758085, 0x349E9C),
    "shulker_mimic_spawn_egg": (0x914A91, 0x543054),
    "skeletosaurus_spawn_egg": (0xCCCCCC, 0x999999),
    "skeloraptor_spawn_egg": (0xCCCCCC, 0x666666),
    "spike_bug_spawn_egg": (0x52473E, 0xBFB8B5),
    "stratling_spawn_egg": (0xD0F2FF, 0x7BA7D9),
    "the_obliterator_spawn_egg": (0x427367, 0xB5E45A),
    "wandering_eye_spawn_egg": (0xD5DA94, 0x659B7D),
    "warped_fungussus_spawn_egg": (0x009999, 0xFF9933),
    "withered_abomination_spawn_egg": (0x121212, 0x000000),
}


def stage(release, client, output):
    with release.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != RELEASE_SHA256:
            raise ValueError("Expected the original Legendary Monsters 2.2.4 JAR")
    with client.open("rb") as source:
        if hashlib.file_digest(source, "sha1").hexdigest() != CLIENT_SHA1:
            raise ValueError("Expected the original Minecraft 1.21.1 client JAR")
    with ZipFile(release) as reference:
        egg_models = {
            Path(name).stem for name in reference.namelist()
            if name.startswith(PREFIX + "models/item/") and name.endswith("_spawn_egg.json")
        }
        if egg_models != COLORS.keys():
            raise ValueError(f"Spawn egg catalog mismatch: {egg_models ^ COLORS.keys()}")
        eggs = egg_assets("legendary_monsters", COLORS, client, "1.21.1")
        output.parent.mkdir(parents=True, exist_ok=True)
        with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
            for entry in reference.infolist():
                name = entry.filename
                # The release also includes unused editor files with invalid resource names.
                if name.startswith(PREFIX) and re.fullmatch(r"[a-z0-9_./-]+\.(json|mcmeta|ogg|png)", name):
                    pack.writestr(name, reference.read(entry))
            for name, data in sorted(eggs.items()):
                pack.writestr(name, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("legacy_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.legacy_client_jar, args.local_asset_pack)
