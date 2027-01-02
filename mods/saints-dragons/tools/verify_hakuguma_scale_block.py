"""Check the Hakuguma cube_all slots in a staged Saints ZIP or .mmc against 1.0.0c."""

import argparse
import json
from zipfile import ZipFile


def verify(release, staged):
    model = "assets/saintsdragons/models/block/hakuguma/hakuguma_scale_block.json"
    with ZipFile(release) as jar, ZipFile(staged) as pack:
        expected = json.loads(jar.read(model))
        sprite = expected["textures"]["0"]
        expected["textures"]["all"] = sprite
        if json.loads(pack.read(model)) != expected:
            raise AssertionError("Expected the release Hakuguma model with only the #all slot added")
        texture = f"assets/saintsdragons/textures/{sprite.removeprefix('saintsdragons:')}.png"
        if pack.read(texture) != jar.read(texture):
            raise AssertionError(f"Changed release texture: {texture}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release")
    parser.add_argument("staged")
    args = parser.parse_args()
    verify(args.release, args.staged)
