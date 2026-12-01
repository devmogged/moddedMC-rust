"""Stage permitted audio from the original Alex's Mobs 1.22.9 JAR.

The resulting ZIP is local input to pack-mod.ps1 -AssetPack; do not publish it
unless the original asset license permits that distribution.
"""

import argparse
import json
import os
from pathlib import Path
import re
import sys
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED


NAMESPACE = "alexsmobs"
PREFIX = f"assets/{NAMESPACE}/"
RELEASE = "alexsmobs-1.22.9.jar"
MAX_ASSET = 8 * 1024 * 1024
DESERT_EVENTS = (
    "gazelle_hurt",
    "roadrunner_idle",
    "roadrunner_hurt",
    "roadrunner_meep",
    "rattlesnake_loop",
    "rattlesnake_hurt",
    "rattlesnake_attack",
)
RESOURCE_PATH = re.compile(r"[a-z0-9_.-]+(?:/[a-z0-9_.-]+)*")


def read_asset(source: ZipFile, path: str) -> bytes:
    entry = source.getinfo(path)
    if entry.is_dir() or entry.file_size > MAX_ASSET:
        raise ValueError(f"Invalid or oversized asset: {path}")
    with source.open(entry) as stream:
        data = stream.read(MAX_ASSET + 1)
    if len(data) > MAX_ASSET:
        raise ValueError(f"Oversized asset: {path}")
    return data


def sound_path(identifier: str) -> str:
    namespace, separator, name = identifier.partition(":")
    if (not separator or namespace != NAMESPACE
            or not RESOURCE_PATH.fullmatch(name)
            or any(part in (".", "..") for part in name.split("/"))):
        raise ValueError(f"Unexpected sound resource: {identifier}")
    return f"{PREFIX}sounds/{name}.ogg"


def stage(jar: Path, destination: Path) -> None:
    if jar.name != RELEASE:
        raise ValueError(f"Expected the original {RELEASE}")
    if jar.resolve() == destination.resolve():
        raise ValueError("Output must not replace the source JAR")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(jar) as source:
        names = source.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate paths in the source JAR")
        all_events = json.loads(read_asset(source, PREFIX + "sounds.json"))
        events = {name: all_events[name] for name in DESERT_EVENTS}
        paths = set()
        subtitles = set()
        for event in events.values():
            if not event["sounds"]:
                raise ValueError("Empty sound event")
            for sound in event["sounds"]:
                if isinstance(sound, dict):
                    if sound.get("type", "file") != "file":
                        raise ValueError("Unexpected nested sound event")
                    sound = sound["name"]
                paths.add(sound_path(sound))
            if "subtitle" in event:
                subtitles.add(event["subtitle"])

        with tempfile.NamedTemporaryFile(
            dir=destination.parent, prefix=destination.name + ".", delete=False
        ) as temp:
            scratch = Path(temp.name)
        try:
            with ZipFile(scratch, "w", compression=ZIP_DEFLATED) as output:
                output.writestr(PREFIX + "sounds.json", json.dumps(events, separators=(",", ":")))
                for path in sorted(paths):
                    output.writestr(path, read_asset(source, path), compress_type=ZIP_STORED)
                # Keep only the subtitle translations referenced by these events.
                for path in sorted(names):
                    if not re.fullmatch(PREFIX + r"lang/[a-z0-9_]+\.json", path):
                        continue
                    try:
                        language = json.loads(read_asset(source, path))
                    except (UnicodeError, json.JSONDecodeError) as error:
                        print(f"Skipping invalid optional translation {path}: {error}", file=sys.stderr)
                        continue
                    selected = {key: language[key] for key in sorted(subtitles) if key in language}
                    if selected:
                        output.writestr(path, json.dumps(selected, ensure_ascii=False, separators=(",", ":")))
            os.replace(scratch, destination)
        finally:
            scratch.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    stage(args.jar, args.out)
