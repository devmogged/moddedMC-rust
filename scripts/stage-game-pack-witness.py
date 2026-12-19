"""Stage two small project-authored assets in a built counter.mmc for the one-port test."""

import argparse
import json
from pathlib import Path, PurePosixPath
from zipfile import BadZipFile, ZipFile

FIXTURE = Path(__file__).resolve().parents[1] / "tests/client/fixtures/game-pack-one-port"
LANG = "assets/demo/lang/en_us.json"
SONG = "data/demo/jukebox_song/one_port_witness.json"
LIMIT = 32 * 1024 * 1024


def stage(source: Path, output: Path, variant: str) -> None:
    if variant not in {"A", "B"} or source.resolve() == output.resolve():
        raise ValueError("Use A or B and a new counter.mmc output path")
    if source.stat().st_size > LIMIT:
        raise ValueError("Counter fixture archive exceeds the size limit")
    with ZipFile(source) as original:
        members = original.infolist()
        if len(members) > 64 or sum(entry.file_size for entry in members) > LIMIT:
            raise ValueError("Unexpected counter fixture archive size")
        names = set()
        for entry in members:
            name = entry.filename
            if (
                "\\" in name
                or PurePosixPath(name).is_absolute()
                or ".." in PurePosixPath(name).parts
                or name in names
            ):
                raise ValueError("Invalid or duplicate counter fixture entry")
            names.add(name)
        if names.intersection((LANG, SONG)) or "mod.json" not in names:
            raise ValueError("Stage only an unstaged counter.mmc")
        if original.getinfo("mod.json").file_size > 4096:
            raise ValueError("Invalid counter package metadata")
        mod = json.loads(original.read("mod.json"))
        if not isinstance(mod, dict) or mod.get("id") != "counter":
            raise ValueError("Input must be a packaged counter mod")
        inputs = [(member, original.read(member)) for member in members]

    lang = json.loads((FIXTURE / LANG).read_text(encoding="utf-8"))
    lang["jukebox_song.demo.one_port_witness"] = f"One Port {variant}"
    # Variant B changes only the translation asset; it uses the same native library.
    with ZipFile(output, "x") as staged:
        for member, payload in inputs:
            staged.writestr(member, payload)
        staged.writestr(SONG, (FIXTURE / SONG).read_bytes())
        staged.writestr(LANG, json.dumps(lang, separators=(",", ":")).encode())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="built counter.mmc")
    parser.add_argument("output", type=Path, help="new .mmc path under an isolated test run")
    parser.add_argument("--variant", choices=("A", "B"), default="A")
    args = parser.parse_args()
    try:
        stage(args.source, args.output, args.variant)
    except (OSError, ValueError, BadZipFile, KeyError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
