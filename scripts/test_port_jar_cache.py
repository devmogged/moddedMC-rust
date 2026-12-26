import json
import os
import sys
import tempfile
import unittest
import zipfile
import zlib
from pathlib import Path
from types import SimpleNamespace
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
            root = Path(tmp).resolve()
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
            root = Path(tmp).resolve()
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
            root = Path(tmp).resolve()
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

    def test_disk_cache_bounds_and_complete_single_stream_before_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            env = {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}
            with mock.patch.dict(os.environ, env, clear=False):
                cold = port_jar.Release(jar_path)
                entry, = cache_dir.glob("*.json.z")
                blob = entry.read_bytes()
                payload = zlib.decompress(blob)
                key = cold.sha256, None, True, False
                size = jar_path.stat().st_size

                # Inclusive limits still allow the genuine warm document.
                with (mock.patch.object(port_jar, "_DISK_CACHE_MAX_ENTRY_BYTES", len(blob)),
                      mock.patch.object(port_jar, "_DISK_CACHE_MAX_PAYLOAD_BYTES", len(payload)),
                      mock.patch.object(port_jar.zipfile, "ZipFile",
                                        side_effect=AssertionError("expected cache hit"))):
                    warm = port_jar.Release(jar_path)
                self.assertEqual(dict(warm.data), dict(cold.data))

                # Metadata is not the only size bound: the actual file read
                # itself asks for at most the compressed limit plus one byte.
                stream = mock.MagicMock()
                stream.__enter__.return_value = stream
                stream.read.return_value = blob + b"x"
                with (mock.patch.object(port_jar, "_DISK_CACHE_MAX_ENTRY_BYTES", len(blob)),
                      mock.patch.object(Path, "open", return_value=stream),
                      mock.patch.object(port_jar.json, "loads",
                                        side_effect=AssertionError("oversized cache decoded"))):
                    self.assertFalse(port_jar._load_jar_disk_cache(key, SimpleNamespace(), size))
                stream.read.assert_called_once_with(len(blob) + 1)

                for bad, compressed_limit, payload_limit in [
                    (blob, len(blob) - 1, len(payload)),
                    (blob, len(blob), len(payload) - 1),
                    (blob[:-1], len(blob), len(payload)),
                    (blob + b"garbage", len(blob) + 7, len(payload)),
                    (blob + zlib.compress(b"{}"), len(blob) + len(zlib.compress(b"{}")), len(payload)),
                ]:
                    with self.subTest(compressed_limit=compressed_limit,
                                      payload_limit=payload_limit, bytes=len(bad)):
                        entry.write_bytes(bad)
                        with (mock.patch.object(port_jar, "_DISK_CACHE_MAX_ENTRY_BYTES", compressed_limit),
                              mock.patch.object(port_jar, "_DISK_CACHE_MAX_PAYLOAD_BYTES", payload_limit)):
                            result = SimpleNamespace()
                            with mock.patch.object(port_jar.json, "loads",
                                                   side_effect=AssertionError("invalid cache decoded")):
                                self.assertFalse(port_jar._load_jar_disk_cache(key, result, size))
                            self.assertEqual(vars(result), {})
                            # A miss still performs ordinary complete cold admission.
                            with mock.patch.object(port_jar, "_save_jar_disk_cache"):
                                restored = port_jar.Release(jar_path)
                            self.assertEqual(dict(restored.data), dict(cold.data))
                            self.assertEqual(dict(restored.hashes), dict(cold.hashes))

    def test_disk_cache_writer_skips_payload_above_reader_limit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            env = {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}
            with mock.patch.dict(os.environ, env, clear=False):
                cold = port_jar.Release(jar_path)
                # Prove this exact resolved root admits a normal cache write
                # before imposing the intentionally too-small payload limit.
                entry, = cache_dir.glob("*.json.z")
                entry.unlink()
                cache_dir.rmdir()
                with mock.patch.object(port_jar, "_DISK_CACHE_MAX_PAYLOAD_BYTES", 1):
                    result = port_jar.Release(jar_path)
                self.assertEqual(dict(result.data), dict(cold.data))
                self.assertFalse(cache_dir.exists())

    def test_linked_disk_cache_leaf_or_root_is_never_read_or_replaced(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            env = {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}
            with mock.patch.dict(os.environ, env, clear=False):
                cold = port_jar.Release(jar_path)
                entry, = cache_dir.glob("*.json.z")
                original = entry.read_bytes()
                outside = root / "outside"
                outside.mkdir()
                target = outside / entry.name
                entry.rename(target)
                try:
                    entry.symlink_to(target)
                except (OSError, NotImplementedError):
                    self.skipTest("symlinks unavailable")
                for linked_root in (False, True):
                    if linked_root:
                        entry.unlink()
                        cache_dir.rmdir()
                        try:
                            cache_dir.symlink_to(outside, target_is_directory=True)
                        except (OSError, NotImplementedError):
                            self.skipTest("directory symlinks unavailable")
                    with self.subTest(linked_root=linked_root):
                        # The selected real source uses built-in open. Neither cache
                        # load nor save needs to open the linked cache leaf.
                        with mock.patch.object(Path, "open",
                                               side_effect=AssertionError("linked cache file opened")):
                            rebuilt = port_jar.Release(jar_path)
                        self.assertEqual(dict(rebuilt.data), dict(cold.data))
                        self.assertEqual(dict(rebuilt.hashes), dict(cold.hashes))
                        self.assertTrue(cache_dir.is_symlink() if linked_root else entry.is_symlink())
                        self.assertEqual(target.read_bytes(), original)

    @unittest.skipUnless(hasattr(os, "mkfifo"), "requires a nonregular FIFO")
    def test_nonregular_disk_cache_entry_is_not_opened_or_replaced(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            _make_jar(jar_path, {
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
            })
            env = {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}
            with mock.patch.dict(os.environ, env, clear=False):
                cold = port_jar.Release(jar_path)
                entry, = cache_dir.glob("*.json.z")
                entry.unlink()
                os.mkfifo(entry)
                with mock.patch.object(Path, "open", side_effect=AssertionError("FIFO opened")):
                    rebuilt = port_jar.Release(jar_path)
                self.assertEqual(dict(rebuilt.data), dict(cold.data))
                self.assertTrue(entry.is_fifo())

    def test_disk_cache_typed_rows_and_class_inventory_must_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar_path = root / "sample.jar"
            cache_dir = root / "cache"
            base = "com/demo/A.class"
            shadow = "META-INF/versions/17/com/demo/A.class"
            manifest = "META-INF/Manifest.Mf"
            _make_jar(jar_path, {
                base: b"\xca\xfe\xba\xbe",
                "data/demo/tags/item/ores.json": json.dumps({"values": ["minecraft:iron_ore"]}),
                manifest: b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n",
                shadow: b"\xca\xfe\xba\xbf",
            })
            env = {"MMC_PORT_JAR_CACHE_DIR": str(cache_dir), "MMC_PORT_NO_JAR_CACHE": ""}
            with mock.patch.dict(os.environ, env, clear=False):
                cold = port_jar.Release(jar_path)
                expected = port_jar.port_classfile.class_members(cold.hashes)
                self.assertEqual(expected.paths, (base, shadow))
                self.assertEqual(expected.manifests, (manifest,))
                self.assertEqual(expected.conservative_shadows, frozenset({"com/demo/A"}))
                self.assertEqual(expected.numeric_shadows, frozenset({"com/demo/A"}))
                self.assertEqual(expected.jvm_shadows, frozenset({"com/demo/A"}))
                entry, = cache_dir.glob("*.json.z")
                original = entry.read_bytes()
                with mock.patch.object(port_jar.zipfile, "ZipFile",
                                       side_effect=AssertionError("expected cache hit")):
                    warm = port_jar.Release(jar_path)
                self.assertEqual(port_jar.port_classfile.class_members(warm.hashes), expected)

                key = cold.sha256, None, True, False
                size = jar_path.stat().st_size
                for mutation in (
                    lambda obj: obj.update(class_paths=[1]),
                    lambda obj: obj.update(class_paths=[base]),
                    lambda obj: obj.update(class_paths=[shadow, base]),
                    lambda obj: obj.update(manifests=[]),
                    lambda obj: obj.update(manifests=["META-INF/wrong.MF"]),
                    lambda obj: obj["hashes"].append(obj["hashes"][0]),
                    lambda obj: obj["hashes"][0].__setitem__(1, 1),
                    lambda obj: obj["hashes"].__setitem__(0, "bad"),
                    lambda obj: obj["data"][0].__setitem__(0, 1),
                    lambda obj: obj["data"][0].__setitem__(2, 5),
                    lambda obj: obj["data"].__setitem__(0, ["bad"]),
                    lambda obj: obj["data"].append(obj["data"][0]),
                    lambda obj: obj.update(data={}),
                ):
                    with self.subTest(mutation=mutation):
                        doc = json.loads(zlib.decompress(original))
                        mutation(doc)
                        entry.write_bytes(zlib.compress(json.dumps(doc).encode("utf-8")))
                        result = SimpleNamespace()
                        with mock.patch.object(port_jar.port_classfile, "index_class_members",
                                               side_effect=AssertionError("inconsistent cache indexed")):
                            self.assertFalse(port_jar._load_jar_disk_cache(key, result, size))
                        self.assertEqual(vars(result), {})
                        # Ordinary cold admission restores the complete class
                        # index and original data; no synthetic cache hit can
                        # conceal the versioned shadow or actual manifest.
                        with mock.patch.object(port_jar, "_save_jar_disk_cache"):
                            restored = port_jar.Release(jar_path)
                        self.assertEqual(dict(restored.hashes), dict(cold.hashes))
                        self.assertEqual(dict(restored.data), dict(cold.data))
                        self.assertEqual(port_jar.port_classfile.class_members(restored.hashes), expected)

    def test_opt_out_bypasses_disk_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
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
            root = Path(tmp).resolve()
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
