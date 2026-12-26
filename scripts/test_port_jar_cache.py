import json
import os
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import port_jar


def _make_jar(path, entries):
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, content in entries.items():
            zf.writestr(name, content)


class TestPortJarDiskCache(unittest.TestCase):
    def test_disk_cache_hits_and_matches_cold_scan(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/recipe/ingot.json": json.dumps({
                    "type": "minecraft:crafting_shapeless",
                    "ingredients": [{"item": "minecraft:iron_ingot"}],
                    "result": {"id": "demo:ingot", "count": 1},
                }),
                "assets/demo/lang/en_us.json": json.dumps({"item.demo.ingot": "Demo Ingot"}),
                "com/demo/DemoMod.class": b"\xca\xfe\xba\xbe\x00\x00\x00\x45",
            })

            with mock.patch.dict(os.environ, {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}, clear=False):
                cold = port_jar.Release(jar_path)
                cached_files = list(cache_dir.glob("*.json.z"))
                self.assertEqual(len(cached_files), 1)

                with mock.patch.object(port_jar.zipfile, "ZipFile", side_effect=AssertionError("expected disk cache hit")):
                    warm = port_jar.Release(jar_path)

                self.assertEqual(warm.sha256, cold.sha256)
                self.assertEqual(warm.inline_bucket, cold.inline_bucket)
                self.assertEqual(dict(warm.data), dict(cold.data))
                self.assertEqual(warm.issues, cold.issues)
                self.assertEqual(warm.converted, cold.converted)
                self.assertEqual(dict(warm.hashes), dict(cold.hashes))

    def test_disk_cache_invalidates_when_jar_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            with mock.patch.dict(os.environ, {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}, clear=False):
                first = port_jar.Release(jar_path)
                _make_jar(jar_path, {
                    "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:gold_ore"]}),
                })
                second = port_jar.Release(jar_path)
                self.assertNotEqual(first.sha256, second.sha256)
                self.assertEqual(second.data["demo/tags/item/ores.json"][0]["values"], ["minecraft:gold_ore"])

    def test_corrupt_disk_cache_falls_back_cleanly(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            with mock.patch.dict(os.environ, {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}, clear=False):
                first = port_jar.Release(jar_path)
                for p in cache_dir.glob("*.json.z"):
                    p.write_bytes(b"corrupted-not-zlib")
                rebuilt = port_jar.Release(jar_path)
                self.assertEqual(rebuilt.sha256, first.sha256)
                self.assertEqual(dict(rebuilt.data), dict(first.data))

    def test_opt_out_bypasses_disk_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            with mock.patch.dict(os.environ, {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": "1"}, clear=False):
                port_jar.Release(jar_path)
                self.assertFalse(cache_dir.exists())

    def test_visit_replays_verified_members_on_disk_hit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
                "com/demo/A.class": b"\xca\xfe\xba\xbe",
            })
            seen = []
            with mock.patch.dict(os.environ, {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}, clear=False):
                port_jar.Release(jar_path)
                port_jar.Release(jar_path, visit=lambda kind, name, raw: seen.append((kind, name, raw)))
            self.assertEqual(seen, [("class", "com/demo/A.class", b"\xca\xfe\xba\xbe")])


if __name__ == "__main__":
    unittest.main()
