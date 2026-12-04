"""Publish Create 6.0.10's exact cage at the shared vanilla model key.

Reuse the verified planar-quad converter for the same OBJ from #1254;
the released OBJ and textures remain in the local release jar.
"""
import argparse
import json
from pathlib import Path
import runpy
from zipfile import ZipFile


HERE = Path(__file__).resolve().parent
CONVERTER = HERE.parent / "createaddition/generate_burner_cage.py"
SOURCE = "assets/create/models/block/blaze_burner/block.json"
OUTPUT = HERE / "resources" / SOURCE


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    convert = runpy.run_path(str(CONVERTER))["model_from_jar"]
    model = convert(args.jar)
    with ZipFile(args.jar) as archive:
        original = json.loads(archive.read(SOURCE))
    # Keep the released GUI and fixed item-display transforms, while the
    # world model uses the exact baked geometry instead of the OBJ loader.
    model["display"] = original["display"]
    data = json.dumps(model, indent=2) + "\n"
    if args.check:
        if OUTPUT.read_text(encoding="utf-8") != data:
            raise SystemExit("Generated shared cage differs")
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(data, encoding="utf-8")
    print(f'{len(model["elements"])} released cage quads converted')


if __name__ == "__main__":
    main()
