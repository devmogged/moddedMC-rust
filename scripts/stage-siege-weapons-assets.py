"""Stage authorized local Siege Weapons 0.2.5 pack resources."""

import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile
import importlib.util

RIGS_SPEC = importlib.util.spec_from_file_location(
    "siege_weapons_rigs", Path(__file__).with_name("siege-weapons-rigs.py"))
RIGS = importlib.util.module_from_spec(RIGS_SPEC)
RIGS_SPEC.loader.exec_module(RIGS)

PREFIX = "assets/siegeweapons/"
AUDIO = "entity/siegeweapons/"
MAX_ASSET = 8 * 1024 * 1024
SHA512 = ("e2b782b39e5209d831ea5074348120ac0ebe31b94e583fcd97e26030d2fb2c234"
          "ac8a1ad2c313c7d0738b80a3908da4ad7c21ce3214fa3da941082e19fdc111d")
EVENTS = {event: (event,) for event in
          ("catapult_shot", "ballista_shot", "siegeweapon_hit")}
EVENTS.update({f"{weapon}_draw_{index}": (f"{weapon}_draw_{index}",)
               for weapon, count in (("catapult", 12), ("ballista", 6))
               for index in range(count)})
EVENTS.update({f"{weapon}_loaded": tuple(f"{weapon}_loaded_{i}" for i in range(count))
               for weapon, count in (("catapult", 4), ("ballista", 3))})
FALLBACK = (Path(__file__).resolve().parents[1] / "mods" / "siege-weapons"
            / "resources" / PREFIX / "sounds.json")


def read(source, name):
    entries = [entry for entry in source.infolist() if entry.filename == name]
    if len(entries) != 1 or entries[0].is_dir() or entries[0].file_size > MAX_ASSET:
        raise ValueError(f"Missing, duplicate or oversized asset: {name}")
    return source.read(entries[0])


def stage_art(source, files):
    art = re.compile(r"(?:models/(?:block|item)/[a-z0-9_]+\.json|"
                     r"textures/(?:block|entity|gui)/[a-z0-9_]+\.png|"
                     r"blockstates/siege_table_block\.json)")
    for entry in source.infolist():
        if not entry.filename.startswith(PREFIX):
            continue
        name = entry.filename.removeprefix(PREFIX)
        if not art.fullmatch(name):
            continue
        data = read(source, entry.filename)
        if name.endswith(".png"):
            if not data.startswith(bytes.fromhex("89504e470d0a1a0a")):
                raise ValueError(f"Not a PNG texture: {name}")
        else:
            json.loads(data)
        files[entry.filename] = data
    # The compatibility block renderer refers to this exact model when the
    # release-assets feature is enabled. Other item models need Forge renderers.
    if PREFIX + "models/block/siege_table_block.json" not in files:
        raise ValueError("Missing siege table block model")


def stage(jar, output, expected_sha=SHA512, *, client_art=False):
    if jar.resolve() == output.resolve():
        raise ValueError("Output must differ from source JAR")
    with jar.open("rb") as stream:
        digest = hashlib.sha512()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
        if digest.hexdigest() != expected_sha:
            raise ValueError("Expected the pinned Siege Weapons 0.2.5 artifact")
        stream.seek(0)
        with ZipFile(stream) as source:
            definitions = json.loads(read(source, PREFIX + "sounds.json"))
            if set(definitions) != set(EVENTS):
                raise ValueError("Unexpected release sound event registry")
            # Keep the native-only trebuchet alias, which has no released sample.
            merged = json.loads(FALLBACK.read_text(encoding="utf-8"))
            if set(merged) != set(EVENTS) | {"trebuchet_shot"}:
                raise ValueError("Unexpected native sound registry")
            files = {}
            subtitles = set()
            for event, variants in EVENTS.items():
                definition = definitions[event]
                expected = ["siegeweapons:" + AUDIO + name for name in variants]
                if [sound["name"] for sound in definition["sounds"]] != expected:
                    raise ValueError(f"Unexpected sound variants: {event}")
                subtitles.add(definition["subtitle"])
                merged[event] = definition
                for name in variants:
                    path = PREFIX + f"sounds/{AUDIO}{name}.ogg"
                    audio = read(source, path)
                    if not audio.startswith(b"OggS"):
                        raise ValueError(f"Not an Ogg sound: {path}")
                    files[path] = audio
            files[PREFIX + "sounds.json"] = json.dumps(merged).encode("utf-8")
            for name in source.namelist():
                if not name.startswith(PREFIX + "lang/") or not name.endswith(".json"):
                    continue
                locale = name.removeprefix(PREFIX + "lang/").removesuffix(".json")
                if not locale or not all(c in "abcdefghijklmnopqrstuvwxyz_0123456789" for c in locale):
                    raise ValueError(f"Invalid locale: {locale}")
                translations = json.loads(read(source, name))
                if client_art:
                    files[name] = read(source, name)
                else:
                    filtered = {key: value for key, value in translations.items() if key in subtitles}
                    if filtered:
                        files[name] = json.dumps(filtered, ensure_ascii=False).encode("utf-8")
            if client_art:
                stage_art(source, files)
                RIGS.stage_rigs(jar, files, PREFIX)
    output.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=output.parent, suffix=".zip")
    os.close(fd)
    try:
        with ZipFile(temporary, "w", compression=ZIP_DEFLATED) as target:
            for name, data in sorted(files.items()):
                target.writestr(name, data)
        os.replace(temporary, output)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--authorized", action="store_true",
                        help="Confirm permission to use and serve the original assets")
    parser.add_argument("--client-art", action="store_true",
                        help="Also include the release models, textures and full translations")
    args = parser.parse_args()
    if not args.authorized:
        parser.error("Original assets require permission from their respective rights holders")
    stage(args.jar, args.output, client_art=args.client_art)
