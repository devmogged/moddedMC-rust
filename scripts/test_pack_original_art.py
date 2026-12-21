import json
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from pack_original_art import ASSET_LIMIT, JARS, ROOT, fill


class FillTest(unittest.TestCase):
    def test_adds_only_the_art_a_package_names(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, "mod.jar"), Path(folder, "mod.mmc")
            with ZipFile(jar, "w") as archive:
                for name, data in {
                    "assets/.mcassetsroot": "",
                    "assets/demo/models/block/press.json": '{"textures":{"0":"demo:block/press","1":"minecraft:block/stone"}}',
                    "assets/demo/textures/block/press.png": "press",
                    "assets/demo/textures/block/press.png.mcmeta": "{}",
                    "assets/demo/textures/block/unused.png": "unused",
                    "assets/demo/textures/entity/golem.png": "golem",
                    "assets/demo/textures/entity/huge.png": b"\0" * (ASSET_LIMIT + 1),
                    "assets/demo/textures/item/own.png": "release",
                    "assets/minecraft/textures/block/stone.png": "vanilla",
                    "assets/demo/sounds.json": json.dumps({"hit": {"sounds": ["demo:hit"]}, "other": {"sounds": ["demo:other"]}}),
                    "assets/demo/sounds/hit.ogg": "hit",
                    "assets/demo/sounds/other.ogg": "other",
                }.items():
                    archive.writestr(name, data)
            with ZipFile(package, "w") as archive:
                archive.writestr("windows-x86_64.dll", b"\1demo:textures/entity/golem.png\0textures/entity/huge.png\2")
                archive.writestr("assets/demo/items/press.json", '{"model":"demo:block/press","own":"demo:item/own"}')
                archive.writestr("assets/demo/textures/item/own.png", "port")
                archive.writestr("assets/demo/moddedmc/local_sounds.json", '{"demo:hit":{}}')
            vanilla = {"assets/minecraft/textures/block/stone.png"}
            self.assertEqual(fill(package, [jar], vanilla), [
                "assets/demo/models/block/press.json",
                "assets/demo/sounds.json",
                "assets/demo/sounds/hit.ogg",
                "assets/demo/textures/block/press.png",
                "assets/demo/textures/block/press.png.mcmeta",
                "assets/demo/textures/entity/golem.png",
            ])
            with ZipFile(package) as archive:
                self.assertEqual(archive.read("assets/demo/textures/item/own.png"), b"port")
                self.assertEqual(json.loads(archive.read("assets/demo/sounds.json")), {"hit": {"sounds": ["demo:hit"]}})
            self.assertEqual(fill(package, [jar], vanilla), [])

    def test_every_listed_crate_exists(self):
        self.assertEqual([crate for crate in JARS if not (ROOT / "mods" / crate / "Cargo.toml").is_file()], [])


if __name__ == "__main__":
    unittest.main()
