import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile

import pack_original_art as packer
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

    def test_existing_sound_table_is_merged_without_duplicate_zip_entries(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, "release.jar"), Path(folder, "demo.mmc")
            table = "assets/demo/sounds.json"
            own = {"old": {"subtitle": "from.port", "sounds": ["demo:old"]}}
            wanted = {"sounds": [{"name": "demo:dependency", "type": "event"}]}
            dependency = {"sounds": [{"name": "demo:recording", "volume": 0.8}]}
            with ZipFile(jar, "w") as z:
                z.writestr(table, json.dumps({"new": wanted, "dependency": dependency,
                                             "old": {"sounds": ["demo:wrong"]}, "unused": {"sounds": []}}))
                z.writestr("assets/demo/sounds/recording.ogg", b"fixture recording")
                z.writestr("assets/demo/sounds/wrong.ogg", b"unwanted")
                z.writestr("assets/demo/textures/recording.png", b"not a recording")
            with ZipFile(package, "w") as z:
                z.comment = b"fixture archive"
                z.writestr("assets/demo/moddedmc/local_sounds.json", '{"demo:new":{}}')
                z.writestr(table, json.dumps(own))
                z.writestr("NOTICE", b"fixture credit")
                z.writestr("assets/demo/sounds/old.ogg", b"existing")
            fill(package, [jar])
            with ZipFile(package) as z:
                self.assertEqual(z.comment, b"fixture archive")
                self.assertEqual(z.namelist().count(table), 1)
                self.assertEqual(len(z.namelist()), len(set(z.namelist())))
                self.assertEqual(json.loads(z.read(table)), {**own, "new": wanted, "dependency": dependency})
                self.assertEqual(z.read("NOTICE"), b"fixture credit")
                self.assertEqual(z.read("assets/demo/sounds/old.ogg"), b"existing")
                self.assertEqual(z.read("assets/demo/sounds/recording.ogg"), b"fixture recording")
                self.assertNotIn("assets/demo/sounds/wrong.ogg", z.namelist())
                self.assertNotIn("assets/demo/textures/recording.png", z.namelist())
            first = package.read_bytes()
            self.assertEqual(fill(package, [jar]), [])
            self.assertEqual(package.read_bytes(), first)

    def test_exact_native_names_preserve_namespace_kind_and_path(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, "release.jar"), Path(folder, "demo.mmc")
            wanted = {"assets/demo/textures/entity/golem_hd.png", "assets/demo/models/block/press.json"}
            with ZipFile(jar, "w") as z:
                for name in wanted | {"assets/demo/textures/entity/golem.png", "assets/other/textures/entity/golem_hd.png",
                                      "assets/demo/models/entity/golem_hd.json", "assets/demo/textures/block/press.png"}:
                    z.writestr(name, "{}")
            with ZipFile(package, "w") as z:
                z.writestr("linux-x86_64.so", b"demo:textures/entity/golem_hd.png\0assets/demo/models/block/press.json\0")
            self.assertEqual(set(fill(package, [jar])), wanted)

    def test_nested_sound_ids_respect_namespace_and_cycles(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, "release.jar"), Path(folder, "demo.mmc")
            with ZipFile(jar, "w") as z:
                z.writestr("assets/demo/sounds.json", '{"go":{"sounds":[{"type":"event","name":"other:next"}]},'
                           '"next":{"sounds":["demo:wrong"]}}')
                z.writestr("assets/other/sounds.json", '{"next":{"sounds":["other:record",'
                           '{"type":"event","name":"demo:go"}]}}')
                z.writestr("assets/other/sounds/record.ogg", b"yes")
                z.writestr("assets/demo/sounds/wrong.ogg", b"no")
            with ZipFile(package, "w") as z:
                z.writestr("assets/demo/moddedmc/local_sounds.json", '{"demo:go":{}}')
            self.assertEqual(set(fill(package, [jar])), {"assets/demo/sounds.json", "assets/other/sounds.json",
                                                         "assets/other/sounds/record.ogg"})
            first = package.read_bytes()
            self.assertEqual(fill(package, [jar]), [])
            self.assertEqual(package.read_bytes(), first)

    def test_cli_reports_missing_checkouts_before_build(self):
        with tempfile.TemporaryDirectory() as folder:
            cache, out = Path(folder, "jars"), Path(folder, "out")
            cache.mkdir()
            for name in ("alexsmobs-1.22.9.jar", "minecraft-1.20.1-client.jar",
                         "smallships-2.0.2-fabric-1.20.1.jar"):
                with ZipFile(cache / name, "w"):
                    pass
            result = subprocess.run([sys.executable, str(ROOT / "scripts" / "pack_original_art.py"),
                                     "--jars", str(cache), "--out", str(out), "alexs-mobs", "small-ships"],
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(str(cache.parent / "alexs-mobs-1.22.9-src"), result.stderr)
            self.assertIn(str(cache.parent / "smallships-2.0.2-src"), result.stderr)
            self.assertNotIn("Traceback", result.stderr)
            self.assertFalse(out.exists())

    def test_cli_merges_definition_when_recording_is_already_packed(self):
        # Stub only the native build: use real CLI parsing, source selection, ZIP IO and reporting.
        with tempfile.TemporaryDirectory() as folder:
            cache, out = Path(folder, "jars"), Path(folder, "out")
            cache.mkdir()
            out.mkdir()
            jar_name, table = JARS["quark"][0], "assets/quark/sounds.json"
            with ZipFile(cache / jar_name, "w") as z:
                z.writestr(table, '{"fixture":{"sounds":["quark:fixture"]}}')

            def build_fixture(crate, jars, source, destination):
                self.assertEqual((crate, jars, source, destination), ("quark", [jar_name], cache, out))
                with ZipFile(out / "quark.mmc", "w") as z:
                    z.writestr(table, "{}")
                    z.writestr("assets/quark/moddedmc/local_sounds.json", '{"quark:fixture":{}}')
                    z.writestr("assets/quark/sounds/fixture.ogg", b"existing synthetic bytes")

            argv = ["pack_original_art.py", "--jars", str(cache), "--out", str(out), "quark"]
            with (patch.object(sys, "argv", argv),
                  patch.object(packer, "build", side_effect=build_fixture),
                  contextlib.redirect_stdout(io.StringIO())):
                packer.main()
            with ZipFile(out / "quark.mmc") as z:
                self.assertEqual(z.namelist().count(table), 1)
                self.assertEqual(json.loads(z.read(table)), {"fixture": {"sounds": ["quark:fixture"]}})
                self.assertEqual(z.read("assets/quark/sounds/fixture.ogg"), b"existing synthetic bytes")

    def test_create_more_recipes_borrows_only_named_create_assets_with_notice(self):
        with tempfile.TemporaryDirectory() as folder:
            cache = Path(folder)
            jar, package = cache / packer.CREATE, cache / "create-more-recipes.mmc"
            self.assertEqual(JARS["create-more-recipes"], [jar.name])
            stem = "assets/create/models/block/blaze_burner/"
            obj, mtl, untouched = (stem + n for n in ["blaze_flame.obj", "blaze_flame.mtl", "unused.mtl"])
            notice, bundled_notice = packer.CREATE_NOTICE
            with ZipFile(jar, "w") as z:
                z.writestr(obj, "  mtllib blaze_flame.mtl # material\\nmtllib ../elsewhere.mtl\\n")
                z.writestr(mtl, "newmtl m_0\\nmap_Kd #0\\n")
                z.writestr(untouched, "unused")
                z.writestr(stem + "../elsewhere.mtl", "do not follow")
                z.writestr(notice, "Create Team: original asset license")
            with ZipFile(package, "w") as z:
                z.writestr("assets/cmr/moddedmc/display_parts.json", json.dumps({
                    "snowman_cooler/flame": {"obj": "create:models/block/blaze_burner/blaze_flame.obj"}}))
                z.writestr("LICENSE.md", b"port's own license")
            self.assertEqual(set(fill(package, [jar])), {obj, mtl, bundled_notice})
            before = package.read_bytes()
            self.assertEqual(fill(package, [jar]), [])
            self.assertEqual(package.read_bytes(), before)
            with ZipFile(package) as z, ZipFile(jar) as original:
                for carried, upstream in [(obj, obj), (mtl, mtl), (bundled_notice, notice)]:
                    self.assertEqual(z.read(carried), original.read(upstream))
                self.assertNotIn(untouched, z.namelist())
                self.assertEqual(z.read("LICENSE.md"), b"port's own license")

    def test_create_notice_is_included_for_a_definition_only_merge(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, packer.CREATE), Path(folder, "port.mmc")
            source, target = packer.CREATE_NOTICE
            table = "assets/create/sounds.json"
            with ZipFile(jar, "w") as z:
                z.writestr(table, '{"wrench":{"sounds":["create:wrench"]}}')
                z.writestr(source, "original notice")
            with ZipFile(package, "w") as z:
                z.writestr(table, '{"local":{"sounds":[]}}')
                z.writestr("assets/create/moddedmc/local_sounds.json", '{"create:wrench":{}}')
                z.writestr("assets/create/sounds/wrench.ogg", b"already carried")
            self.assertEqual(fill(package, [jar]), [target])
            before = package.read_bytes()
            self.assertEqual(fill(package, [jar]), [])
            self.assertEqual(package.read_bytes(), before)
            with ZipFile(package) as z:
                self.assertEqual(set(json.loads(z.read(table))), {"local", "wrench"})
                self.assertEqual(z.read(target), b"original notice")
                self.assertEqual(z.read("assets/create/sounds/wrench.ogg"), b"already carried")

    def test_create_dependency_with_no_asset_notice_fails_before_changing_package(self):
        with tempfile.TemporaryDirectory() as folder:
            jar, package = Path(folder, packer.CREATE), Path(folder, "port.mmc")
            with ZipFile(jar, "w") as z:
                z.writestr("assets/create/models/item/shaft.json", "{}")
            with ZipFile(package, "w") as z:
                z.writestr("assets/cmr/items/shaft.json", '{"model":"create:item/shaft"}')
            before = package.read_bytes()
            with self.assertRaisesRegex(ValueError, "Create asset license"):
                fill(package, [jar])
            self.assertEqual(package.read_bytes(), before)

    def test_every_listed_crate_exists(self):
        paths = [f"mods/{crate}/Cargo.toml" for crate in JARS]
        if (ROOT / ".git").exists():
            sparse = subprocess.run(["git", "config", "--bool", "core.sparseCheckout"],
                                    cwd=ROOT, capture_output=True, text=True)
            if sparse.returncode not in (0, 1):
                sparse.check_returncode()
            if sparse.stdout.strip() == "true":
                # Scripts CI checks out only selected paths. Check the same inventory in
                # Git's committed tree without broadening checkout or skipping the test.
                output = subprocess.check_output(
                    ["git", "ls-tree", "-r", "--name-only", "-z", "HEAD", "--", *paths], cwd=ROOT, text=True)
                tracked = set(output.split("\0"))
                self.assertEqual([path for path in paths if path not in tracked], [])
                return
        self.assertEqual([path for path in paths if not (ROOT / path).is_file()], [])


if __name__ == "__main__":
    unittest.main()
