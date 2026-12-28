"""Stage Legendary Monsters 2.2.4 and the original 1.21.1 egg layers locally.

Use scripts/pack-legendary-monsters-release.ps1 to include the server templates.
Neither this zip nor a package built with it may be redistributed.
"""

import argparse
import hashlib
import json
import os
import re
import stat
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

from legacy_spawn_eggs import egg_assets, release_colors_with_digest
from legendary_monsters_models import mob_models
from port_jar import Release, safe_path
from legendary_monsters_structures import native_structure_data
import port_structures


CLIENT_SHA1 = "30c73b1c5da787909b2f73340419fdf13b9def88"
PREFIX = "assets/legendary_monsters/"
NOTICE_PATH = PREFIX + "moddedmc/notices/legendary-monsters-2.2.4.txt"
RELEASE_URL = "https://modrinth.com/mod/legendary-monsters/version/zkH9rSlF"
RELEASE_SHA256 = "5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136"
NOTICE_MAX = 64 * 1024


# Preserve editor files, noncanonical paths and vanilla overrides under
# this namespace without replacing global assets.
ORIGINALS = {
    "assets/legendary_monsters/sounds/possessed_paladin_roll2.xmp":
        PREFIX + "original/legendary_monsters/sounds/possessed_paladin_roll2.xmp",
    "assets/legendary_monsters/textures/particle/ShulkerExplosionPurple.aseprite":
        PREFIX + "original/legendary_monsters/textures/particle/shulkerexplosionpurple.aseprite",
    "assets/legendary_monsters/textures/particle/Soul_Strike.gif":
        PREFIX + "original/legendary_monsters/textures/particle/soul_strike.gif",
    "assets/legendary_monsters/textures/entity/posessed_paladin/old/new_posessed_paladinAll.png":
        PREFIX + "original/legendary_monsters/textures/entity/posessed_paladin/old/new_posessed_paladinall.png",
    "assets/legendary_monsters/textures/entity/posessed_paladin/old/new_posessed_paladinOldNEw.png":
        PREFIX + "original/legendary_monsters/textures/entity/posessed_paladin/old/new_posessed_paladinoldnew.png",
    "assets/legendary_monsters/textures/entity/posessed_paladin/old/posessed_paladin — kopia.png":
        PREFIX + "original/legendary_monsters/textures/entity/posessed_paladin/old/posessed_paladin_kopia.png",
    "assets/legendary_monsters/textures/gui/boss_bar/PatreonFIle.png":
        PREFIX + "original/legendary_monsters/textures/gui/boss_bar/patreonfile.png",
    "assets/legendary_monsters/textures/item/the_great_frost_3d2Old.png":
        PREFIX + "original/legendary_monsters/textures/item/the_great_frost_3d2old.png",
    "assets/minecraft/textures/block/end_portal_frame_eye.png":
        PREFIX + "original/minecraft/textures/block/end_portal_frame_eye.png",
    "assets/minecraft/textures/block/end_portal_frame_side.png":
        PREFIX + "original/minecraft/textures/block/end_portal_frame_side.png",
    "assets/minecraft/textures/block/end_portal_frame_top.png":
        PREFIX + "original/minecraft/textures/block/end_portal_frame_top.png",
    "assets/minecraft/lang/en_us.json":
        PREFIX + "original/minecraft/lang/en_us.json",
}


def eligible_asset(name):
    if name in ORIGINALS:
        return True
    return name.startswith(PREFIX) and re.fullmatch(r"[a-z0-9_./-]+\.(json|mcmeta|ogg|png)", name) is not None


def client_stamp(source):
    info = os.fstat(source.fileno())
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def verified_eggs(colors, client):
    # Extract from the same verified open client, not a reopened mutable path.
    with client.open("rb") as source:
        stamp = client_stamp(source)
        if hashlib.file_digest(source, "sha1").hexdigest() != CLIENT_SHA1 or client_stamp(source) != stamp:
            raise ValueError("Expected the original Minecraft 1.21.1 client JAR")
        source.seek(0)
        eggs = egg_assets("legendary_monsters", colors, source, "1.21.1")
        source.seek(0)
        if hashlib.file_digest(source, "sha1").hexdigest() != CLIENT_SHA1 or client_stamp(source) != stamp:
            raise ValueError("Legacy client changed during egg extraction")
    return eggs


def source_notice(port, release_digest):
    # The source notice describes the published Rust source. This supplemental
    # receipt records the exact privately supplied archive inputs, not any new
    # permission to distribute their bytes.
    header = (
        "Legendary Monsters 2.2.4 local asset provenance\n"
        f"Original release: {RELEASE_URL}\n"
        f"Verified release SHA-256: {release_digest}\n"
        f"Verified Minecraft 1.21.1 client SHA-1 (egg layers): {CLIENT_SHA1}\n"
        "Local packaging only; this receipt grants no redistribution rights.\n\n"
        "Checked-in source-code notice (describes the Rust source, not this local archive):\n"
    ).encode("utf-8")
    license_path = safe_path(port / "LICENSE.md")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    with os.fdopen(os.open(license_path, flags), "rb") as notice:
        if not stat.S_ISREG(os.fstat(notice.fileno()).st_mode):
            raise ValueError("Checked-in source notice must be a regular file")
        stamp = client_stamp(notice)
        checked = safe_path(license_path).stat()
        if (checked.st_dev, checked.st_ino) != stamp[:2]:
            raise ValueError("Checked-in source notice was replaced")
        raw = notice.read(NOTICE_MAX + 1)
        if not raw or len(raw) > NOTICE_MAX or client_stamp(notice) != stamp:
            raise ValueError("Missing, oversized or changed checked-in source notice")
    try:
        raw.decode("utf-8")
    except UnicodeError as error:
        raise ValueError("Checked-in source notice must be UTF-8 text") from error
    return header + raw


def stage(release, client, output):
    colors, expected_digest = release_colors_with_digest("legendary-monsters", "legendary_monsters", release)
    source = Release(release, normalize=False)
    if source.sha256 != expected_digest:
        raise ValueError("Release changed after the pinned egg palette check")
    if expected_digest != RELEASE_SHA256:
        raise ValueError("No source provenance defined for this Legendary release digest")
    port = Path(__file__).resolve().parents[1] / "mods/legendary-monsters"
    output.parent.mkdir(parents=True, exist_ok=True)
    with native_structure_data(source, port, output.parent) as structures:
        stage_verified(release, client, output, colors, source, port, structures)


def stage_verified(release, client, output, colors, source, port, structures):
    expected_digest = source.sha256
    report, _ = port_structures.inspect(structures, port=port)
    for row in report["sets"]:
        if "review" in row:
            raise ValueError(f"{row['root']}: {row['review']}")
    expected_assets = {name: digest for (_, name), digest in source.hashes.items() if eligible_asset(name)}
    if any(name == NOTICE_PATH for _, name in source.hashes):
        raise ValueError(f"Duplicate staged path: {NOTICE_PATH}")
    with ZipFile(release) as reference:
        entries = []
        for entry in reference.infolist():
            if NOTICE_PATH in (entry.filename, entry.orig_filename):
                raise ValueError(f"Duplicate staged path: {NOTICE_PATH}")
            if not eligible_asset(entry.filename):
                continue
            # ZipInfo.filename can normalize separators or truncate embedded
            # NUL; the frozen Release receipt was for the original name.
            if entry.orig_filename != entry.filename:
                raise ValueError("Release asset member name changed before staging")
            entries.append(entry)
        names = {entry.filename for entry in entries}
        if len(entries) != len(names) or names != expected_assets.keys():
            raise ValueError("Release asset membership changed before staging")
        egg_models = {
            Path(name).stem for name in reference.namelist()
            if name.startswith(PREFIX + "models/item/") and name.endswith("_spawn_egg.json")
        }
        if egg_models != colors.keys():
            raise ValueError(f"Spawn egg catalog mismatch: {egg_models ^ colors.keys()}")
        generated = verified_eggs(colors, client)
        if NOTICE_PATH in generated:
            raise ValueError(f"Duplicate staged path: {NOTICE_PATH}")
        generated = {**generated, NOTICE_PATH: source_notice(port, expected_digest)}
        # A generated path must not replace a supplied original, even if the
        # bytes happen to match. ZIP permits ambiguous duplicate names.
        destinations = {ORIGINALS.get(name, name) for name in names}
        if len(destinations) != len(names):
            raise ValueError("Duplicate staged original asset")
        if duplicate := destinations.intersection(generated):
            raise ValueError(f"Duplicate staged path: {min(duplicate)}")
        written = destinations | generated.keys()
        if os.path.lexists(output):
            raise FileExistsError(output)
        # A late template receipt failure must not publish a partial asset ZIP.
        # Use a private same-filesystem temporary archive and the same exclusive
        # hardlink publication used by port_jar.write_files(missing_only=True).
        # If this filesystem cannot publish a hardlink, fail closed.
        with TemporaryDirectory(prefix=".legendary-stage-", dir=output.parent) as directory:
            temporary = Path(directory) / "pack.zip"
            with ZipFile(temporary, "x", compression=ZIP_DEFLATED) as pack:
                for entry in entries:
                    name = entry.filename
                    raw = reference.read(entry)
                    if hashlib.sha256(raw).hexdigest() != expected_assets[name]:
                        raise ValueError(f"Release asset changed before staging {name}")
                    pack.writestr(ORIGINALS.get(name, name), raw)
                for name, data in sorted(generated.items()):
                    pack.writestr(name, data)
                # The companion loads each rig from the server package alongside
                # its original textures. Never publish a partially decoded set.
                for kind, model in mob_models(reference, source.hashes):
                    name = PREFIX + f"moddedmc/mob_models/{kind}.json"
                    if name in written:
                        raise ValueError(f"Duplicate staged path: {name}")
                    for texture in model["textures"]:
                        path = "assets/" + texture.replace(":", "/", 1)
                        if path not in names:
                            raise ValueError(f"Missing original model texture: {texture}")
                    written.add(name)
                    pack.writestr(name, json.dumps(model, separators=(",", ":"), allow_nan=False))
                for name, data in port_structures.templates(structures, report):
                    if name in written:
                        raise ValueError(f"Duplicate staged path: {name}")
                    written.add(name)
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
