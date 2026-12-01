"""Stage locally authorized Small Ships 2.0.2 audio for pack-mod -AssetPack."""

import argparse
import json
import os
from pathlib import Path
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED


PREFIX = "assets/smallships/"
MAX_ASSET = 8 * 1024 * 1024
EVENTS = {
    event: tuple(f"entity/ship/{event}_{i}" for i in range(1, 6))
    for event in ("cannon_shot", "ship_hit", "sail_hit", "soft_hit")
}
EVENTS.update({event: (f"entity/ship/{event}",)
               for event in ("sail_move", "sail_pull")})


def read(source, name):
    entries = [entry for entry in source.infolist() if entry.filename == name]
    if len(entries) != 1 or entries[0].is_dir() or entries[0].file_size > MAX_ASSET:
        raise ValueError(f"Missing, duplicate or oversized asset: {name}")
    return source.read(entries[0])


def stage(jar: Path, output: Path):
    if jar.resolve() == output.resolve():
        raise ValueError("Output must differ from source JAR")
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
                        help="Confirm permission to use and serve these original assets")
    args = parser.parse_args()
    if not args.authorized:
        parser.error("Original assets are ARR; permission is required")
    stage(args.jar, args.output)
