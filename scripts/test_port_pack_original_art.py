import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
import warnings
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

    def test_selected_visual_copy_is_typed_immutable_and_owner_pinned(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            native, result = root / "demo.mmc", root / "visual.mmc"
            demo, other, create = root / "demo.jar", root / "other.jar", root / packer.CREATE
            client = root / "stock-client.jar"
            own = {
                "linux-x86_64.so": b"unused:models/block/unwanted\0unused:sounds/other",
                "data/marker.json": b"native data",
                "assets/demo/models/block/native.json": b'{"textures":{"all":"demo:block/native_own"}}',
                "assets/demo/textures/block/native_own.png": b"native visual",
                "assets/demo/sounds/existing.ogg": b"synthetic existing payload",
            }
            notice, credit = packer.CREATE_NOTICE
            demo_assets = {
                "assets/demo/blockstates/machine.json": b'{"variants":{"":{"model":"demo:block/machine"}}}',
                "assets/demo/models/block/machine.json": (
                    b'{"parent":"block/cube_all","textures":{"all":"demo:block/machine","particle":"#all"},'
                    b'"elements":[{"faces":{"north":{"texture":"other:block/lit"}}}],'
                    b'"overrides":[{"model":"create:item/shaft"}],"ignored":"demo:sounds/unwanted"}'
                ),
                "assets/demo/textures/block/machine.png": b"machine",
                "assets/demo/textures/block/machine.png.mcmeta": b"{}",
                "assets/demo/models/block/native.json": b'{"textures":{"all":"demo:block/unused"}}',
                "assets/demo/textures/block/native_own.png": b"not the native override",
                "assets/demo/textures/block/native_own.png.mcmeta": b"must not animate native override",
                "assets/demo/textures/block/unused.png": b"must not follow overridden model",
                "assets/demo/moddedmc/full_outline_materials.txt": b"not visual authority",
                "assets/demo/sounds/unwanted.ogg": b"synthetic unselected payload",
                "assets/demo/models/block/unused.json": b"unused invalid JSON",
            }
            other_assets = {
                "assets/other/blockstates/connector.json": (
                    b'{"multipart":[{"apply":[{"model":"other:block/lamp"},{"model":"demo:block/native"}]}]}'
                ),
                "assets/other/models/block/lamp.json": b'{"parent":"demo:block/machine"}',
                "assets/other/textures/block/lit.png": b"lit",
            }
            create_assets = {
                "assets/create/models/item/shaft.json": (
                    b'{"parent":"minecraft:builtin/generated","textures":{"layer0":"create:item/shaft"}}'
                ),
                "assets/create/textures/item/shaft.png": b"shaft",
                notice: b"synthetic exact owner notice",
            }
            for path, entries in ((native, own), (demo, demo_assets), (other, other_assets),
                                  (create, create_assets)):
                with ZipFile(path, "w") as archive:
                    if path == native:
                        archive.comment = b"keep native comment"
                    for name, raw in entries.items():
                        archive.writestr(name, raw)
            vanilla_parent = "assets/minecraft/models/block/cube_all.json"
            with ZipFile(client, "w") as archive:
                archive.writestr(vanilla_parent, b"names only; not a JSON object")
                archive.writestr("assets/other/textures/block/lit.png", b"not a vanilla path")

            def pin(path):
                return {"path": str(path), "sha256": packer.visual_sha(path)}

            before = native.read_bytes()
            plan = {"package": pin(native), "output": str(result), "sources": [pin(demo), pin(other), pin(create)],
                    "vanilla": [pin(client)], "seeds": ["assets/demo/blockstates/machine.json",
                                                       "assets/other/blockstates/connector.json"]}
            plan_file = root / "visual.json"
            plan_file.write_text(json.dumps(plan), encoding="utf-8")
            args = [sys.executable, str(ROOT / "scripts" / "pack_original_art.py"),
                    "--visual-seed-plan", str(plan_file)]
            rejected = subprocess.run([*args, "--plan-sha256", "0" * 64], capture_output=True, text=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertFalse(result.exists())
            run = subprocess.run([*args, "--plan-sha256", packer.visual_sha(plan_file)],
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            report = json.loads(run.stdout)
            added = {name: demo_assets[name] for name in ("assets/demo/blockstates/machine.json",
                                                            "assets/demo/models/block/machine.json",
                                                            "assets/demo/textures/block/machine.png",
                                                            "assets/demo/textures/block/machine.png.mcmeta")}
            added.update(other_assets)
            added.update({name: raw for name, raw in create_assets.items() if name != notice})
            added[credit] = create_assets[notice]
            self.assertEqual(set(report["added"]), set(added))
            self.assertEqual(report["selected"][vanilla_parent], "vanilla")
            self.assertEqual(report["selected"]["assets/demo/models/block/native.json"], "native")
            self.assertEqual(report["prior_entries"], len(own))
            self.assertEqual(report["input_sha256"], plan["package"]["sha256"])
            self.assertEqual(report["output_sha256"], packer.visual_sha(result))
            self.assertEqual(native.read_bytes(), before)
            with ZipFile(result) as archive:
                self.assertEqual(archive.comment, b"keep native comment")
                self.assertEqual(len(archive.namelist()), len(own) + len(added))
                self.assertEqual({name: archive.read(name) for name in archive.namelist()}, {**own, **added})
            for path, records in ((demo, demo_assets), (other, other_assets), (create, create_assets)):
                for name in set(added) & records.keys():
                    self.assertEqual(report["added"][name]["source_sha256"], packer.visual_sha(path))
            self.assertEqual(report["added"][credit]["source_sha256"], packer.visual_sha(create))

    def test_selected_visual_copy_rejects_unsafe_or_unproved_inputs_without_publication(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            package, donor, conflicting = root / "native.mmc", root / "demo.jar", root / "conflict.jar"
            result = root / "selected.mmc"
            with ZipFile(package, "w") as archive:
                archive.writestr("linux-x86_64.so", b"unchanged input")
            model = "assets/demo/models/block/ok.json"
            with ZipFile(donor, "w") as archive:
                archive.writestr(model, "{}")
                archive.writestr("assets/demo/models/block/missing.json", '{"parent":"demo:block/not_here"}')
                archive.writestr("assets/demo/models/block/custom.json", '{"loader":"neoforge:obj"}')
                archive.writestr("assets/demo/models/block/cyclic.json", '{"parent":"demo:block/cyclic"}')
                archive.writestr("assets/demo/models/block/duplicate.json", '{"parent":"demo:block/ok","parent":"demo:block/ok"}')
                archive.writestr("assets/demo/models/block/nonfinite.json", '{"elements":NaN}')
                archive.writestr("assets/demo/models/block/nonfinite-exponent.json", '{"unused":1e9999}')
                archive.writestr("assets/demo/models/block/escape.json", '{"parent":"demo:../ok"}')
                archive.writestr("assets/demo/moddedmc/full_outline_materials.txt", "not visual")
                archive.writestr("assets/demo/sounds/unsupported.ogg", b"synthetic bytes")
            with ZipFile(conflicting, "w") as archive:
                archive.writestr(model, "{}")

            def pin(path):
                return {"path": str(path), "sha256": packer.visual_sha(path)}

            good = {"package": pin(package), "output": str(result), "sources": [pin(donor)],
                    "vanilla": [], "seeds": [model]}
            before = package.read_bytes()
            cases = [
                (dict(good, seeds=["assets/demo/models/block/missing.json"]), "missing or ambiguous"),
                (dict(good, seeds=["assets/demo/models/block/custom.json"]), "unsupported custom"),
                (dict(good, seeds=["assets/demo/models/block/cyclic.json"]), "cyclic"),
                (dict(good, seeds=["assets/demo/models/block/duplicate.json"]), "duplicate JSON"),
                (dict(good, seeds=["assets/demo/models/block/nonfinite.json"]), "nonfinite JSON"),
                (dict(good, seeds=["assets/demo/models/block/nonfinite-exponent.json"]), "nonfinite JSON"),
                (dict(good, seeds=["assets/demo/models/block/escape.json"]), "noncanonical"),
                (dict(good, seeds=["assets/demo/textures/block/ok.png.mcmeta"]), "metadata is selected"),
                (dict(good, seeds=["assets/demo/moddedmc/full_outline_materials.txt"]), "not a selected visual"),
                (dict(good, seeds=["assets/demo/sounds/unsupported.ogg"]), "not a selected visual"),
                (dict(good, sources=[pin(donor), pin(conflicting)]), "missing or ambiguous"),
                (dict(good, sources=[dict(pin(donor), sha256="0" * 64)]), "hash mismatch"),
            ]
            for plan, reason in cases:
                with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                    packer.fill_visual_seeds(plan)
                self.assertFalse(result.exists())
                self.assertEqual(package.read_bytes(), before)
            duplicate = root / "duplicate.jar"
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                with ZipFile(duplicate, "w") as archive:
                    archive.writestr(model, "{}")
                    archive.writestr(model, "{}")
            with self.assertRaisesRegex(ValueError, "missing or ambiguous"):
                packer.fill_visual_seeds(dict(good, sources=[pin(duplicate)]))
            self.assertFalse(result.exists())
            for name in (packer.CREATE, "renamed-original.jar"):
                create = root / name
                with ZipFile(create, "w") as archive:
                    archive.writestr("assets/create/models/item/shaft.json", "{}")
                with self.assertRaisesRegex(ValueError, "Create asset license"):
                    packer.fill_visual_seeds(dict(good, sources=[pin(create)], seeds=["assets/create/models/item/shaft.json"]))
                self.assertFalse(result.exists())
            renamed = root / "cross-namespace-create.jar"
            origin, credit = packer.CREATE_NOTICE
            with ZipFile(renamed, "w") as archive:
                archive.writestr(model, "{}")
                archive.writestr(origin, b"known exact owner notice in renamed archive")
            notice_result = root / "notice.mmc"
            report = packer.fill_visual_seeds(dict(good, sources=[pin(renamed)], output=str(notice_result)))
            self.assertIn(credit, report["added"])
            with ZipFile(notice_result) as archive:
                self.assertEqual(archive.read(credit), b"known exact owner notice in renamed archive")
            duplicated_notice = root / "duplicate-notice.jar"
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                with ZipFile(duplicated_notice, "w") as archive:
                    archive.writestr(model, "{}")
                    archive.writestr(origin, b"first")
                    archive.writestr(origin, b"second")
            with self.assertRaisesRegex(ValueError, "Create asset license"):
                packer.fill_visual_seeds(dict(good, sources=[pin(duplicated_notice)]))
            self.assertFalse(result.exists())
            result.write_bytes(b"existing destination")
            with self.assertRaisesRegex(ValueError, "new canonical"):
                packer.fill_visual_seeds(good)
            self.assertEqual(result.read_bytes(), b"existing destination")
            self.assertEqual(package.read_bytes(), before)

    def test_static_item_wrapper_seed_follows_only_its_model_and_texture(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            package, donor, result = root / "base.mmc", root / "owner.jar", root / "copy.mmc"
            wrapper = "assets/demo/items/upgrade.json"
            model = "assets/demo/models/item/upgrade.json"
            texture = "assets/demo/textures/item/upgrade.png"
            raw = {
                wrapper: b'{"model":{"type":"minecraft:model","model":"demo:item/upgrade"}}',
                model: b'{"textures":{"layer0":"demo:item/upgrade"}}',
                texture: b"fixture texture",
            }
            with ZipFile(package, "w") as archive:
                archive.comment = b"native package"
                archive.writestr("linux-x86_64.so", b"fixture binary")
                archive.writestr("assets/demo/items/backpack.json", b'{"generated":"native"}')
            original = package.read_bytes()
            rejected = {
                "custom": {"model": {"type": "demo:backpack", "base": "demo:block/backpack"}},
                "tints": {"model": {"type": "minecraft:model", "model": "demo:item/upgrade", "tints": []}},
                "condition": {"model": {"type": "minecraft:condition", "on_true": {"model": "demo:item/upgrade"}}},
                "extra": {"model": {"type": "minecraft:model", "model": "demo:item/upgrade"}, "hand_animation_on_swap": False},
                "builtin": {"model": {"type": "minecraft:model", "model": "builtin/generated"}},
                "named-builtin": {"model": {"type": "minecraft:model", "model": "minecraft:builtin/generated"}},
            }
            with ZipFile(donor, "w") as archive:
                for name, data in raw.items():
                    archive.writestr(name, data)
                for name, obj in rejected.items():
                    archive.writestr(f"assets/demo/items/{name}.json", json.dumps(obj))
                archive.writestr("assets/demo/models/item/unselected.json", "{}")
                archive.writestr("assets/minecraft/models/builtin/generated.json", "{}")
            def pin(path):
                return {"path": str(path), "sha256": packer.visual_sha(path)}
            plan = {"package": pin(package), "output": str(result), "sources": [pin(donor)],
                    "vanilla": [], "seeds": [wrapper]}
            # The same visual path helper used by reproduced stage mode still
            # refuses items. Only the explicitly typed seed route admits it.
            with self.assertRaisesRegex(ValueError, "not a selected visual asset path"):
                packer.visual_path(wrapper)
            for name in rejected:
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, "unsupported selected static item"):
                    packer.fill_visual_seeds(dict(plan, seeds=[f"assets/demo/items/{name}.json"]))
                self.assertFalse(result.exists())
                self.assertEqual(package.read_bytes(), original)
            report = packer.fill_visual_seeds(plan)
            self.assertEqual(set(report["added"]), set(raw))
            self.assertEqual(package.read_bytes(), original)
            with ZipFile(result) as archive:
                self.assertEqual(archive.comment, b"native package")
                self.assertEqual(archive.read("linux-x86_64.so"), b"fixture binary")
                self.assertEqual(archive.read("assets/demo/items/backpack.json"), b'{"generated":"native"}')
                for name, data in raw.items():
                    self.assertEqual(archive.read(name), data)
                    self.assertEqual(report["added"][name]["source_sha256"], plan["sources"][0]["sha256"])
                self.assertNotIn("assets/demo/models/item/unselected.json", archive.namelist())

    def test_every_listed_crate_exists(self):
        paths = [f"mods/{'chunky' if crate == 'port-chunky' else crate}/Cargo.toml" for crate in JARS]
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


class OwnedReleaseTest(unittest.TestCase):
    def fixture(self, folder, crate, release, native=None):
        jar = Path(folder, JARS[crate][0])
        package = Path(folder, crate + ".mmc")
        with ZipFile(jar, "w") as z:
            for name, raw in release.items():
                z.writestr(name, raw)
        with ZipFile(package, "w") as z:
            z.comment = b"native package"
            z.writestr("linux-x86_64.so", b"fixture")
            for name, raw in {"mod.json": json.dumps({"id": crate}), **(native or {})}.items():
                z.writestr(name, raw)
        namespace, _ = packer.OWNED_RELEASES[crate]
        self.enterContext(patch.dict(packer.OWNED_RELEASES, {crate: (namespace, packer.visual_sha(jar))}))
        return package, jar

    def test_package_gets_dynamic_art_only_from_its_owner(self):
        for crate, paths in [
            ("recruits", ["textures/gui/image/group/axe.png", "models/item/held_banner_item.json",
                          "lang/de_de.json", "blockstates/nomad_block.json"]),
            ("port-chunky", ["icon.png"]),
        ]:
            with self.subTest(crate=crate), tempfile.TemporaryDirectory() as folder:
                prefix = "assets/" + packer.OWNED_RELEASES[crate][0] + "/"
                wanted = {prefix + path: b"{}" for path in paths}
                extra = {"assets/minecraft/textures/item/apple.png": b"foreign",
                         prefix + "sounds/music/disc.ogg": b"excluded",
                         prefix + "moddedmc/screens.json": b"foreign layout",
                         "data/recruits/recipes/recipe.json": b"gameplay"}
                if crate == "port-chunky":
                    extra[prefix + "textures/private.png"] = b"unselected"
                package, jar = self.fixture(folder, crate, wanted | extra)
                self.assertEqual(fill(package, [jar]), sorted(wanted))
                with ZipFile(package) as z:
                    self.assertEqual(set(z.namelist()), set(wanted) | {"mod.json", "linux-x86_64.so"})
                    self.assertEqual({n: z.read(n) for n in wanted}, wanted)
                    self.assertEqual(z.comment, b"native package")
                before = package.read_bytes()
                self.assertEqual(fill(package, [jar]), [])
                self.assertEqual(package.read_bytes(), before)

    def test_farmers_release_keeps_live_screen_and_port_overlays(self):
        root = "assets/farmersdelight/"
        pot = root + "textures/gui/cooking_pot.png"
        alt = root + "textures/gui/moddedmc/cooking_pot.png"
        screen = root + "moddedmc/screens.json"
        sidecar = root + "textures/block/stove_top_on.png.mcmeta"
        model = "models/item/skillet_cooking.json"
        lang, sounds = root + "lang/en_us.json", root + "sounds.json"
        effect = root + "sounds/block/cooking_pot/boil_soup1.ogg"
        release = {pot: b"original", sidecar: b'{"animation":{}}', root + model: b'{"parent":"builtin/entity"}',
                   lang: b'{"original":"one","both":"upstream"}', sounds: b'{"boil":{"sounds":[]}}',
                   effect: b"fixture", "assets/emi/recipe/defaults/farmersdelight.json": b"excluded"}
        native = {pot: b"adapted", screen: b'{"cooking_pot":{"texture":"textures/gui/cooking_pot.png","slots":[7]}}',
                  sidecar: b'{ "animation": {} }', root + model: b'{"parent":"farmersdelight:block/skillet"}',
                  lang: b'{"both":"port","mine":"two"}', sounds: b'{"local":{"sounds":[]}}'}
        approved = packer.hashlib.sha1(b"blob 7\0adapted").hexdigest()
        with tempfile.TemporaryDirectory() as folder, patch.object(packer, "FD_POT_BLOB", approved):
            package, jar = self.fixture(folder, "farmersdelight", release, native)
            stock = package.read_bytes()
            with patch.object(packer, "FD_POT_BLOB", "wrong"), self.assertRaisesRegex(ValueError, "cooking pot"):
                fill(package, [jar])
            self.assertEqual(package.read_bytes(), stock)
            fill(package, [jar])
            with ZipFile(package) as z:
                self.assertEqual(len(z.namelist()), len(set(z.namelist())))
                self.assertEqual(z.read(pot), b"original")
                self.assertEqual(z.read(alt), native[pot])
                self.assertEqual(json.loads(z.read(screen))["cooking_pot"],
                                 {"texture": alt[len(root):], "slots": [7]})
                self.assertEqual(z.read(root + model), native[root + model])
                self.assertEqual(z.read(root + "moddedmc/originals/" + model), release[root + model])
                self.assertEqual(json.loads(z.read(lang)), {"both": "port", "mine": "two", "original": "one"})
                self.assertEqual(set(json.loads(z.read(sounds))), {"boil", "local"})
                self.assertEqual(z.read(sidecar), release[sidecar])
                self.assertEqual(z.read(effect), release[effect])
                self.assertEqual(z.read("linux-x86_64.so"), b"fixture")
                self.assertFalse(any(name.startswith("assets/emi/") for name in z.namelist()))
            before = package.read_bytes()
            self.assertEqual(fill(package, [jar]), [])
            self.assertEqual(package.read_bytes(), before)

    def test_wrong_pin_owner_unsafe_path_or_conflict_never_modifies_native(self):
        path = "assets/recruits/textures/entity/guard.png"
        for reason in ("pin", "owner", "unsafe", "conflict", "duplicate", "second"):
            with self.subTest(reason=reason), tempfile.TemporaryDirectory() as folder:
                release = {path: b"original"}
                native = {}
                if reason == "owner":
                    native["mod.json"] = b'{"id":"other"}'
                if reason == "unsafe":
                    release["assets/recruits/textures/../escape.png"] = b"unsafe"
                if reason == "conflict":
                    native[path] = b"unreviewed"
                package, jar = self.fixture(folder, "recruits", release, native)
                if reason == "pin":
                    with ZipFile(jar, "a") as z:
                        z.writestr("extra", b"modified")
                if reason == "duplicate":
                    with self.assertWarns(UserWarning), ZipFile(jar, "a") as z:
                        z.writestr(path, b"alias")
                    packer.OWNED_RELEASES["recruits"] = ("recruits", packer.visual_sha(jar))
                before = package.read_bytes()
                with self.assertRaises(ValueError):
                    fill(package, [jar, jar] if reason == "second" else [jar])
                self.assertEqual(package.read_bytes(), before)


class VisualStageTest(unittest.TestCase):
    def fixture(self, folder):
        import port_art
        from PIL import Image
        from zipfile import ZipInfo

        root = Path(folder).resolve()
        port = root / "mods" / "demo"
        screen = port / "resources" / "assets" / "demo" / "moddedmc" / "screens.json"
        screen.parent.mkdir(parents=True)
        target = "assets/demo/textures/gui/expanded.png"
        screen.write_text(json.dumps({"demo": {"texture": "textures/gui/expanded.png"}}),
                          encoding="utf-8")
        rules = port / "screen-art.json"
        rules.write_text(json.dumps({target: {"size": [2, 2],
                          "layers": [{"source": "textures/gui/base.png", "size": [2, 1],
                                      "at": [0, 0], "rows": 2}]}}), encoding="utf-8")
        git = ["git", "-C", str(root)]
        subprocess.run([*git, "init", "-q"], check=True)
        subprocess.run([*git, "add", "mods/demo"], check=True)
        subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                        "commit", "-qm", "tracked stage inputs"], check=True)
        revision = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
        native, source = root / "base.mmc", root / "owner.jar"
        static = "assets/demo/models/block/press.json"
        image = "assets/demo/textures/block/press.png"
        layer = "assets/demo/textures/gui/base.png"
        def png(size):
            out = io.BytesIO()
            Image.new("RGBA", size, (40, 80, 120, 255)).save(out, "PNG")
            return out.getvalue()
        with ZipFile(native, "w") as archive:
            archive.comment = b"carried package"
            binary = ZipInfo("linux-x86_64.so", (2020, 2, 3, 4, 5, 6))
            binary.comment = b"native entry"
            binary.external_attr = 0o100640 << 16
            archive.writestr(binary, b"exact fixture native bytes")
            archive.writestr("mod.json", b'{"id":"demo"}')
            archive.writestr(screen.relative_to(port / "resources").as_posix(), screen.read_bytes())
        with ZipFile(source, "w") as archive:
            archive.writestr(static, '{"textures":{"all":"demo:block/press"}}')
            archive.writestr(image, png((2, 2)))
            archive.writestr(layer, png((2, 1)))
        models = ["demo:block/press"]
        report, files = port_art.stage(port, [source], models, screens=True, packaged=native)
        self.assertEqual(set(files), {static, image, target})
        self.assertEqual(report["composed"], 1)
        staged, receipt = root / "stage.zip", root / "receipt.json"
        port_art.write_pack(staged, files)
        report["pack_sha256"] = packer.visual_sha(staged)
        receipt.write_text(json.dumps(report), encoding="utf-8")
        def pin(path):
            return {"path": str(path), "sha256": packer.visual_sha(path)}
        plan = {"package": pin(native), "output": str(root / "copy.mmc"), "stage": pin(staged),
                "receipt": pin(receipt), "sources": [pin(source)], "vanilla": [], "port": str(port),
                "revision": revision, "models": models, "screens": True}
        return plan, files, rules, layer

    def test_reproduced_visual_stage_keeps_original_metadata_and_composed_texture(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, files, _, layer = self.fixture(folder)
            native = Path(plan["package"]["path"])
            original = native.read_bytes()
            with ZipFile(native) as archive:
                baseline = packer.visual_entry_hashes(archive, packer.visual_zip_entries(archive))
                metadata = packer.visual_entry_metadata(packer.visual_zip_entries(archive))
            plan_path = Path(folder).resolve() / "plan.json"
            plan_path.write_text(json.dumps(plan), encoding="utf-8")
            report = packer.run_visual_stage_plan(plan_path, packer.visual_sha(plan_path))
            self.assertEqual(report["stage_sha256"], plan["stage"]["sha256"])
            self.assertEqual(report["producer_receipt_sha256"], plan["receipt"]["sha256"])
            self.assertEqual(report["producer"]["composed"], 1)
            self.assertEqual(set(report["added"]), set(files))
            self.assertEqual(native.read_bytes(), original)
            with ZipFile(plan["output"]) as archive:
                rows = packer.visual_zip_entries(archive)
                self.assertEqual(archive.comment, b"carried package")
                self.assertEqual(packer.visual_entry_metadata({n: rows[n] for n in baseline}), metadata)
                self.assertEqual(packer.visual_entry_hashes(archive, {n: rows[n] for n in baseline}), baseline)
                self.assertNotIn(layer, rows)
                for name, data in files.items():
                    self.assertEqual(archive.read(name), data)
                    source = report["added"][name]
                    if name.endswith("expanded.png"):
                        self.assertEqual(source["kind"], "composed")
                    else:
                        self.assertEqual(source["kind"], "original")
                        self.assertEqual(source["source_sha256"], plan["sources"][0]["sha256"])
            with self.assertRaisesRegex(ValueError, "new canonical"):
                packer.fill_visual_stage(plan)

    def test_stage_cannot_add_unproved_members_or_changed_static_bytes(self):
        import port_art

        with tempfile.TemporaryDirectory() as folder:
            plan, files, _, _ = self.fixture(folder)
            stage, receipt = Path(plan["stage"]["path"]), Path(plan["receipt"]["path"])
            native = Path(plan["package"]["path"])
            original = native.read_bytes()
            report = json.loads(receipt.read_text(encoding="utf-8"))
            model = "assets/demo/models/block/press.json"
            changed_model = files[model].replace(b"demo:block/press", b"demo:block/other")
            self.assertNotEqual(changed_model, files[model])
            self.assertEqual(len(changed_model), len(files[model]))
            outputs = [
                (dict(files, **{"assets/demo/sounds/synthetic.ogg": b"fixture only"}), "member set"),
                (dict(files, **{model: b"{}"}), "invalid selected visual stage member"),
                (dict(files, **{model: changed_model}), "bytes do not reproduce"),
            ]
            for changed, reason in outputs:
                with self.subTest(reason=reason):
                    stage.unlink()
                    port_art.write_pack(stage, changed)
                    report["pack_sha256"] = packer.visual_sha(stage)
                    receipt.write_text(json.dumps(report), encoding="utf-8")
                    plan["stage"]["sha256"] = report["pack_sha256"]
                    plan["receipt"]["sha256"] = packer.visual_sha(receipt)
                    with self.assertRaisesRegex(ValueError, reason):
                        packer.fill_visual_stage(plan)
                    self.assertFalse(Path(plan["output"]).exists())
                    self.assertEqual(native.read_bytes(), original)

    def test_visual_stage_requires_exact_clean_producer_source_and_report(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, _, rules, _ = self.fixture(folder)
            original_rules = rules.read_bytes()
            receipt = Path(plan["receipt"]["path"])
            original_receipt = receipt.read_bytes()
            report = json.loads(original_receipt)
            report["roots"] += 1
            receipt.write_text(json.dumps(report), encoding="utf-8")
            plan["receipt"]["sha256"] = packer.visual_sha(receipt)
            with self.assertRaisesRegex(ValueError, "receipt does not reproduce"):
                packer.fill_visual_stage(plan)
            receipt.write_bytes(original_receipt)
            plan["receipt"]["sha256"] = packer.visual_sha(receipt)
            rules.write_bytes(original_rules + b"\n")
            with self.assertRaisesRegex(ValueError, "exact clean tracked"):
                packer.fill_visual_stage(plan)
            rules.write_bytes(original_rules)
            ambient = rules.parent / "resources" / "assets" / "demo" / "models" / "ambient.json"
            ambient.parent.mkdir()
            ambient.write_text("{}", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "exact clean tracked"):
                packer.fill_visual_stage(plan)
            self.assertFalse(Path(plan["output"]).exists())

    def test_visual_stage_refuses_clean_tracked_nonregular_discovery(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, _, rules, _ = self.fixture(folder)
            root = Path(folder).resolve()
            link = rules.parent / "resources" / "assets" / "demo" / "moddedmc" / "other.json"
            git = ["git", "-C", str(root)]
            relative = link.relative_to(root).as_posix()
            try:
                link.symlink_to("screens.json")
            except OSError:
                # Git's own non-symlink checkout representation (e.g. Windows
                # without symlink capability) still has a tracked 120000 mode.
                subprocess.run([*git, "config", "core.symlinks", "false"], check=True)
                link.write_bytes(b"screens.json")
                blob = subprocess.check_output([*git, "hash-object", "-w", relative], text=True).strip()
                subprocess.run([*git, "update-index", "--add", "--cacheinfo",
                                f"120000,{blob},{relative}"], check=True)
            else:
                subprocess.run([*git, "add", relative], check=True)
            subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                            "commit", "-qm", "tracked visual discovery link"], check=True)
            plan["revision"] = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
            self.assertEqual(subprocess.check_output([*git, "status", "--porcelain", "--", "mods/demo"]), b"")
            self.assertTrue(subprocess.check_output([*git, "ls-tree", "HEAD", relative]).startswith(b"120000 blob "))
            with self.assertRaisesRegex(ValueError, "nonregular tracked"):
                packer.fill_visual_stage(plan)
            self.assertFalse(Path(plan["output"]).exists())


if __name__ == "__main__":
    unittest.main()
