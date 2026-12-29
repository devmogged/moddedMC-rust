"""Check a staged Saints ZIP or .mmc against the supplied 1.0.0c release JAR."""

import argparse
import json
from zipfile import ZipFile


def verify(release, staged):
    with ZipFile(release) as jar, ZipFile(staged) as pack:
        rig = json.loads(pack.read("assets/saintsdragons/moddedmc/rigs/baby_varasuchus_display.json"))
        for key, suffix in (
            (None, ""),
            ("default_female", "_female"),
            ("void_kissed", "_void_kissed"),
            ("void_kissed_female", "_void_kissed_female"),
        ):
            path = f"textures/entity/varasuchus/baby_varasuchus{suffix}.png"
            actual = rig["texture"] if key is None else rig["textures"].get(key)
            if actual != f"saintsdragons:{path}":
                raise AssertionError(f"{key or 'default'}: expected {path}, got {actual}")
            entry = f"assets/saintsdragons/{path}"
            if pack.read(entry) != jar.read(entry):
                raise AssertionError(f"Changed release texture: {entry}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release")
    parser.add_argument("staged")
    args = parser.parse_args()
    verify(args.release, args.staged)
