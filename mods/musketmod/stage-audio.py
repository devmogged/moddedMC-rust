"""Stage original 1.5.4 audio locally; do not redistribute the output."""

import argparse
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="1.5.4 source checkout")
    parser.add_argument("output", type=Path, help="ignored output ZIP")
    parser.add_argument("--authorized", action="store_true", required=True)
    args = parser.parse_args()
    assets = args.source / "src/main/resources/assets/musketmod"
    definitions = assets / "sounds.json"
    events = json.loads(definitions.read_text(encoding="utf-8"))
    aliases = json.loads((Path(__file__).parent / "resources/assets/musketmod/sounds.json").read_text(encoding="utf-8"))
    if events.keys() != aliases.keys():
        parser.error("expected the 1.5.4 sound event catalog")
    files = {definitions}
    for event in events.values():
        for name in event["sounds"]:
            if not isinstance(name, str) or not name.startswith("musketmod:"):
                parser.error("unexpected sound reference")
            sample = name.removeprefix("musketmod:")
            if not sample.replace("_", "").isalnum():
                parser.error("unexpected sample name")
            files.add(assets / "sounds" / (sample + ".ogg"))
    files.add(assets / "sounds/credits.txt")
    for file in files:
        if not file.is_file():
            parser.error(f"missing source asset: {file}")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(args.output, "w", compression=ZIP_DEFLATED) as archive:
        for file in sorted(files):
            archive.write(file, "assets/musketmod/" + file.relative_to(assets).as_posix())


if __name__ == "__main__":
    main()
