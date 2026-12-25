"""Stage locally authorized Small Ships 2.0.2 client assets for pack-mod."""

import argparse
from hashlib import file_digest
import importlib.util
import json
import os
import re
from pathlib import Path
import sys
import tempfile
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED


PREFIX = "assets/smallships/"
MAX_ASSET = 8 * 1024 * 1024
RELEASE_SHA512 = (
    "d23753dee182bbf191c6267cff8b96d5136839d2a40dcd2903bf7ddfd0b4c98edd8c1"
    "23fa56810681e3c8b49c868ce1f1ce21185d27376605a452cc27a81cfbf"
)
EVENTS = {
    event: tuple(f"entity/ship/{event}_{i}" for i in range(1, 6))
    for event in ("cannon_shot", "ship_hit", "sail_hit", "soft_hit")
}
EVENTS.update({event: (f"entity/ship/{event}",)
               for event in ("sail_move", "sail_pull")})
WOODS = "oak spruce birch jungle acacia dark_oak mangrove cherry bamboo warped crimson".split()
HULLS = "cog brigg galley dhow drakkar caravel galleon".split()
ITEMS = [f"{wood}_{hull}" for wood in WOODS for hull in HULLS] + (
    "cannon cannon_ball chained_shot grape_shot fine_grain_powder "
    "iron_scantlings copper_plating cotton_sails").split()


def read(source, name):
    entries = [entry for entry in source.infolist() if entry.filename == name]
    if len(entries) != 1 or entries[0].is_dir() or entries[0].file_size > MAX_ASSET:
        raise ValueError(f"Missing, duplicate or oversized asset: {name}")
    return source.read(entries[0])


def stage_item_art(source, files):
    for item in ITEMS:
        path = PREFIX + f"models/item/{item}.json"
        data = read(source, path)
        model = json.loads(data)
        if model.get("parent") not in (None, "minecraft:item/generated"):
            raise ValueError(f"Unexpected item model parent: {path}")
        textures = model.get("textures")
        if not isinstance(textures, dict) or not textures:
            raise ValueError(f"Missing item textures: {path}")
        for texture in textures.values():
            if not isinstance(texture, str):
                raise ValueError(f"Invalid texture reference: {path}")
            if texture.startswith("minecraft:"):
                continue
            if not re.fullmatch(r"smallships:item/(?:[a-z0-9_]+/)*[a-z0-9_]+", texture):
                raise ValueError(f"Unexpected item texture: {texture}")
            asset = PREFIX + "textures/" + texture.split(":", 1)[1] + ".png"
            if asset not in files:
                png = read(source, asset)
                if not png.startswith(b"\x89PNG\r\n\x1a\n"):
                    raise ValueError(f"Not a PNG texture: {asset}")
                files[asset] = png
        files[path] = data


def stage(jar: Path, output: Path, item_art=False, rigs_source=None):
    if jar.resolve() == output.resolve():
        raise ValueError("Output must differ from source JAR")
    with jar.open("rb") as stream:
        if file_digest(stream, "sha512").hexdigest() != RELEASE_SHA512:
            raise ValueError("Expected the exact Modrinth Small Ships release EVC4lV4p")
    with ZipFile(jar) as source:
        metadata = json.loads(read(source, "fabric.mod.json"))
        if (metadata.get("id"), metadata.get("version")) != ("smallships", "2.0.2"):
            raise ValueError("Expected the Small Ships Fabric 2.0.2 release")
        definitions = read(source, PREFIX + "sounds.json")
        events = json.loads(definitions)
        if set(events) != set(EVENTS):
            raise ValueError("Unexpected sound event registry")
        files = {PREFIX + "sounds.json": definitions}
        for event, expected in EVENTS.items():
            sounds = events[event]["sounds"]
            if [sound["name"] for sound in sounds] != [f"smallships:{name}" for name in expected]:
                raise ValueError(f"Unexpected sound variants: {event}")
            for name in expected:
                path = PREFIX + f"sounds/{name}.ogg"
                audio = read(source, path)
                if not audio.startswith(b"OggS"):
                    raise ValueError(f"Not an Ogg sound: {path}")
                files[path] = audio
        if item_art:
            stage_item_art(source, files)
        if rigs_source is not None:
            spec = importlib.util.spec_from_file_location("small_ships_rigs", Path(__file__).with_name("small-ships-rigs.py"))
            rigs = importlib.util.module_from_spec(spec)
            previous = sys.dont_write_bytecode
            try:
                sys.dont_write_bytecode = True
                spec.loader.exec_module(rigs)
            finally:
                sys.dont_write_bytecode = previous
            rigs.stage_rigs(rigs_source, source, files, read, PREFIX, HULLS, WOODS)
        for entry in source.namelist():
            if entry.startswith(PREFIX + "lang/") and entry.endswith(".json"):
                locale = entry.removeprefix(PREFIX + "lang/").removesuffix(".json")
                if not locale or not all(c in "abcdefghijklmnopqrstuvwxyz_0123456789" for c in locale):
                    raise ValueError(f"Invalid locale: {locale}")
                translations = json.loads(read(source, entry))
                subtitles = {key: value for key, value in translations.items()
                             if key in {f"subtitles.smallships.{event}" for event in EVENTS}}
                if subtitles:
                    files[entry] = json.dumps(subtitles, ensure_ascii=False).encode("utf-8")
    output.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=output.parent, suffix=".zip")
    os.close(fd)
    try:
        with ZipFile(temporary, "w", compression=ZIP_DEFLATED) as target:
            for name, data in sorted(files.items()):
                # Keep staging bytes stable when the same pinned assets are processed later.
                entry = ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                entry.create_system = 3  # Use the same Unix header on every build platform.
                target.writestr(entry, data, compress_type=ZIP_DEFLATED)
        os.replace(temporary, output)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--authorized", action="store_true",
                        help="Confirm permission to use and serve these original assets")
    parser.add_argument("--item-art", action="store_true",
                        help="Include the 85 registered ship kit and material item models")
    parser.add_argument("--rigs-source", type=Path,
                        help="Local authorized Small Ships 2.0.2 source checkout (628cb82e)")
    args = parser.parse_args()
    if not args.authorized:
        parser.error("Original assets are ARR; permission is required")
    stage(args.jar, args.output, args.item_art, args.rigs_source)
