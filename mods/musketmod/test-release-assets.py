"""Validate the model conversion and staged asset archive against the release."""

import importlib.util
import itertools
import json
import sys
from pathlib import Path
from zipfile import ZipFile

spec = importlib.util.spec_from_file_location("stage", Path(__file__).with_name("stage-release-assets.py"))
stage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage)


def select(node, active):
    while node["type"] == "minecraft:condition":
        node = node["on_true" if node["property"] in active else "on_false"]
    assert node["type"] == "minecraft:model"
    return node["model"]


def main():
    assets = stage.read_assets(Path(sys.argv[1]))
    with ZipFile(sys.argv[2]) as archive:
        assert archive.testzip() is None
        assert len(archive.namelist()) == len(set(archive.namelist()))
        for name in stage.ITEMS:
            model_path = stage.PREFIX + f"models/item/{name}.json"
            original = json.loads(assets[model_path])
            overrides = original.pop("overrides", [])
            assert json.loads(archive.read(model_path)) == original
            definition = json.loads(archive.read(
                stage.PREFIX + f"moddedmc/item_definitions/{name}.json"
            ))
            for states in itertools.product((False, True), repeat=len(stage.PROPERTIES)):
                active = {prop for prop, enabled in zip(stage.PROPERTIES, states) if enabled}
                expected = f"musketmod:item/{name}"
                for rule in overrides:
                    if set(rule["predicate"]) <= active:
                        expected = rule["model"]
                assert select(definition["model"], active) == expected, (name, active)
        for name, data in assets.items():
            if name.endswith((".png", ".ogg")) or name == stage.PREFIX + "sounds.json":
                assert archive.read(name) == data, name
    print("All 56 item state combinations and original texture/audio bytes verified")


if __name__ == "__main__":
    main()
