"""Regression cases for staging release art for existing native ports."""

import base64
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_art

PIXEL = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII=")


class ArtTest(unittest.TestCase):
    def setUp(self):
        self.port = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.assets = self.port / "resources/assets/demo"
        self.jar = self.port / "release.jar"

    def native(self, name, data):
        path = self.assets / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(data))

    def release(self, entries):
        with zipfile.ZipFile(self.jar, "w") as jar:
            for name, value in entries.items():
                jar.writestr(name, value if isinstance(value, bytes) else json.dumps(value))

    def test_only_missing_dependencies_of_local_models_and_all_branches_are_staged(self):
        def model(value):
            return {"type": "minecraft:model", "model": value, "tints": [{"type": "minecraft:dye"}]}

        self.native("moddedmc/display_parts.json", {
            "animated": {"model": {"type": "minecraft:select",
                                   "cases": [{"when": "holiday", "model": model("demo:special")}],
                                   "fallback": model("demo:base")}},
            "fixed": "demo:static",
        })
        self.native("moddedmc/item_definitions/switch.json", {
            "model": {"type": "minecraft:condition", "on_true": model("demo:glowing"),
                      "on_false": {"type": "minecraft:empty"}}})
        self.native("models/base.json", {"textures": {"particle": "#layer", "layer": "common:item/dot"}})
        self.native("models/item/other.json", {"parent": "demo:other"})
        required = {
            "assets/demo/models/special.json": {"parent": "demo:base"},
            "assets/demo/models/other.json": {"parent": "minecraft:item/generated"},
            "assets/demo/models/static.json": {"parent": "demo:special"},
            "assets/demo/models/glowing.json": {"parent": "item/generated"},
            "assets/common/textures/item/dot.png": PIXEL,
            "assets/common/textures/item/dot.png.mcmeta": {"animation": {}},
        }
        self.release(required | {"assets/demo/models/base.json": {"parent": "demo:wrong"},
                                 "unused.class": b"code", "assets/demo/textures/unrelated.png": PIXEL})
        report, staged = port_art.stage(self.port, [self.jar])
        self.assertEqual(staged.keys(), required.keys())
        self.assertEqual(report["display_parts"], 2)
        first, second = self.port / "a.zip", self.port / "b.zip"
        port_art.write_pack(first, staged)
        port_art.write_pack(second, dict(reversed(staged.items())))
        self.assertEqual(first.read_bytes(), second.read_bytes())
        with self.assertRaises(FileExistsError):
            port_art.write_pack(first, {})

    def test_served_check_rejects_placeholders_and_never_fills_from_local_art(self):
        self.native("moddedmc/display_parts.json", {"head": "demo:head"})
        self.native("models/head.json", {"textures": {"particle": "demo:dot"}})
        part = "assets/demo/items/moddedmc/parts/head.json"
        head = "assets/demo/models/head.json"
        descriptor = {"model": {"type": "minecraft:model", "model": "demo:head"}}
        self.release({part: {"model": {"type": "minecraft:model", "model": "moddedmc:block/placeholder"}}})
        with self.assertRaisesRegex(ValueError, "server substituted model"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor})
        with self.assertRaisesRegex(ValueError, "missing assets/demo/models/head.json"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor, head: {"textures": {"particle": "moddedmc:block/placeholder"}}})
        with self.assertRaisesRegex(ValueError, "placeholder in"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor, head: {"textures": {"particle": "demo:dot"}},
                      "assets/demo/textures/dot.png": PIXEL})
        report, staged = port_art.stage(self.port, [self.jar], served=True)
        self.assertEqual(report["resolved"], 2)
        self.assertFalse(staged)

    def test_reject_ambiguous_missing_recursive_and_unsafe_models(self):
        self.native("moddedmc/display_parts.json", {"head": "demo:head"})
        path = "assets/demo/models/head.json"
        self.release({path: {"parent": "demo:head"}})
        with self.assertRaisesRegex(ValueError, "circular model parent"):
            port_art.stage(self.port, [self.jar])
        with self.assertRaisesRegex(ValueError, "multiple archives supply"):
            port_art.stage(self.port, [self.jar, self.jar])
        with patch.object(port_art, "ASSET_LIMIT", 22), self.assertRaisesRegex(ValueError, "exceeds"):
            port_art.stage(self.port, [self.jar])
        for model, reason in (({"parent": "demo:../x"}, "invalid model reference"),
                              ({"textures": {"layer": "demo:absent"}}, "head.json: missing .*absent.png"),
                              ({"loader": "forge:obj"}, "unsupported model")):
            with self.subTest(model=model), self.assertRaisesRegex(ValueError, reason):
                self.release({path: model})
                port_art.stage(self.port, [self.jar])
        self.native("moddedmc/display_parts.json", {"head": {"obj": "demo:models/mesh.obj"}})
        with self.assertRaisesRegex(ValueError, "head: unsupported display part"):
            port_art.stage(self.port, [self.jar])
