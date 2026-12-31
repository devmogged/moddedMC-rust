"""Exercise adoption and release changes in real handwritten fixture ports."""

import base64
import hashlib
import io
import json
import os
import re
import struct
import subprocess
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_batch
import port_blocks
import port_classfile
import port_factories
import port_factory_components
import port_factory_receivers
import port_item_profiles
import port_items
import port_item_maps
import port_modules
import port_native
import port_recipes
import port_spawns
from port_jar import Release, reuse_release_metadata
from port_test_fixture import JavaFixture, require_jdk


class JdkFixtureVersionProof(unittest.TestCase):
    def test_actual_container_warnings_do_not_hide_javac_version(self):
        warnings = (
            "[0.001s][warning][os,container] Cgroup memory controller path at '/sys/fs/cgroup' "
            "seems to have moved to '/../../jupyter-children', detected limits won't be accurate\n"
            "[0.001s][warning][os,container] Cgroup cpu controller path at '/sys/fs/cgroup' "
            "seems to have moved to '/../../jupyter-children', detected limits won't be accurate\n"
        )
        self.addCleanup(require_jdk.cache_clear)
        cases = (
            (warnings + "javac 25.0.5\n", None),
            ("javac 25\n" + warnings, None),
            ("javac 25-ea+8\n", None),
            ("javac 26.0.1+2-LTS\n", None),
            ("javac 24.0.2\n", unittest.SkipTest),
            ("javac 1.8.0_412\n", unittest.SkipTest),
            (warnings, ValueError),
            ("javac Cgroup\n", ValueError),
            ("javac 25garbage\n", ValueError),
            ("javac 25\njavac 24\n", ValueError),
            ("javac 25\njavac\n", ValueError),
        )
        for output, error in cases:
            with self.subTest(output=output):
                require_jdk.cache_clear()
                with patch("port_test_fixture.shutil.which", return_value="/jdk/bin/javac"), \
                     patch("port_test_fixture.subprocess.check_output", return_value=output) as probe:
                    if error is None:
                        require_jdk()
                        require_jdk()
                    elif error is unittest.SkipTest:
                        with self.assertRaisesRegex(error, "requires JDK 25"):
                            require_jdk()
                    else:
                        with self.assertRaisesRegex(error, "exactly one valid javac version"):
                            require_jdk()
                    probe.assert_called_once_with(["javac", "-version"], text=True, stderr=subprocess.STDOUT)

        for missing in ("javac", "java"):
            with self.subTest(missing=missing):
                require_jdk.cache_clear()
                with patch("port_test_fixture.shutil.which",
                           side_effect=lambda name: None if name == missing else name), \
                     patch("port_test_fixture.subprocess.check_output") as probe:
                    with self.assertRaisesRegex(unittest.SkipTest, "JDK 25 not installed"):
                        require_jdk()
                    probe.assert_not_called()

        require_jdk.cache_clear()
        with patch("port_test_fixture.shutil.which", return_value="/jdk/bin/javac"), \
             patch("port_test_fixture.subprocess.check_output",
                   side_effect=subprocess.CalledProcessError(1, ["javac", "-version"])):
            with self.assertRaises(subprocess.CalledProcessError):
                require_jdk()


class MethodDescriptorProof(unittest.TestCase):
    def test_field_identity_and_local_slot_widths_have_one_parser(self):
        descriptor = "(J[D[[ILtrial/Owner;DLtrial/Tag;)V"
        expected = ["J", "[D", "[[I", "Ltrial/Owner;", "D", "Ltrial/Tag;"]
        self.assertEqual(port_classfile.method_descriptor(descriptor), (expected, "V"))
        self.assertEqual(port_item_profiles.java_parameters(descriptor), expected)
        self.assertEqual(port_item_profiles.parameter_slots(expected, 1), [1, 3, 4, 5, 6, 8])
        for bad in ("", "(V)V", "(I)", "(I)Vextra", "(L;)V", "(Ltrial//Owner;)V",
                    "([V)V", "(" + "[" * 256 + "I)V", "(" + "J" * 128 + ")V"):
            with self.subTest(bad=bad):
                self.assertIsNone(port_classfile.method_descriptor(bad))
                self.assertIsNone(port_item_profiles.java_parameters(bad))

    def test_direct_factory_counts_values_and_rejects_partial_signatures(self):
        factory = ("trial/Registry", "newItem", "([J)Ljava/lang/Object;")
        owner = "trial/Item"
        body = [("STATIC",), ("NEW", owner), ("DUP",), ("LOAD", "0"),
                ("INVOKESPECIAL", owner, "<init>", "([J)V"), ("ARETURN",)]
        self.assertEqual(port_items.direct_factory_type({factory: body}, factory), owner)
        for changed in ("([J)Vextra", "([JV)V", "([J)", "([J)I"):
            with self.subTest(changed=changed):
                self.assertIsNone(port_items.direct_factory_type(
                    {factory: [*body[:-2], ("INVOKESPECIAL", owner, "<init>", changed), body[-1]]}, factory))
        for malformed in ("(I)L;", "(I)Ltrial//Offer;", "(I)Ltrial/Offer;;", "([I)Ltrial/Offer;"):
            # The repeatable merchant operand reader supports only its reviewed
            # literal factory expressions, not arbitrary array arguments.
            call = [("INT", "1"), ("INVOKESTATIC", "trial/Offers", "offer", malformed)]
            with self.subTest(malformed=malformed), self.assertRaises(ValueError):
                port_classfile.factory_inputs(call, len(call))



class ReleaseMetadataReuse(unittest.TestCase):
    def test_content_digest_isolates_options_mutation_and_visitor_reads(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "source.jar"
            recipe = "data/trial/recipe/input.json"
            class_path = "trial/Owner.class"
            asset = "assets/trial/models/item/input.json"
            inputs = {class_path: b"class witness", asset: b"{}", "metadata.txt": b"not visited"}

            def write(result):
                value = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stone"],
                         "result": {"id": result, "count": 1}}
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr(recipe, json.dumps(value))
                    for name, raw in inputs.items():
                        archive.writestr(name, raw)

            reads, original_read = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original_read(archive, name, *args, **kwargs)

            write("minecraft:stone")
            with patch.object(zipfile.ZipFile, "read", counted):
                with reuse_release_metadata():
                    first = Release(jar, normalize=False)
                    size = len(reads)
                    self.assertIn(recipe, reads)
                    key, = first.data
                    original_digest = first.sha256
                    first.data[key][0]["result"]["id"] = "minecraft:gold_ingot"
                    first.hashes.clear()
                    first.issues["invented"] = "mutated"
                    second = Release(jar, normalize=False)
                    self.assertEqual(len(reads), size)
                    self.assertEqual(second.sha256, original_digest)
                    self.assertEqual(second.data[key][0]["result"]["id"], "minecraft:stone")
                    self.assertTrue(second.hashes)
                    self.assertNotIn("invented", second.issues)
                    visited = []
                    actual = Release(jar, lambda kind, name, raw: visited.append((kind, name, raw)),
                                     normalize=False)
                    self.assertEqual(actual.hashes, second.hashes)
                    self.assertEqual(visited, [("class", class_path, inputs[class_path]),
                                               ("assets", asset, inputs[asset])])
                    self.assertEqual(reads[size:], [class_path, asset])
                    for options in (dict(normalize=True), dict(normalize=False, basin_bucket=81),
                                    dict(normalize=False, inventory_progression=True)):
                        at = len(reads)
                        Release(jar, **options)
                        # Different normalization owns independently decoded
                        # metadata, not another full archive inflation.
                        self.assertEqual(len(reads), at)
                    size = len(reads)
                    write("minecraft:gold_ingot")
                    changed = Release(jar, normalize=False)
                    self.assertNotEqual(changed.sha256, original_digest)
                    self.assertEqual(changed.data[key][0]["result"]["id"], "minecraft:gold_ingot")
                    self.assertGreater(len(reads), size)
                size = len(reads)
                # End of the production batch frees the shared metadata.
                Release(jar, normalize=False)
                self.assertGreater(len(reads), size)


    def test_normalization_tiers_replay_actual_ordered_rows_without_another_archive_scan(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "mixed-release.jar"
            legacy = {"type": "crafting_shapeless", "ingredients": ["chain"], "result": {"item": "grass"}}
            current = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:iron_ingot"],
                       "result": {"id": "minecraft:gold_ingot"}}
            rows = [
                ("fabric.mod.json", '{"id":"trial"}'),
                ("data/trial/recipes/mixed.json", json.dumps(legacy)),
                ("assets/trial/textures/block/opaque.bin", b"opaque release asset"),
                ("data/trial/recipe/mixed.json", json.dumps(current)),
                ("data/trial/recipe/broken.json", '{"result":'),
                ("trial/Owner.class", b"class witness"),
                ("data/trial/recipes/broken.json", json.dumps(current)),
                ("data/trial/tags/items/legacy.json", '{"values":["minecraft:chain"]}'),
                ("data/trial/recipe/simple.json", json.dumps(legacy)),
                ("data/trial/recipe/opaque.json",
                 json.dumps(dict(current, **{"other:load_conditions": []}))),
                ("data/trial/worldgen/biome/broken.json", '{"broken":'),
            ]
            with zipfile.ZipFile(jar, "w") as archive:
                for name, raw in rows:
                    archive.writestr(name, raw)
            options = [dict(normalize=False), dict(normalize=True),
                       dict(normalize=True, basin_bucket=81),
                       dict(normalize=True, inventory_progression=True),
                       dict(normalize=False, basin_bucket=1000)]

            def image(release):
                return (release.sha256, release.inline_bucket, list(release.hashes.items()),
                        list(release.data.items()), list(release.issues.items()), list(release.converted.items()))

            cold = [image(Release(jar, **option)) for option in options]
            raw, normalized = cold[:2]
            self.assertNotEqual(raw[3], normalized[3])
            self.assertNotEqual(raw[5], normalized[5])
            self.assertIn(("trial/recipe/mixed.json", "conflicting plural and singular resources"), normalized[4])
            self.assertEqual(cold[2][1], 81)
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, member, *args, **kwargs):
                reads.append(member.filename if isinstance(member, zipfile.ZipInfo) else member)
                return original(archive, member, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata():
                # The real plan starts normalized, then registration discovery
                # requests the exact unnormalized release, not a previous view.
                self.assertEqual(image(Release(jar, **options[1])), normalized)
                self.assertEqual(reads, [name for name, _ in rows])
                reads.clear()
                for option, expected in zip(options, cold, strict=True):
                    actual = Release(jar, **option)
                    self.assertEqual(image(actual), expected)
                    # A returned mutable normalized view cannot contaminate raw rows.
                    actual.data["trial/recipe/simple.json"][0]["ingredients"].clear()
                    actual.hashes.clear()
                self.assertEqual(reads, [])
                self.assertEqual(image(Release(jar, **options[1])), normalized)
                self.assertEqual(reads, [])
                # A warm explicit visitor still gets independently checked bytes,
                # including opaque asset bytes in its unfiltered view.
                visits = []
                actual = Release(jar, lambda kind, name, raw: visits.append((kind, name, raw)),
                                 normalize=False, basin_bucket=144)
                self.assertEqual(actual.inline_bucket, 144)
                self.assertEqual(visits, [("assets", rows[2][0], rows[2][1]),
                                          ("class", rows[5][0], rows[5][1])])
                self.assertEqual(reads, [rows[2][0], rows[5][0]])

    def test_raw_receipts_reuse_exact_semantic_digests_without_revalidating_original_json(self):
        import port_jar

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "receipts.jar"
            rows = {
                "data/trial/recipes/input.json": b'{"type":"crafting_shapeless","ingredients":["chain"],"result":{"item":"grass"}}',
                "data/trial/recipe/input.json": b'{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:stone"],"result":{"id":"minecraft:gold_ingot"}}',
                "data/trial/recipe/broken.json": b'{"type":"a","type":"b"}',
                "data/trial/worldgen/biome/broken.json": b'{"bad":',
                "data/trial/data_maps/item/priority.json": b'{"values":{"trial:z":{"amount":2},"trial:a":{"amount":1}}}',
                "data/trial/tags/items/bom.json": b'\xef\xbb\xbf{"values":["minecraft:chain"]}',
            }
            with zipfile.ZipFile(jar, "w") as archive:
                for path, raw in rows.items():
                    archive.writestr(path, raw)
            options = [dict(normalize=False), dict(normalize=True),
                       dict(normalize=True, basin_bucket=81),
                       dict(normalize=True, inventory_progression=True),
                       dict(normalize=False, basin_bucket=1000)]

            def image(release):
                return (list(release.data.items()), list(release.hashes.items()),
                        list(release.issues.items()), list(release.converted.items()))

            expected = [image(Release(jar, **option)) for option in options]
            data_map = "trial/data_maps/item/priority.json"
            with patch.object(port_jar, "decode", wraps=port_jar.decode) as validation, reuse_release_metadata():
                actual = Release(jar, **options[0])
                self.assertEqual(image(actual), expected[0])
                self.assertEqual(validation.call_count, len(rows))
                actual.data[data_map][0]["values"].clear()
                for option, target in zip(options[1:], expected[1:], strict=True):
                    fresh = Release(jar, **option)
                    self.assertEqual(image(fresh), target)
                    self.assertEqual(list(fresh.data[data_map][0]["values"]), ["trial:z", "trial:a"])
                    fresh.data[data_map][0]["values"].clear()
                # A changed normalized output may need its own verification,
                # but no original input is canonically hashed more than once.
                originals = set(rows.values())
                self.assertCountEqual([call.args[0] for call in validation.call_args_list
                                       if call.args[0] in originals], list(originals))

    def test_raw_receipt_replay_can_fall_back_to_cold_validation(self):
        import port_jar

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "limit.jar"
            member = "data/trial/recipe/input.json"
            raw = b'{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:stone"],"result":{"id":"minecraft:stone"}}'
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(member, raw)
            expected = Release(jar, normalize=True)
            real_loads = json.loads
            failed = False

            def changed_limit(*args, **kwargs):
                nonlocal failed
                if not failed:
                    failed = True
                    raise RecursionError("different interpreter limit")
                return real_loads(*args, **kwargs)

            with reuse_release_metadata():
                Release(jar, normalize=False)
                with patch.object(json, "loads", side_effect=changed_limit):
                    actual = Release(jar, normalize=True)
                self.assertTrue(failed)
                self.assertEqual((actual.hashes, actual.data, actual.issues, actual.converted),
                                 (expected.hashes, expected.data, expected.issues, expected.converted))

    def test_three_release_plan_keeps_raw_evidence_after_multiple_normalized_variants(self):
        with tempfile.TemporaryDirectory() as tmp:
            jars = [Path(tmp) / (name + ".jar") for name in ("alexscaves", "create", "refinedstorage")]
            for jar in jars:
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("data/trial/recipe/item.json", json.dumps(
                        {"type": "minecraft:crafting_shapeless", "ingredients": [],
                         "result": {"id": "minecraft:stone"}, "group": jar.stem}))
                    archive.writestr("assets/trial/textures/block/opaque.bin", b"unrelated asset")
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, member, *args, **kwargs):
                reads.append(archive.filename if archive.filename else member.filename)
                return original(archive, member, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata():
                for jar in jars:
                    Release(jar)
                self.assertEqual(len(reads), 6)
                for jar in jars:
                    Release(jar, normalize=False)
                    Release(jar, normalize=True, basin_bucket=81)
                # Nine distinct normalized option views exceed the small
                # variant cap. The three validated raw archives remain warm.
                self.assertEqual(len(reads), 6)
                for jar in jars:
                    self.assertEqual(Release(jar).data["trial/recipe/item.json"][0]["group"], jar.stem)
                self.assertEqual(len(reads), 6)

    def test_pack_wide_raw_cache_spans_nine_distinct_sources_and_three_real_option_passes(self):
        import port_jar

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jars = [root / f"pack-{i}.jar" for i in range(9)]
            member = "data/trial/recipe/input.json"
            for i, jar in enumerate(jars):
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr(member, json.dumps({"type": "minecraft:crafting_shapeless",
                        "ingredients": ["minecraft:stone"], "result": {"id": "minecraft:stone"}, "group": str(i)}))
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, entry, *args, **kwargs):
                if (entry.filename if isinstance(entry, zipfile.ZipInfo) else entry) == member:
                    reads.append(str(archive.filename))
                return original(archive, entry, *args, **kwargs)

            options = (dict(normalize=True), dict(normalize=False),
                       dict(normalize=True, basin_bucket=81, inventory_progression=True))
            with patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata():
                for option in options:
                    for i, jar in enumerate(jars):
                        release = Release(jar, **option)
                        self.assertEqual(release.data["trial/recipe/input.json"][0]["group"], str(i))
                self.assertCountEqual(reads, list(map(str, jars)))
                cache = port_jar._RELEASE_REUSE.get()
                self.assertEqual(sum(len(key) == 1 for key in cache), len(jars))
                self.assertLessEqual(sum(len(key) != 1 for key in cache), port_jar.MAX_VARIANT_REUSE_ENTRIES)
                self.assertLessEqual(sum(entry[0] for entry in cache.values()), port_jar.MAX_REUSE_ESTIMATE)
            reads.clear()
            with (patch.object(port_jar, "MAX_RAW_REUSE_ENTRIES", 3),
                  patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata()):
                for jar in jars[:4]:
                    Release(jar, normalize=False)
                    cache = port_jar._RELEASE_REUSE.get()
                    self.assertLessEqual(sum(len(key) == 1 for key in cache), 3)
                # The evicted archive still revalidates from its actual source.
                Release(jars[0], normalize=True)
                self.assertEqual(reads.count(str(jars[0])), 2)

    def test_raw_tier_is_bounded_and_preferred_to_large_normalized_clones(self):
        import port_jar
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "bounded.jar"
            raw = json.dumps({"type": "crafting_shapeless", "ingredients": ["chain"] * 30,
                              "result": {"item": "stone"}})
            member = "data/trial/recipe/item.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(member, raw)
            # Raw data plus one hash fits. Even a single decoded variant is
            # larger than this budget, irrespective of normalization output.
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, entry, *args, **kwargs):
                reads.append(entry.filename)
                return original(archive, entry, *args, **kwargs)

            with (patch.object(port_jar, "MAX_REUSE_ESTIMATE", 1800),
                  patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata()):
                Release(jar)
                Release(jar, normalize=False)
                Release(jar, basin_bucket=81)
                Release(jar)
                self.assertEqual(reads, [member])
                cache = port_jar._RELEASE_REUSE.get()
                self.assertEqual(len(cache), 1)
                self.assertLessEqual(sum(entry[0] for entry in cache.values()), 1800)
            reads.clear()
            # A raw member too large to fit is never retained, and neither
            # valid Release call fails merely because caching is unavailable.
            with (patch.object(port_jar, "MAX_REUSE_ESTIMATE", 200),
                  patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata()):
                Release(jar)
                Release(jar, normalize=False)
                self.assertEqual(reads, [member, member])
                self.assertFalse(port_jar._RELEASE_REUSE.get())

    def test_mixin_named_registration_assets_survive_warm_release(self):
        import port_jar
        from port_items import Registrations

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "mixin-names.jar"
            model = "assets/trial/models/item/mixin_widget.json"
            lang = "assets/mixinmod/lang/en_us.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(model, "{}")
                archive.writestr(lang, '{"item.mixinmod.widget":"Widget"}')
            self.assertEqual(port_jar.category(model), "mixin")
            self.assertEqual(port_jar.category(lang), "mixin")
            cold = Registrations()
            Release(jar, cold, normalize=False)
            self.assertIn("trial:mixin_widget", cold.models)
            self.assertIn("mixinmod", cold.labels)
            with reuse_release_metadata():
                Release(jar, normalize=False)
                warm = Registrations()
                Release(jar, warm, normalize=False)
            self.assertEqual(warm.models, cold.models)
            self.assertEqual(warm.labels, cold.labels)
            self.assertEqual(warm.lang_bytes, cold.lang_bytes)

    def test_reviewed_registration_visitors_skip_irrelevant_asset_reinflation(self):
        from port_items import Registrations

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "registration-assets.jar"
            clazz = "trial/Owner.class"
            lang = "assets/trial/lang/en_us.json"
            item = "assets/trial/models/item/input.json"
            state = "assets/trial/blockstates/input.json"
            block = "assets/trial/models/block/input.json"
            opaque = "assets/trial/textures/block/opaque.bin"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(clazz, b"class registration witness")
                archive.writestr(lang, b'{"item.trial.input":"Input"}')
                archive.writestr(item, b"{}")
                archive.writestr(state, b'{"variants":{"":{"model":"trial:block/input"}}}')
                archive.writestr(block, b"{}")
                archive.writestr(opaque, b"opaque archive asset")

            class AdditionalVisitor(Registrations):
                def __init__(self):
                    super().__init__()
                    self.seen = []

                def __call__(self, kind, name, raw):
                    super().__call__(kind, name, raw)
                    self.seen.append(name)

            wanted = Registrations()
            first = Release(jar, wanted, normalize=False)
            cold_blocks = port_blocks.BlockRegistrations()
            Release(jar, cold_blocks, normalize=False)
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata():
                Release(jar, normalize=False)
                reads.clear()
                warm = Registrations()
                actual = Release(jar, warm, normalize=False)
                self.assertEqual(reads, [clazz, lang, item])
                self.assertEqual((warm.labels, warm.models, warm.classes),
                                 (wanted.labels, wanted.models, wanted.classes))
                self.assertEqual(actual.hashes, first.hashes)
                reads.clear()
                warm_blocks = port_blocks.BlockRegistrations()
                actual = Release(jar, warm_blocks, normalize=False)
                self.assertEqual(reads, [clazz, lang, item, state, block])
                self.assertEqual((warm_blocks.states, warm_blocks.block_models, warm_blocks.models),
                                 (cold_blocks.states, cold_blocks.block_models, cold_blocks.models))
                self.assertEqual(actual.hashes, first.hashes)
                reads.clear()
                child = AdditionalVisitor()
                Release(jar, child, normalize=False)
                self.assertEqual(reads, [clazz, lang, item, state, block, opaque])
                self.assertEqual(reads, child.seen)


    def test_production_plan_shares_verified_archive_across_native_and_generated_phases(self):
        import port_plan

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar = root / "plan.jar"
            manifest = root / "releases.json"
            recipe = "data/trial/recipe/item.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(recipe, '{"type":"minecraft:crafting_shapeless","ingredients":[],"result":{"id":"minecraft:stone"}}')
            manifest.write_text(json.dumps([dict(port="mods/trial", jar=str(jar))]), encoding="utf-8")
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            def phase(*args, **kwargs):
                Release(jar, normalize=False)
                return {"drift": []}

            with (
                patch.object(zipfile.ZipFile, "read", counted),
                patch.object(port_batch, "scan", side_effect=phase),
                patch.object(port_batch, "native_report", side_effect=phase),
                patch.object(port_plan, "build", side_effect=phase),
                redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(port_batch.main([str(manifest), "--plan", "--json"]), 0)
                self.assertEqual(reads, [recipe])
                Release(jar, normalize=False)
                self.assertEqual(reads, [recipe, recipe])  # no cache outside this actual plan

    def test_production_refresh_shares_goal_and_module_metadata(self):
        import port_goals

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar = root / "refresh.jar"
            member = "assets/trial/models/item/input.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(member, "{}")
            (root / port_modules.LOCK).write_text(json.dumps(dict(
                format=1, package="trial", mods=["trial"], sha256="a" * 64,
                modules={"goal": {"path": port_modules.OUTPUTS["goal"]}})))
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            entry = dict(port=str(root), jar=str(jar))
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()

            def prepare(port, current, previous, *_):
                self.assertEqual(port, root)
                self.assertIsNone(previous)
                self.assertEqual(set(current), {"port", "jar", "sha256", "classes",
                                                "controllers", "entities", "breeding"})
                self.assertEqual({key: current[key] for key in entry}, entry)
                self.assertEqual(current["sha256"], digest)
                self.assertEqual(Release(jar, normalize=False).sha256, digest)
                return {}, {}, {"modules": {"settings": {}}}

            with (
                patch.object(zipfile.ZipFile, "read", counted),
                patch.object(port_goals, "module_rows", wraps=port_goals.module_rows) as behavior,
                patch.object(port_modules, "prepare", side_effect=prepare),
            ):
                self.assertEqual(len(port_modules.refresh([entry])), 1)
                behavior.assert_called_once_with([(entry, {"goal"})])
                self.assertEqual(reads, [member])
                Release(jar, normalize=False)
                self.assertEqual(reads, [member, member])



class ResourceDomainProof(unittest.TestCase):
    def test_one_key_inventory_keeps_canonical_domains_order_and_current_values(self):
        from copy import deepcopy
        from port_jar import ResourceRows, resource_items, resource_keys

        class Counted(ResourceRows):
            scans = 0

            def __iter__(self):
                self.scans += 1
                return super().__iter__()

        keys = ["zeta/recipe/z.json", "trial/worldgen/recipe/fake.json",
                "trial/tags/block/mineable/pickaxe.json", "trial/recipe/nested/x.json",
                "trial/recipe/a.json", "trial/tags/item/a.json",
                "curios/tags/item/hand.json", "trial/advancement/page.json"]
        data = Counted({key: ({"at": i}, b"{}") for i, key in enumerate(keys)})
        expected = [keys[0], keys[3], keys[4]]
        self.assertEqual(list(resource_keys(data, "recipe")), expected)
        self.assertEqual(list(resource_keys(data, "recipe", namespace="trial", ordered=True)), sorted(expected[1:]))
        self.assertEqual(list(resource_keys(data, "advancement")), [keys[-1]])
        self.assertEqual(list(resource_keys(data, "tags", section="item")), [keys[5], keys[6]])
        self.assertEqual(list(resource_keys(data, "tags", namespace="trial", section="block")), [keys[2]])
        self.assertEqual(list(resource_keys(data, "tags", namespace="curios", section="block")), [])
        self.assertEqual(data.scans, 1)
        # Replacing or editing a value needs no key rescan, but callers see
        # the actual current JSON, never a cached semantic classification.
        data[keys[3]] = ({"at": 20}, b"{}")
        data[keys[4]][0]["at"] = 30
        self.assertEqual([row[0]["at"] for _, row in resource_items(data, "recipe")], [0, 20, 30])
        self.assertEqual(data.scans, 1)
        sibling = deepcopy(data)
        sibling[keys[3]][0]["at"] = 999
        sibling.pop(keys[0])
        self.assertEqual(list(resource_keys(sibling, "recipe")), expected[1:])
        self.assertEqual(list(resource_keys(data, "recipe")), expected)
        self.assertEqual(data[keys[3]][0]["at"], 20)
        replacement = "trial/recipe/replacement.json"
        for change, want in (
                (lambda: data.setdefault(replacement, (None, b"null")), expected + [replacement]),
                (lambda: data.pop(keys[0]), expected[1:] + [replacement]),
                (lambda: data.update({keys[0]: ({}, b"{}")}), expected[1:] + [replacement, keys[0]]),
                (lambda: data.__ior__({"trial/recipe/new.json": ({}, b"{}")}), expected[1:] + [replacement, keys[0], "trial/recipe/new.json"]),
                (lambda: data.popitem(), expected[1:] + [replacement, keys[0]]),
                (lambda: data.__delitem__(keys[3]), [keys[4], replacement, keys[0]]),
                (lambda: data.clear(), [])):
            at = data.scans
            change()
            self.assertEqual(list(resource_keys(data, "recipe")), want)
            self.assertEqual(data.scans, at + 1)

    def test_bounded_domain_fallback_is_exact_and_never_classifies_nested_lookalikes(self):
        import port_jar

        rows = {path: ({}, b"{}") for path in (
            "trial/recipe/x.json", "second/recipe/a.json",
            "trial/tags/item/x.json", "trial/tags/block/x.json",
            "trial/advancement/tags/item/fake.json", "trial/worldgen/recipe/fake.json")}
        queries = [
            ("recipe", {}), ("recipe", {"namespace": "trial", "ordered": True}),
            ("tags", {"section": "item"}), ("tags", {"namespace": "trial", "section": "block"}),
            ("advancement", {}), ("curios", {}),
            ("worldgen", {"section": "recipe"}),
        ]
        for limit, value in (("MAX_RESOURCE_INDEX_GROUPS", 1), ("MAX_RESOURCE_INDEX_BYTES", 1)):
            with self.subTest(limit=limit), patch.object(port_jar, limit, value):
                data = port_jar.ResourceRows(rows)
                for kind, options in queries:
                    self.assertEqual(list(port_jar.resource_items(data, kind, **options)),
                                     list(port_jar.resource_items(rows, kind, **options)))
                self.assertIs(data._domains, False)
                data["trial/recipe/last.json"] = ({}, b"{}")
                self.assertEqual(list(port_jar.resource_keys(data, "recipe")),
                                 ["trial/recipe/x.json", "second/recipe/a.json", "trial/recipe/last.json"])
        # A bounded index miss is not remembered after a genuine key mutation.
        data.pop("trial/recipe/last.json")
        self.assertEqual(list(port_jar.resource_keys(data, "recipe")),
                         ["trial/recipe/x.json", "second/recipe/a.json"])
        self.assertIsInstance(data._domains, dict)

    def test_real_release_alias_and_normalization_cache_keep_independent_key_views(self):
        from port_jar import resource_keys

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "domains.jar"
            recipe = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stone"],
                      "result": {"id": "minecraft:stone"}}
            rows = [("data/demo/recipes/z.json", recipe),
                    ("data/demo/worldgen/recipe/lookalike.json", recipe),
                    ("data/demo/tags/items/a.json", {"values": ["minecraft:stone"]}),
                    ("data/demo/recipe/a.json", recipe),
                    ("data/demo/recipe/z.json", dict(recipe, result={"id": "minecraft:gold_ingot"}))]
            with zipfile.ZipFile(jar, "w") as archive:
                for name, value in rows:
                    archive.writestr(name, json.dumps(value))
            key = "demo/recipe/z.json"
            expected = [key, "demo/recipe/a.json"]
            with reuse_release_metadata():
                first = Release(jar, normalize=False)
                self.assertEqual(list(resource_keys(first.data, "recipe")), expected)
                self.assertEqual(first.issues[key], "conflicting plural and singular resources")
                self.assertEqual(first.data[key][0]["result"]["id"], "minecraft:gold_ingot")
                first.data[key][0]["result"]["id"] = "minecraft:diamond"
                first.data.pop("demo/recipe/a.json")
                first.data["demo/recipe/new.json"] = ({}, b"{}")
                self.assertEqual(list(resource_keys(first.data, "recipe")), [key, "demo/recipe/new.json"])
                for normalize in (False, True):
                    actual = Release(jar, normalize=normalize)
                    self.assertEqual(list(resource_keys(actual.data, "recipe")), expected)
                    self.assertEqual(list(resource_keys(actual.data, "tags", section="item")), ["demo/tags/item/a.json"])
                    self.assertEqual(actual.issues[key], "conflicting plural and singular resources")
                    self.assertEqual(actual.data[key][0]["result"]["id"], "minecraft:gold_ingot")

    def test_actual_three_machine_codecs_share_one_recipe_selection_and_refuse_first_real_condition(self):
        from types import SimpleNamespace

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "machine-profiles.jar"
            policies = {}
            with zipfile.ZipFile(jar, "w") as archive:
                for name, (loader, family, _, _) in port_recipes.MACHINE_CODECS.items():
                    namespace = family.split(":")[0]
                    policy = dict(rust_module="recipes", book="Book", loader=loader,
                                  return_generation=False, types=[family], codec=name)
                    policies[name] = policy
                    # Keep real source order, not a sorted error or a fake
                    # recipe inside a non-recipe directory.
                    for file in ("z-first", "a-later"):
                        archive.writestr(f"data/{namespace}/recipe/{file}.json", json.dumps({"type": family}))
                    archive.writestr(f"data/{namespace}/worldgen/recipe/misleading.json",
                                     json.dumps({"type": family, "neoforge:conditions": [{"type": "unknown:opaque"}]}))
            release = Release(jar, normalize=False)
            root = dict(policies["create_processing"], profiles={key: policy for key, policy in policies.items()
                                                                 if key != "create_processing"})
            ordinary = SimpleNamespace(data=dict(release.data), issues=release.issues)
            want = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(ordinary, root))
            with patch.object(port_recipes, "resource_items", wraps=port_recipes.resource_items) as selected:
                actual = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, root))
                self.assertEqual(selected.call_count, 1)
            self.assertEqual(actual, want)
            self.assertIn(b"pub(crate) struct RawRecipe", actual)
            for key in ("charging", "energising"):
                self.assertIn(port_recipes.MACHINE_CODECS[key][1].encode(), actual)
            self.assertEqual(actual.count(b"static CACHE: RecipeCache<Book>"), 3)
            # Refuse every actual selected conditional row, even a row whose
            # value is independently flagged as a canonical conflict.
            for path in ("createaddition/recipe/z-first.json", "createaddition/recipe/a-later.json"):
                release.data[path][0]["neoforge:conditions"] = [{"type": "unknown:opaque"}]
            release.issues["createaddition/recipe/z-first.json"] = "conflicting plural and singular resources"
            with self.assertRaisesRegex(ValueError, "createaddition/recipe/z-first.json: unsupported machine recipe condition"):
                port_recipes.machine_recipe_policy(release, root)




class ReleasedScalarComponentsProof(JavaFixture):
    def fixture(self):
        self.compile_fixture({
            "com/mojang/serialization/Codec": """
                import com.mojang.serialization.codecs.PrimitiveCodec;
                public interface Codec<T> {
                    PrimitiveCodec<Integer> INT=null; PrimitiveCodec<Long> LONG=null;
                    PrimitiveCodec<Boolean> BOOL=null;
                }""",
            "com/mojang/serialization/codecs/PrimitiveCodec": """
                public interface PrimitiveCodec<T> extends com.mojang.serialization.Codec<T> {}""",
            "net/minecraft/util/ExtraCodecs": """
                public class ExtraCodecs {
                    public static final com.mojang.serialization.Codec<Integer> NON_NEGATIVE_INT=null;
                }""",
            "net/minecraft/network/codec/StreamCodec": "public interface StreamCodec<B,T> {}",
            "net/minecraft/network/codec/ByteBufCodecs": """
                public class ByteBufCodecs {
                    public static final StreamCodec<Object,Integer> INT=null, VAR_INT=null;
                    public static final StreamCodec<Object,Long> VAR_LONG=null;
                    public static final StreamCodec<Object,Boolean> BOOL=null;
                }""",
            "net/minecraft/core/component/DataComponentType": """
                import com.mojang.serialization.Codec;
                import net.minecraft.network.codec.StreamCodec;
                public interface DataComponentType<T> {
                    static <T> Builder<T> builder() { throw new AssertionError(); }
                    class Builder<T> {
                        public Builder() {}
                        public Builder<T> persistent(Codec<T> codec) { throw new AssertionError(); }
                        public Builder<T> networkSynchronized(StreamCodec<?,T> codec) { throw new AssertionError(); }
                        public DataComponentType<T> build() { throw new AssertionError(); }
                    }
                }""",
            "net/minecraft/resources/Identifier": """
                public class Identifier {
                    public static Identifier fromNamespaceAndPath(String n,String p) { throw new AssertionError(); }
                }""",
            "net/minecraft/resources/ResourceKey": "public class ResourceKey<T> {}",
            "net/minecraft/core/Registry": """
                import net.minecraft.resources.Identifier;
                public interface Registry<T> {
                    static <T,R extends T> R register(Registry<T> registry, Identifier id, R value) {
                        throw new AssertionError();
                    }
                }""",
            "net/minecraft/core/registries/BuiltInRegistries": """
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                public class BuiltInRegistries {
                    public static final Registry<DataComponentType<?>> DATA_COMPONENT_TYPE=null, ITEM=null;
                }""",
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                public class Registries {
                    public static final ResourceKey<Registry<DataComponentType<?>>> DATA_COMPONENT_TYPE=null;
                }""",
            "net/neoforged/bus/api/IEventBus": "public interface IEventBus {}",
            "net/neoforged/neoforge/registries/DeferredHolder": """
                import java.util.function.Supplier;
                public class DeferredHolder<T,I extends T> implements Supplier<I> {
                    public I get() { throw new AssertionError(); }
                }""",
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.resources.ResourceKey;
                import net.neoforged.bus.api.IEventBus;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(Registry<T> target,String namespace) {
                        throw new AssertionError();
                    }
                    public static DataComponents createDataComponents(ResourceKey<Registry<DataComponentType<?>>> key,
                                                                      String namespace) { throw new AssertionError(); }
                    public <I extends T> DeferredHolder<T,I> register(String name,Supplier<? extends I> supplier) {
                        throw new AssertionError();
                    }
                    public void register(IEventBus bus) { throw new AssertionError(); }
                    public static class DataComponents extends DeferredRegister<DataComponentType<?>> {}
                }""",
            "net/fabricmc/api/ModInitializer": "public interface ModInitializer { void onInitialize(); }",
            "trial/Operator": """
                import java.util.function.UnaryOperator;
                import net.neoforged.neoforge.registries.DeferredRegister;
                import net.neoforged.bus.api.IEventBus;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.core.component.DataComponentType.Builder;
                import net.minecraft.util.ExtraCodecs;
                import net.minecraft.network.codec.ByteBufCodecs;
                public class Operator {
                    private static final DeferredRegister.DataComponents COMPONENTS =
                        DeferredRegister.createDataComponents(Registries.DATA_COMPONENT_TYPE, "trial");
                    public static final DataComponentType<Integer> AIR = register(
                        "banktank_air", b -> b.persistent(ExtraCodecs.NON_NEGATIVE_INT)
                                             .networkSynchronized(ByteBufCodecs.VAR_INT));
                    private static <T> DataComponentType<T> register(String name, UnaryOperator<Builder<T>> builder) {
                        DataComponentType<T> type = builder.apply(DataComponentType.builder()).build();
                        COMPONENTS.register(name, () -> type);
                        return type;
                    }
                    public static void register(IEventBus bus) { COMPONENTS.register(bus); }
                }""",
            "trial/Deferred": """
                import java.util.function.Supplier;
                import net.neoforged.neoforge.registries.DeferredRegister;
                import net.neoforged.bus.api.IEventBus;
                import net.minecraft.core.registries.BuiltInRegistries;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.network.codec.ByteBufCodecs;
                import com.mojang.serialization.Codec;
                public class Deferred {
                    private static final DeferredRegister<DataComponentType<?>> COMPONENTS =
                        DeferredRegister.create(BuiltInRegistries.DATA_COMPONENT_TYPE, "trial");
                    public static final Supplier<DataComponentType<Integer>> COLOR = COMPONENTS.register(
                        "sleeping_bag_color", () -> new DataComponentType.Builder<Integer>().persistent(Codec.INT)
                                                                  .networkSynchronized(ByteBufCodecs.INT).build());
                    public static final Supplier<DataComponentType<Boolean>> FLAT = COMPONENTS.register(
                        "flat_top", () -> new DataComponentType.Builder<Boolean>().persistent(Codec.BOOL)
                                                                  .networkSynchronized(ByteBufCodecs.BOOL).build());
                    public static final Supplier<DataComponentType<Integer>> WRONG = COMPONENTS.register(
                        "wrong_wire", () -> new DataComponentType.Builder<Integer>().persistent(Codec.INT)
                                                                  .networkSynchronized(ByteBufCodecs.VAR_INT).build());
                    public static void register(IEventBus bus) { COMPONENTS.register(bus); }
                }""",
            "trial/BadDeferred": """
                import java.util.function.Supplier;
                import net.neoforged.neoforge.registries.DeferredRegister;
                import net.neoforged.bus.api.IEventBus;
                import net.minecraft.core.registries.BuiltInRegistries;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.network.codec.ByteBufCodecs;
                import com.mojang.serialization.Codec;
                public class BadDeferred {
                    private static final DeferredRegister<DataComponentType<?>> COMPONENTS =
                        DeferredRegister.create(BuiltInRegistries.ITEM, "trial");
                    public static final Supplier<DataComponentType<Integer>> COLOR = COMPONENTS.register(
                        "sleeping_bag_color", () -> new DataComponentType.Builder<Integer>().persistent(Codec.INT)
                                                                  .networkSynchronized(ByteBufCodecs.INT).build());
                    public static void register(IEventBus bus) { COMPONENTS.register(bus); }
                }""",
            "trial/Callback": """
                import java.util.function.Supplier;
                import net.minecraft.resources.Identifier;
                public interface Callback<T> {
                    <R extends T> Supplier<R> register(Identifier id,Supplier<R> supplier);
                }""",
            "trial/Direct": """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.resources.Identifier;
                public record Direct<T>(Registry<T> registry) implements Callback<T> {
                    public <R extends T> Supplier<R> register(Identifier id,Supplier<R> value) {
                        final R result=Registry.register(registry,id,value.get());
                        return () -> result;
                    }
                }""",
            "trial/Holder": """
                import java.util.function.Supplier;
                import net.minecraft.core.component.DataComponentType;
                public final class Holder {
                    public static final Holder INSTANCE=new Holder();
                    private Supplier<DataComponentType<Long>> energy;
                    public void setEnergy(Supplier<DataComponentType<Long>> supplier) { this.energy=supplier; }
                }""",
            "trial/Ids": """
                import net.minecraft.resources.Identifier;
                public class Ids {
                    public static Identifier createIdentifier(String path) {
                        return Identifier.fromNamespaceAndPath("trial",path);
                    }
                }""",
            "trial/Initializer": """
                import net.minecraft.core.component.DataComponentType;
                import com.mojang.serialization.Codec;
                import net.minecraft.network.codec.ByteBufCodecs;
                public class Initializer {
                    protected final void registerDataComponents(Callback<DataComponentType<?>> callback) {
                        Holder.INSTANCE.setEnergy(callback.register(Ids.createIdentifier("energy"),
                            () -> DataComponentType.<Long>builder().persistent(Codec.LONG)
                                   .networkSynchronized(ByteBufCodecs.VAR_LONG).build()));
                    }
                }""",
            "trial/Entry": """
                import net.fabricmc.api.ModInitializer;
                import net.minecraft.core.registries.BuiltInRegistries;
                public class Entry extends Initializer implements ModInitializer {
                    public void onInitialize() { registerContent(); }
                    private void registerContent() {
                        registerDataComponents(new Direct<>(BuiltInRegistries.DATA_COMPONENT_TYPE));
                    }
                }""",
            "trial/BadEntry": """
                import net.fabricmc.api.ModInitializer;
                import net.minecraft.core.registries.BuiltInRegistries;
                public class BadEntry extends Initializer implements ModInitializer {
                    public void onInitialize() { registerContent(); }
                    private void registerContent() {
                        registerDataComponents(new Direct<>(BuiltInRegistries.ITEM));
                    }
                }""",
        })

    def source_jar(self, label, entry="trial.Entry", shadow=False, version="1"):
        jar = self.root / (label + ".jar")
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({
                "id": "trial", "version": version, "entrypoints": {"main": [entry]}}))
            # Compiler stubs prove the real erased signatures, but are NOT
            # packaged as owned release API classes.
            for path in sorted((self.root / "trial").glob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())
            if shadow:
                path = "net/minecraft/util/ExtraCodecs.class"
                archive.write(self.root / path, path)
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def policy(self, kind, pin):
        if kind == "wrapped":
            rule = dict(owner="trial/Operator", field="AIR", registry="COMPONENTS",
                        kind="non_negative_int", dialect="builder_operator")
            name = "air"
        elif kind == "deferred":
            rule = dict(owner="trial/Deferred", field="COLOR", registry="COMPONENTS",
                        kind="int", dialect="deferred_supplier")
            name = "color"
        elif kind == "boolean":
            rule = dict(owner="trial/Deferred", field="FLAT", registry="COMPONENTS",
                        kind="bool", dialect="deferred_supplier")
            name = "flat"
        else:
            rule = dict(owner="trial/Initializer", entry="trial/Entry", callback="trial/Callback",
                        direct="trial/Direct", holder="trial/Holder", identifier="trial/Ids",
                        field="energy", setter="setEnergy", kind="long", dialect="direct_callback")
            name = "energy"
        return dict(namespace="trial", sha256=pin, bindings={name: rule})

    def test_three_actual_compiled_registration_dialects_and_native_scalar_width(self):
        self.fixture()
        jar, digest = self.source_jar("scalar")
        for dialect, name, path, kind, width in (
            ("wrapped", "air", "banktank_air", "non_negative_int", "Int"),
            ("deferred", "color", "sleeping_bag_color", "int", "Int"),
            ("boolean", "flat", "flat_top", "bool", "Byte"),
            ("direct", "energy", "energy", "long", "Long"),
        ):
            with self.subTest(dialect=dialect):
                raw, rows = port_factory_components.released_scalar_components_module(jar, self.policy(dialect, digest), digest)
                self.assertEqual(rows[name]["id"], "trial:" + path)
                self.assertEqual(rows[name]["kind"], kind)
                self.assertIn(f'const {name.upper()}: &str = "trial:{path}"'.encode(), raw)
                if kind == "bool":
                    self.assertIn(b"Some(Value::Byte(0)) => Some(Some(false))", raw)
                    self.assertIn(b"Some(Value::Byte(1)) => Some(Some(true))", raw)
                    self.assertIn(b"Value::Byte(if value { 1 } else { 0 })", raw)
                else:
                    self.assertIn(f"Some(Value::{width}(value))".encode(), raw)
                    self.assertIn(f"Value::{width}(value)".encode(), raw)
                self.assertIn(f"fn write_{name}".encode(), raw)

    def test_native_scalar_stack_paths_real_compiled_inputs_and_retained_pair(self):
        from test_port_fast_tooling import PackModTests

        self.fixture()
        PackModTests()._with_isolated_git_fixture(self._exercise_native_scalar_stack_paths)

    def _exercise_native_scalar_stack_paths(self, root):
        def raw(value):
            return json.dumps(value).encode()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        def primary(name, version):
            jar, _ = self.source_jar(name, version=version)
            with zipfile.ZipFile(jar, "a") as archive:
                archive.writestr("assets/trial/blockstates/oak.json", raw({
                    "variants": {"": {"model": "minecraft:block/stone"}}}))
            return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

        git("init", "-q")
        main, pin = primary("stack-primary", "1")
        separate, separate_pin = self.source_jar("stack-separate", version="2")
        originals, entries = [], []
        with patch.object(port_modules, "ROOT", root):
            for dialect, name, profile in (
                ("wrapped", "air", {"write": "existing_only"}),
                ("direct", "energy", {"read": "optional_compounds", "write": "ensure_preserve"}),
                ("deferred", "color", {"write": "ensure_revive"}),
            ):
                before = self.policy(dialect, pin)
                if dialect == "deferred":
                    before.pop("sha256")
                    before["archive"] = {"file": separate.name, "sha256": separate_pin}
                after = dict(before, native_stack_bindings={name: profile})
                baseline, selected = port_factory_components.released_scalar_components_module(main, before, pin)
                current, same = port_factory_components.released_scalar_components_module(main, after, pin)
                self.assertEqual(selected, same)
                self.assertTrue(current.startswith(baseline))
                self.assertEqual(current, port_factory_components.render_locked_native_scalar_stack_bindings(
                    baseline, before, after))
                suffix = current[len(baseline):]
                self.assertIn(f"fn write_stack_{name}(".encode(), suffix)
                self.assertIn(f"let data = stack_custom_data_mut_{name}(stack)?;".encode(), suffix)
                self.assertIn(f"write_{name}(data, value);".encode(), suffix)
                self.assertEqual(b'.entry("components".into())' in suffix, dialect != "wrapped")
                self.assertEqual(b'components.remove("!minecraft:custom_data");' in suffix, dialect == "deferred")
                self.assertEqual(b"return Some(None)" in suffix, dialect == "direct")
                if dialect == "deferred":
                    self.assertLess(suffix.index(b'components.remove("!minecraft:custom_data");'),
                                    suffix.index(b'.entry("minecraft:custom_data".into())'))
                if dialect == "wrapped":
                    self.assertIn(b'stack.get_mut("components")? else', suffix)
                for invalid in (
                    dict(after, native_stack_bindings={}),
                    dict(after, native_stack_bindings={"not_registered": profile}),
                    dict(after, native_stack_bindings={name: {"write": "unknown"}}),
                    dict(after, native_stack_bindings={name: {"write": "ensure_revive",
                                                             "read": "optional_compounds"}}),
                ):
                    with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                        port_factory_components.released_scalar_components_module(main, invalid, pin)
                    with self.assertRaises(ValueError):
                        port_factory_components.render_locked_native_scalar_stack_bindings(baseline, before, invalid)
                # Two distinct actual released registrations are fine until an
                # opted wrapper would duplicate the other's old accessor name.
                other_dialect = "wrapped" if dialect == "deferred" else "deferred"
                other = next(iter(self.policy(other_dialect, pin)["bindings"].values()))
                two = dict(before, bindings={**before["bindings"], f"stack_{name}": other})
                unopted, _ = port_factory_components.released_scalar_components_module(main, two, pin)
                self.assertIn(f"fn write_stack_{name}(".encode(), unopted)
                collision = dict(two, native_stack_bindings={name: profile})
                with self.assertRaisesRegex(ValueError, "accessor name collides"):
                    port_factory_components.released_scalar_components_module(main, collision, pin)
                with self.assertRaisesRegex(ValueError, "accessor name collides"):
                    port_factory_components.render_locked_native_scalar_stack_bindings(unopted, two, collision)
                changed = dict(after, bindings={name: dict(before["bindings"][name], field="OTHER")})
                with self.assertRaises(ValueError):
                    port_factory_components.render_locked_native_scalar_stack_bindings(baseline, before, changed)
                with self.assertRaises(ValueError):
                    port_factory_components.render_locked_native_scalar_stack_bindings(baseline + b"\n", before, after)
                port = root / "mods" / dialect
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="{dialect}"\n', encoding="utf-8")
                rule = port / "scalar_components-rules.json"
                rule.write_bytes(raw(before))
                (port / "models-rules.json").write_bytes(raw({"trial:oak": [""]}))
                entry = {"port": str(port), "jar": str(main)}
                if dialect == "deferred":
                    # First retain the primary receipt, then explicitly adopt the exact
                    # separate gameplay archive, never a substituted primary.
                    port_modules.initial_modules(port, main, ["models"], expected=pin, write=True)
                    port_modules.refresh([entry], adopt=("models",), write=True, explicit=True)
                    port_modules.initial_modules(port, separate, ["scalar_components"],
                                                 expected=separate_pin, write=True)
                    port_modules.refresh([dict(port=str(port), jar=str(separate))],
                                         adopt=("scalar_components",), write=True, explicit=True)
                else:
                    port_modules.initial_modules(port, main, ["scalar_components", "models"], expected=pin, write=True)
                    port_modules.refresh([entry], adopt=("scalar_components", "models"), write=True, explicit=True)
                output, lock = port / port_factory_components.SCALAR_COMPONENT_MODULE, port / port_modules.LOCK
                old_lock = lock.read_bytes()
                self.assertEqual(output.read_bytes(), baseline)
                sibling = port / json.loads(old_lock)["modules"]["models"]["path"]
                originals.append(dict(port=port, rule=rule, after=after, output=output, lock=lock,
                                      old_lock=old_lock, old=baseline, new=current, sibling=sibling,
                                      sibling_raw=sibling.read_bytes(), entry=entry))
                entries.append({"port": str(port)})

            revision = commit("protected prior scalar components")
            git("update-ref", "refs/remotes/origin/main", revision)
            for row in originals:
                row["rule"].write_bytes(raw(row["after"]))
            commit("reviewed native scalar stack paths")
            render = port_modules.render_locked_native_scalar_stack_bindings
            last = originals[-1]
            for path in (last["sibling"], last["rule"], last["output"], last["lock"]):
                old = path.read_bytes()
                path.write_bytes(old + b"\n")
                with self.assertRaises(ValueError):
                    render(entries, revision, write=True)
                path.write_bytes(old)
            last["output"].write_bytes(last["new"])
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                render(entries, revision, write=True)
            last["output"].write_bytes(last["old"])
            for row in originals:
                self.assertEqual(row["output"].read_bytes(), row["old"])
                self.assertEqual(row["lock"].read_bytes(), row["old_lock"])
            manifest = root / "scalar-ports.json"
            manifest.write_bytes(raw(entries))
            argv = ["--render-locked-native-scalar-stack-bindings", str(manifest), "--prior-commit",
                    revision, "--json", "--receipt-patch"]
            receipts = []
            for args, status in ((argv, 1), ([*argv, "--write"], 0), (argv, 0)):
                with redirect_stdout(io.StringIO()) as report:
                    self.assertEqual(port_batch.main(args), status)
                receipts.append(json.loads(report.getvalue()))
            self.assertEqual(receipts[0], receipts[1])
            self.assertFalse(receipts[1]["fresh_archive_verified"])
            self.assertTrue(all(row["changes"] == row["patch_receipt"] == [] for row in receipts[2]["ports"]))
            for row, result in zip(originals, receipts[1]["ports"], strict=True):
                self.assertEqual(result["changes"], [port_factory_components.SCALAR_COMPONENT_MODULE, port_modules.LOCK])
                self.assertEqual(len(result["patch_receipt"]), 2)
                self.assertEqual(result["primary_sha256"], pin)
                self.assertEqual(result.get("retained_scalar_archive"), row["after"].get("archive"))
                self.assertEqual(row["output"].read_bytes(), row["new"])
                self.assertEqual(row["sibling"].read_bytes(), row["sibling_raw"])
                old = json.loads(row["old_lock"])
                new = json.loads(row["lock"].read_bytes())
                self.assertEqual(new, {**old, "modules": {**old["modules"], "scalar_components": {
                    **old["modules"]["scalar_components"], "sha256": hashlib.sha256(row["new"]).hexdigest(),
                    "rules": {"scalar_components-rules.json": hashlib.sha256(row["rule"].read_bytes()).hexdigest()},
                }}})
                self.assertEqual(port_modules.refresh([row["entry"]])[0]["changes"], [])
                with redirect_stdout(io.StringIO()):
                    self.assertEqual(port_factories.main([str(main), "--port", str(row["port"]),
                                                         "--scalar-components", "--write"]), 2)
                self.assertEqual(row["output"].read_bytes(), row["new"])

    def test_actual_wrong_registry_codec_manifest_and_api_shadow_refuse(self):
        self.fixture()
        jar, digest = self.source_jar("scalar-bad")
        for key, value in (("field", "WRONG"), ("owner", "trial/BadDeferred"), ("kind", "long")):
            policy = self.policy("deferred", digest)
            policy["bindings"]["color"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                port_factory_components.released_scalar_components_module(jar, policy, digest)
        for entry, name in (("trial.BadEntry", "wrong-registry"), ("trial.Entry", "wrong-manifest")):
            alternate, pin = self.source_jar(name, entry)
            policy = self.policy("direct", pin)
            policy["bindings"]["energy"]["entry"] = "trial/BadEntry"
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                port_factory_components.released_scalar_components_module(alternate, policy, pin)
        shadow, pin = self.source_jar("shadowed", shadow=True)
        with self.assertRaisesRegex(ValueError, "shadows"):
            port_factory_components.released_scalar_components_module(shadow, self.policy("wrapped", pin), pin)

    def test_initial_writer_and_existing_module_lock_adopt_real_generated_bytes(self):
        self.fixture()
        jar, digest = self.source_jar("adoption")
        port = self.root / "port"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf-8")
        policy = self.policy("deferred", digest)
        (port / "scalar_components-rules.json").write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_factory_components.SCALAR_COMPONENT_MODULE
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_factories.main([str(jar), "--port", str(port), "--scalar-components", "--write"]), 0)
        expected, _ = port_factory_components.released_scalar_components_module(jar, policy, digest)
        self.assertEqual(output.read_bytes(), expected)
        rows = port_modules.refresh([dict(port=str(port), jar=str(jar))],
                                    adopt=("scalar_components",), write=True, explicit=True)
        self.assertEqual(rows[0]["modules"], ["scalar_components"])
        lock = json.loads((port / "module-lock.json").read_bytes())
        self.assertEqual(lock["sha256"], digest)
        self.assertEqual(lock["modules"]["scalar_components"]["sha256"], hashlib.sha256(expected).hexdigest())
        output.write_bytes(expected + b"// local edit\n")
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_factories.main([str(jar), "--port", str(port), "--scalar-components", "--write"]), 2)
        self.assertEqual(output.read_bytes(), expected + b"// local edit\n")

    def test_primary_receipt_reproduces_against_release_before_unchanged_scalar_migration(self):
        self.fixture()
        old, old_pin = self.source_jar("old", version="1")
        updated, next_pin = self.source_jar("updated", version="2")
        self.assertNotEqual(old_pin, next_pin)
        port = self.root / "migrate"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf-8")
        policy = self.policy("deferred", old_pin)
        policy.pop("sha256")
        (port / "scalar_components-rules.json").write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_factory_components.SCALAR_COMPONENT_MODULE
        with self.assertRaisesRegex(ValueError, "exact scalar component release"):
            port_factory_components.released_scalar_components_module(old, policy)
        expected, _ = port_factory_components.released_scalar_components_module(old, policy, old_pin)
        output.write_bytes(expected)
        port_modules.refresh([dict(port=str(port), jar=str(old))],
                             adopt=("scalar_components",), write=True, explicit=True)
        port_modules.refresh([dict(port=str(port), jar=str(updated), against=str(old))],
                             write=True, explicit=True)
        self.assertEqual(output.read_bytes(), expected)
        lock = json.loads((port / "module-lock.json").read_bytes())
        self.assertEqual(lock["sha256"], next_pin)
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_factories.main([str(updated), "--port", str(port), "--scalar-components"]), 0)
            self.assertEqual(port_factories.main([str(old), "--port", str(port), "--scalar-components"]), 2)


class ReleasedFixedBlockShapesProof(JavaFixture):
    def test_typed_switch_graph_is_opt_in_and_bounded(self):
        body = [("TABLESWITCH", "3", "-1", "1", "0", "2"), ("ARETURN",), ("ARETURN",), ("ARETURN",)]
        with self.assertRaisesRegex(ValueError, "unsupported saved-field control flow"):
            port_classfile.control_edges(body, value_returns=True)
        self.assertEqual(port_classfile.control_edges(body, value_returns=True, typed_switches=True)[0], (3, 1, 2))
        for op in (("TABLESWITCH", "99", "0", "1"),
                   ("LOOKUPSWITCH", "2", "0", "1", "0", "2"),
                   ("TABLESWITCH", "3", "-2147483648", "1", "2147483647", "2"),
                   ("LOOKUPSWITCH", "3", "bad", "2")):
            with self.subTest(op=op), self.assertRaisesRegex(ValueError, "typed switch"):
                port_classfile.control_edges([op, *body[1:]], value_returns=True, typed_switches=True)

    def test_real_literal_direct_inherited_and_forwarded_block_boxes(self):
        blocks = "net/minecraft/world/level/block/Block"
        voxel = "net/minecraft/world/phys/shapes/VoxelShape"
        getter_imports = """import net.minecraft.world.level.block.Block;
            import net.minecraft.world.level.block.DirectionalBlock;
            import net.minecraft.world.level.block.state.BlockState;
            import net.minecraft.world.level.BlockGetter;
            import net.minecraft.core.BlockPos;
            import net.minecraft.world.phys.shapes.*;"""
        signature = "public VoxelShape getShape(BlockState state, BlockGetter world, BlockPos pos, CollisionContext ctx)"
        classes = {
            voxel: "public class VoxelShape {}",
            "net/minecraft/world/phys/shapes/CollisionContext": "public class CollisionContext {}",
            "net/minecraft/world/level/block/state/BlockState": "public class BlockState { public int kind() { return 0; } }",
            "net/minecraft/world/level/BlockGetter": "public interface BlockGetter {}",
            "net/minecraft/core/BlockPos": "public class BlockPos {}",
            blocks: """import net.minecraft.world.phys.shapes.VoxelShape;
                public class Block {
                    public static VoxelShape box(double a, double b, double c, double d, double e, double f) {
                        return null;
                    }
                }""",
            "net/minecraft/world/level/block/DirectionalBlock": "public class DirectionalBlock extends Block {}",
            "trial/Shapes": getter_imports + """
                public class Shapes {
                    public static final VoxelShape DIRECT = Block.box(0, 0, 0, 16, 6, 16);
                    public static final VoxelShape FORWARDED = cuboid(1, 0, 1, 15, 14, 15);
                    public static final VoxelShape COMPUTED = Block.box(Math.random(), 0, 0, 16, 6, 16);
                    public static final VoxelShape REORDERED = reorder(1, 0, 1, 15, 14, 15);
                    public static VoxelShape MUTABLE = Block.box(0, 0, 0, 16, 6, 16);
                    private static VoxelShape cuboid(double a, double b, double c, double d, double e, double f) {
                        return Block.box(a, b, c, d, e, f);
                    }
                    private static VoxelShape reorder(double a, double b, double c, double d, double e, double f) {
                        return Block.box(a, c, b, d, e, f);
                    }
                }""",
            "trial/Device": getter_imports + "public class Device extends DirectionalBlock { " + signature + """
                { return switch (state.kind()) { case 1 -> Shapes.FORWARDED; default -> Shapes.DIRECT; }; }
                }""",
            "trial/Bad": getter_imports + "public class Bad extends Block { " + signature + """
                { return switch (state.kind()) {
                    case 1 -> Shapes.COMPUTED; case 2 -> Shapes.REORDERED; default -> Shapes.MUTABLE;
                }; }
                }""",
            "trial/Unused": getter_imports + "public class Unused extends Block { " + signature + """
                { if (Shapes.DIRECT == null) return Shapes.FORWARDED; return Shapes.MUTABLE; } }""",
            "trial/Base": getter_imports + "public class Base extends Block {}",
            "trial/Inherited": getter_imports + """
                public class Inherited extends Base {
                    static final VoxelShape SHAPE = box(0, 0, 0, 16, 13.2, 16);
                """ + signature + " { return SHAPE; } }",
            "trial/Shadow": getter_imports + """
                public class Shadow extends Block {
                    public static VoxelShape box(double a, double b, double c, double d, double e, double f) {
                        return null;
                    }
                    static final VoxelShape SHAPE = box(0, 0, 0, 16, 13.2, 16);
                """ + signature + " { return SHAPE; } }",
        }
        self.compile_fixture(classes)
        jar = self.root / "shapes.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            # Compile against local vanilla stubs but do not ship dependency
            # classes in the synthetic release, just like the real archives.
            for file in sorted((self.root / "trial").rglob("*.class")):
                archive.write(file, file.relative_to(self.root).as_posix())
        release = Release.members(jar)
        with zipfile.ZipFile(jar) as archive:
            index = port_factory_receivers.ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"})
            index.require({owner for owner in classes if owner.startswith("trial/")})
            tables = index.tables["--typed-tables"]

            def digest(code):
                return hashlib.sha256(json.dumps(code, separators=(",", ":")).encode()).hexdigest()

            def binding(owner, field, consumer, encoding):
                code = tables[(owner, "<clinit>", "()V")]
                store = ("PUTSTATIC", owner, field, port_blocks._SHAPE_VOXEL)
                call = code[code.index(store) - 1]
                getter = tables[(consumer, "getShape", port_blocks._SHAPE_GETTER)]
                return dict(field=[owner, field], initializer=digest(code), factory=list(call[1:3]),
                            consumer=[consumer, "getShape", digest(getter)], encoding=encoding)

            direct = binding("trial/Shapes", "DIRECT", "trial/Device", "collision")
            forwarded = binding("trial/Shapes", "FORWARDED", "trial/Device", "pixels")
            inherited = binding("trial/Inherited", "SHAPE", "trial/Inherited", "collision")
            bad = [(binding("trial/Shapes", "COMPUTED", "trial/Bad", "collision"), "nonliteral box"),
                   (binding("trial/Shapes", "REORDERED", "trial/Bad", "collision"), "does not forward"),
                   (binding("trial/Shapes", "MUTABLE", "trial/Bad", "collision"), "static final"),
                   (binding("trial/Shapes", "DIRECT", "trial/Unused", "collision"), "not returned unchanged"),
                   (binding("trial/Shadow", "SHAPE", "trial/Shadow", "collision"), "shadows vanilla"),
                   (dict(inherited, encoding="pixels"), "fractional box"),
                   (dict(direct, initializer="0" * 64), "changed static shape initializer"),
                   (dict(direct, consumer=["trial/Device", "getShape", "0" * 64]), "changed released shape consumer")]
        policy = {"bindings": {"direct": direct, "forwarded": forwarded, "inherited": inherited}}
        output, proof = port_blocks.block_shapes_module(jar, policy, release.sha256)
        self.assertEqual(proof["direct"]["coordinates"], [0, 0, 0, 16, 6, 16])
        self.assertEqual(proof["forwarded"]["coordinates"], [1, 0, 1, 15, 14, 15])
        self.assertEqual(proof["inherited"]["coordinates"], [0, 0, 0, 16, 13.2, 16])
        self.assertIn(b"max: [1.0, 0.375, 1.0]", output)
        self.assertIn(b"max: [15, 14, 15]", output)
        self.assertIn(b"max: [1.0, 0.825, 1.0]", output)
        for rule, message in bad:
            with self.subTest(rule=rule), self.assertRaisesRegex(ValueError, message):
                port_blocks.block_shapes_module(jar, {"bindings": {"bad": rule}}, release.sha256)

        shadow_jar = self.root / "shadowed-vanilla-directional.jar"
        with zipfile.ZipFile(jar) as original, zipfile.ZipFile(shadow_jar, "w") as archive:
            for member in original.namelist():
                archive.writestr(member, original.read(member))
            shadow_member = "net/minecraft/world/level/block/DirectionalBlock.class"
            archive.write(self.root / shadow_member, shadow_member)
        shadow_release = Release.members(shadow_jar)
        with self.assertRaisesRegex(ValueError, "shadows vanilla shape owner"):
            port_blocks.block_shapes_module(shadow_jar, {"bindings": {"crate": forwarded}}, shadow_release.sha256)

        port = self.root / "port"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf-8")
        (port / "block_shapes-rules.json").write_text(json.dumps(policy), encoding="utf-8")
        generated, lock = port / port_blocks.BLOCK_SHAPES, port / port_modules.LOCK
        preview = port_modules.initial_modules(port, jar, ["block_shapes"], expected=release.sha256)
        self.assertEqual(preview["changes"], [port_blocks.BLOCK_SHAPES])
        self.assertFalse(generated.exists())
        self.assertFalse(lock.exists())
        port_modules.initial_modules(port, jar, ["block_shapes"], expected=release.sha256, write=True)
        self.assertEqual(generated.read_bytes(), output)
        self.assertFalse(lock.exists())
        entry = dict(port=str(port), jar=str(jar))
        port_modules.refresh([entry], ("block_shapes",), write=True, explicit=True)
        self.assertEqual(port_modules.refresh([entry], explicit=True)[0]["changes"], [])


class ReleasedBlockDefaultProof(JavaFixture):
    def fixture(self, *, wrong_catnip=False):
        # Synthetic JVM shapes, not a replacement for the original mod JAR.
        # Keep the named and SRG descriptors identical to the reviewed API.
        block = "net/minecraft/world/level/block/"
        state = block + "state/"
        props = state + "properties/"
        classes = {
            "net/minecraft/core/Direction": "public enum Direction { DOWN, UP, NORTH, SOUTH, WEST, EAST }",
            "net/minecraft/util/StringRepresentable": """public interface StringRepresentable {
    default String getSerializedName() { return null; }
    default String m_7912_() { return null; }
}""",
            "net/createmod/catnip/lang/Lang": "public class Lang { public static String asId(String s) { return s."
                + ("toUpperCase" if wrong_catnip else "toLowerCase") + "(java.util.Locale.ROOT); } }",
            props + "Property": "public class Property<T extends Comparable<T>> {}",
            props + "BooleanProperty": """public class BooleanProperty extends Property<Boolean> {
    public static BooleanProperty create(String name) { return new BooleanProperty(); }
    public static BooleanProperty m_61465_(String name) { return create(name); }
}""",
            props + "DirectionProperty": """public class DirectionProperty extends Property<net.minecraft.core.Direction> {}""",
            props + "EnumProperty": """public class EnumProperty<T extends Enum<T>> extends Property<T> {
    public static <T extends Enum<T>> EnumProperty<T> create(String name, Class<T> type) { return new EnumProperty<>(); }
    public static <T extends Enum<T>> EnumProperty<T> m_61587_(String name, Class<T> type) { return new EnumProperty<>(); }
    public static <T extends Enum<T>> EnumProperty<T> create(String name, Class<T> type, java.util.function.Predicate<T> filter) { return new EnumProperty<>(); }
}""",
            props + "IntegerProperty": """public class IntegerProperty extends Property<Integer> {
    public static IntegerProperty create(String name, int low, int high) { return new IntegerProperty(); }
    public static IntegerProperty m_61631_(String name, int low, int high) { return create(name, low, high); }
}""",
            props + "BlockStateProperties": """public class BlockStateProperties {
    public static final BooleanProperty WATERLOGGED = BooleanProperty.create("waterlogged");
    public static final BooleanProperty POWERED = BooleanProperty.create("powered");
    public static final BooleanProperty f_61362_ = WATERLOGGED;
    public static final BooleanProperty f_61448_ = POWERED;
    public static final DirectionProperty FACING = new DirectionProperty();
    public static final IntegerProperty POWER = IntegerProperty.create("power", 0, 15);
}""",
            state + "StateHolder": """import net.minecraft.world.level.block.state.properties.Property;
public class StateHolder<S> {
    public <T extends Comparable<T>, V extends T> S setValue(Property<T> property, V value) { return null; }
    public <T extends Comparable<T>, V extends T> S m_61124_(Property<T> property, V value) { return null; }
}""",
            state + "BlockState": "public class BlockState extends StateHolder<BlockState> {}",
            state + "StateDefinition": """import net.minecraft.world.level.block.state.properties.Property;
public class StateDefinition<S extends StateHolder<?>> {
    public S any() { return null; }
    public static class Builder {
        public Builder add(Property<?>... properties) { return this; }
        public Builder m_61104_(Property<?>... properties) { return this; }
    }
}""",
            "net/minecraft/world/level/ItemLike": "public interface ItemLike {}",
            "net/minecraft/resources/Identifier": """public class Identifier {
    public static Identifier fromNamespaceAndPath(String namespace, String path) { return new Identifier(); }
}""",
            state + "BlockBehaviour": "public class BlockBehaviour { public static class Properties {} }",
            "net/minecraft/resources/ResourceKey": "public class ResourceKey<T> {}",
            "net/minecraft/world/item/CreativeModeTabs": """public class CreativeModeTabs {
    public static final net.minecraft.resources.ResourceKey<Object> COLORED_BLOCKS = new net.minecraft.resources.ResourceKey<>();
}""",
            block + "Block": """import net.minecraft.world.level.block.state.*;
public class Block implements net.minecraft.world.level.ItemLike {
    protected final StateDefinition<BlockState> stateDefinition = new StateDefinition<>();
    public Block() {}
    public Block(BlockBehaviour.Properties properties) {}
    public StateDefinition<BlockState> getStateDefinition() { return stateDefinition; }
    protected final void registerDefaultState(BlockState value) {}
    protected final void m_49959_(BlockState value) {}
    public final BlockState defaultBlockState() { return null; }
    public final BlockState m_49966_() { return null; }
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {}
    protected void m_7926_(StateDefinition.Builder builder) {}
}""",
            block + "DirectionalBlock": """import net.minecraft.world.level.block.state.properties.*;
public class DirectionalBlock extends Block { public static final DirectionProperty FACING = BlockStateProperties.FACING; }""",
            block + "BaseEntityBlock": "public class BaseEntityBlock extends Block {}",
            block + "Blocks": "public class Blocks { public static final Block PINK_BED = new Block(); }",
            "org/violetmoon/zeta/module/ZetaModule": "public class ZetaModule {}",
            "org/violetmoon/zeta/block/ZetaBlock": """import net.minecraft.world.level.block.Block;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.ItemLike;
public class ZetaBlock extends Block {
    public Block setCreativeTab(ResourceKey<?> tab, ItemLike parent, boolean behind) { return this; }
}""",
            "trial/Water": """import net.minecraft.world.level.block.state.properties.*;
public interface Water { BooleanProperty WATERLOGGED = BlockStateProperties.WATERLOGGED; }""",
            "trial/VirtualKeys": """import net.minecraft.resources.Identifier;
public class VirtualKeys {
    public static final Identifier INTERFACE = Identifier.fromNamespaceAndPath("trial", "interface");
    public static final Identifier OTHER = Identifier.fromNamespaceAndPath("trial", "other");
}""",
            "trial/VirtualProperties": """import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
public class VirtualProperties {
    public static Properties stone(Identifier key) { return new Properties(); }
}""",
            "trial/VirtualBase": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
public class VirtualBase extends Block {
    protected VirtualBase(BlockBehaviour.Properties properties) {
        super(properties); registerDefaultState(getDefaultState());
    }
    protected BlockState getDefaultState() { return getStateDefinition().any(); }
}""",
            "trial/DetachedBase": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
public class DetachedBase extends Block {
    protected DetachedBase(BlockBehaviour.Properties properties) {
        super(properties); registerDefaultState(getStateDefinition().any());
    }
    protected BlockState getDefaultState() { return getStateDefinition().any(); }
}""",
            "trial/VirtualRegistrar": """import net.minecraft.resources.Identifier;
import java.util.function.Supplier;
public interface VirtualRegistrar { Supplier<?> register(Identifier key, Supplier<?> maker); }""",
            "trial/VirtualHolder": """import java.util.function.Supplier;
public class VirtualHolder {
    public static final VirtualHolder INSTANCE = new VirtualHolder();
    private Supplier<?> value;
    public void setInterface(Supplier<?> value) { this.value = value; }
}""",
            "trial/VirtualRoute": """public class VirtualRoute {
    public void onInitialize() { bootstrap(VirtualBlock.class); registerContent(); }
    private static void bootstrap(Class<?> type) {}
    public void registerContent() {}
    public void registerBlocks(VirtualRegistrar callback) {
        VirtualHolder.INSTANCE.setInterface(callback.register(VirtualKeys.INTERFACE, VirtualBlock::new));
    }
}""",
            "trial/BellBase": """import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.*;
public class BellBase extends DirectionalBlock {
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {
        builder.add(FACING); super.createBlockStateDefinition(builder);
    }
}""",
            "trial/Bell": """import net.minecraft.core.Direction;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class Bell extends BellBase implements Water {
    public static final BooleanProperty POWERED = BlockStateProperties.POWERED;
    public Bell() { super(); registerDefaultState(defaultBlockState().setValue(FACING, Direction.UP)
        .setValue(POWERED, false).setValue(WATERLOGGED, false)); }
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {
        super.createBlockStateDefinition(builder.add(POWERED, WATERLOGGED));
    }
}""",
            "trial/Stool": """import net.minecraft.world.item.CreativeModeTabs;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import org.violetmoon.zeta.block.ZetaBlock;
import org.violetmoon.zeta.module.ZetaModule;
public class Stool extends ZetaBlock {
    public static final BooleanProperty WATERLOGGED = BlockStateProperties.WATERLOGGED;
    public static final BooleanProperty BIG = BooleanProperty.create("big");
    public static final BooleanProperty SAT_IN = BooleanProperty.create("sat_in");
    public Stool(ZetaModule module) {
        super();
        registerDefaultState(stateDefinition.any().setValue(WATERLOGGED, false)
            .setValue(BIG, false).setValue(SAT_IN, false));
        if (module == null) return;
        setCreativeTab(CreativeModeTabs.COLORED_BLOCKS, Blocks.PINK_BED, false);
    }
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(WATERLOGGED, BIG, SAT_IN); }
}""",
            "trial/TubeEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
public class TubeEnum extends Block {
    public enum Kind implements StringRepresentable {
        STRAIGHT("straight"), TURN("turn"), ELBOW("elbow");
        private final String serialized;
        Kind(String name) { this.serialized = name; }
        public String m_7912_() { return serialized; }
    }
    public static final EnumProperty<Kind> TYPE = EnumProperty.m_61587_("type", Kind.class);
    protected void m_7926_(StateDefinition.Builder builder) { builder.m_61104_(TYPE); }
}""",
            "trial/RandomEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
public class RandomEnum extends Block {
    public enum Power implements StringRepresentable {
        OFF, LEFT, RIGHT;
        public String getSerializedName() { return name().toLowerCase(java.util.Locale.ROOT); }
    }
    public static final EnumProperty<Power> POWERED = EnumProperty.create("powered", Power.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(POWERED); }
}""",
            "trial/WhistleEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
import net.createmod.catnip.lang.Lang;
public class WhistleEnum extends Block {
    public enum Size implements StringRepresentable {
        SMALL, MEDIUM, LARGE;
        public String getSerializedName() { return Lang.asId(name()); }
    }
    public static final EnumProperty<Size> SIZE = EnumProperty.create("size", Size.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SIZE); }
}""",
            "trial/ExtensionEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
import net.createmod.catnip.lang.Lang;
public class ExtensionEnum extends Block {
    public enum Shape implements StringRepresentable {
        SINGLE, DOUBLE, DOUBLE_CONNECTED;
        public String getSerializedName() { return Lang.asId(name()); }
    }
    public static final EnumProperty<Shape> SHAPE = EnumProperty.create("shape", Shape.class);
    public static final EnumProperty<WhistleEnum.Size> SIZE = WhistleEnum.SIZE;
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SHAPE, SIZE); }
}""",
            "trial/GenericBelt": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
import net.createmod.catnip.lang.Lang;
public class GenericBelt extends Block {
    public enum Slope implements StringRepresentable {
        HORIZONTAL, UPWARD, DOWNWARD, VERTICAL, SIDEWAYS;
        public String getSerializedName() { return Lang.asId(name()); }
    }
    public enum Part implements StringRepresentable {
        START, MIDDLE, END, PULLEY;
        public String getSerializedName() { return Lang.asId(name()); }
    }
    public static final Property<Slope> SLOPE = EnumProperty.create("slope", Slope.class);
    public static final Property<Part> PART = EnumProperty.create("part", Part.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {
        builder.add(SLOPE, PART); super.createBlockStateDefinition(builder);
    }
}""",
            "trial/GenericAlias": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class GenericAlias extends Block {
    public static final Property<WhistleEnum.Size> SIZE = WhistleEnum.SIZE;
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SIZE); }
}""",
            "trial/GenericFiltered": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class GenericFiltered extends Block {
    public static final Property<GenericBelt.Slope> SLOPE =
        EnumProperty.create("slope", GenericBelt.Slope.class, s -> s != GenericBelt.Slope.VERTICAL);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SLOPE); }
}""",
            "trial/GenericWrong": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class GenericWrong extends Block {
    public static final Property<Boolean> SLOPE = BooleanProperty.create("slope");
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SLOPE); }
}""",
            "trial/GenericMutable": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class GenericMutable extends Block {
    public static Property<GenericBelt.Slope> SLOPE = EnumProperty.create("slope", GenericBelt.Slope.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(SLOPE); }
}""",
            "trial/VerticalFacing": """import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
public enum VerticalFacing implements StringRepresentable {
    NO("no", Direction.NORTH, 0), UP("up", Direction.UP, 1), DOWN("down", Direction.DOWN, 2);
    private final String serializedName;
    private final Direction direction;
    private final int index;
    VerticalFacing(String name, Direction direction, int index) {
        this.serializedName = name; this.direction = direction; this.index = index;
    }
    public String getSerializedName() { return serializedName; }
    public Direction getDirection() { return direction; }
}""",
            "trial/VerticalEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class VerticalEnum extends Block {
    public static final EnumProperty<VerticalFacing> VERTICAL_FACING =
        EnumProperty.create("vertical_facing", VerticalFacing.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(VERTICAL_FACING); }
}""",
            "trial/ComputedFacing": """import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
public enum ComputedFacing implements StringRepresentable {
    NO("no", Direction.NORTH, 0), UP("up", Direction.UP, 1), DOWN("down", Direction.DOWN, 2);
    private final String serializedName;
    private final Direction direction;
    private final int index;
    ComputedFacing(String name, Direction direction, int index) {
        this.serializedName = direction.name(); this.direction = direction; this.index = index;
    }
    public String getSerializedName() { return serializedName; }
}""",
            "trial/ComputedVerticalEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class ComputedVerticalEnum extends Block {
    public static final EnumProperty<ComputedFacing> VERTICAL_FACING =
        EnumProperty.create("vertical_facing", ComputedFacing.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(VERTICAL_FACING); }
}""",
            "trial/FilteredEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class FilteredEnum extends Block {
    public static final EnumProperty<RandomEnum.Power> POWERED = EnumProperty.create("powered", RandomEnum.Power.class, p -> p != RandomEnum.Power.LEFT);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(POWERED); }
}""",
            "trial/AmbientEnum": """import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
import net.minecraft.util.StringRepresentable;
public class AmbientEnum extends Block {
    public enum Power implements StringRepresentable {
        OFF, LEFT, RIGHT;
        public String getSerializedName() { return name().toLowerCase(); }
    }
    public static final EnumProperty<Power> POWERED = EnumProperty.create("powered", Power.class);
    protected void createBlockStateDefinition(StateDefinition.Builder builder) { builder.add(POWERED); }
}""",
            "trial/Legacy": """import net.minecraft.world.level.block.BaseEntityBlock;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
public class Legacy extends BaseEntityBlock {
    public static final BooleanProperty WATERLOGGED = BlockStateProperties.f_61362_;
    public static final BooleanProperty ACTIVE = BooleanProperty.m_61465_("active");
    public Legacy() { super(); this.m_49959_(this.m_49966_().m_61124_(WATERLOGGED, Boolean.valueOf(false))
        .m_61124_(ACTIVE, Boolean.valueOf(true))); }
    protected void m_7926_(StateDefinition.Builder builder) { builder.m_61104_(WATERLOGGED, ACTIVE); }
}""",
        }
        prefix = """import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.*;
import net.minecraft.world.level.block.state.properties.*;
"""
        for name, field, declaration, constructor, builder in (
                ("Threshold", "LEVEL", 'IntegerProperty.create("level", 0, 5)', "", "super.createBlockStateDefinition(builder.add(LEVEL));"),
                ("LegacyOven", "COOKSTATE", 'IntegerProperty.m_61631_("cookstate", 0, 2)',
                 "m_49959_(m_49966_().m_61124_(COOKSTATE, Integer.valueOf(0)));", "builder.m_61104_(COOKSTATE);"),
                ("Watcher", "POWER", "BlockStateProperties.POWER", "", "builder.add(POWER);"),
                ("ComputedRange", "LEVEL", 'IntegerProperty.create("level", 0, Integer.parseInt("5"))', "", "builder.add(LEVEL);"),
                ("ChangedRange", "LEVEL", 'IntegerProperty.create("level", 0, 6)', "", "builder.add(LEVEL);"),
                ("AbsentDomain", "LEVEL", 'IntegerProperty.create("level", 0, 5)', "", "builder.add(BlockStateProperties.POWERED);")):
            method = "m_7926_" if name == "LegacyOven" else "createBlockStateDefinition"
            classes["trial/" + name] = prefix + f"""public class {name} extends Block {{
    public static final IntegerProperty {field} = {declaration};
    public {name}() {{ super(); {constructor} }}
    protected void {method}(StateDefinition.Builder builder) {{ {builder} }}
}}"""
        for name, base, constructor, expression, builder in (
                ("VirtualBlock", "VirtualBase", "INTERFACE", "super.getDefaultState().setValue(ACTIVE, false)", "builder.add(ACTIVE);"),
                ("VirtualWrongKey", "VirtualBase", "OTHER", "super.getDefaultState().setValue(ACTIVE, false)", "builder.add(ACTIVE);"),
                ("VirtualIncomplete", "VirtualBase", "INTERFACE", "super.getDefaultState().setValue(ACTIVE, false)", "builder.add(ACTIVE, OTHER);"),
                ("VirtualComputed", "VirtualBase", "INTERFACE", "super.getDefaultState().setValue(ACTIVE, Boolean.parseBoolean(\"false\"))", "builder.add(ACTIVE);"),
                ("VirtualDetached", "DetachedBase", "INTERFACE", "super.getDefaultState().setValue(ACTIVE, false)", "builder.add(ACTIVE);"),
                ("VirtualShadow", "VirtualBase", "INTERFACE", "super.getDefaultState().setValue(ACTIVE, false)", "builder.add(ACTIVE);")):
            classes["trial/" + name] = prefix + f"""public class {name} extends {base} {{
    public static final BooleanProperty ACTIVE = BooleanProperty.create("active");
    public static final BooleanProperty OTHER = BooleanProperty.create("other");
    public {name}() {{ super(VirtualProperties.stone(VirtualKeys.{constructor})); }}
    protected BlockState getDefaultState() {{ return {expression}; }}
    {"public StateDefinition<BlockState> getStateDefinition() { return super.getStateDefinition(); }" if name == "VirtualShadow" else ""}
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {{
        super.createBlockStateDefinition(builder); {builder}
    }}
}}"""
        for name, ctor, declare, fields in (
                ("Missing", "registerDefaultState(defaultBlockState().setValue(WATERLOGGED,false));",
                 "builder.add(WATERLOGGED, POWERED);",
                 "public static final BooleanProperty POWERED = BlockStateProperties.POWERED;"),
                ("WrongIdentity", "registerDefaultState(defaultBlockState().setValue(WATERLOGGED,false));",
                 "builder.add(OTHER);", 'public static final BooleanProperty OTHER=BooleanProperty.create("waterlogged");'),
                ("OverrideTail", "registerDefaultState(defaultBlockState().setValue(WATERLOGGED,false)); change();",
                 "builder.add(WATERLOGGED);", "private void change(){registerDefaultState(defaultBlockState().setValue(WATERLOGGED,true));}"),
                ("WrongName", "registerDefaultState(defaultBlockState().setValue(OTHER,false));",
                 "builder.add(OTHER);", 'public static final BooleanProperty OTHER=BooleanProperty.create("different");'),
                ("Computed", "registerDefaultState(defaultBlockState().setValue(WATERLOGGED,flag));",
                 "builder.add(WATERLOGGED);", ""),
                ("Conditional", "if(flag) registerDefaultState(defaultBlockState().setValue(WATERLOGGED,false));",
                 "builder.add(WATERLOGGED);", "")):
            params = "boolean flag" if name in {"Computed", "Conditional"} else ""
            classes["trial/" + name] = prefix + f"""public class {name} extends Block {{
    public static final BooleanProperty WATERLOGGED = BlockStateProperties.WATERLOGGED;
    {fields}
    public {name}({params}) {{ super(); {ctor} }}
    protected void createBlockStateDefinition(StateDefinition.Builder builder) {{ {declare} }}
}}"""
        self.compile_fixture(classes)
        jar = self.root / "block-defaults.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            # The reviewed vanilla/Zeta identities are dependencies, not
            # classes bundled by this synthetic release.
            for path in classes:
                if path.startswith("trial/"):
                    archive.write(self.root / (path + ".class"), path + ".class")
                    source = self.root / path
                    for nested in source.parent.glob(source.name + "$*.class"):
                        archive.write(nested, nested.relative_to(self.root).as_posix())
            embedded = io.BytesIO()
            with zipfile.ZipFile(embedded, "w") as library:
                path = "net/createmod/catnip/lang/Lang.class"
                library.write(self.root / path, path)
            archive.writestr("META-INF/jarjar/ponder-demo.jar", embedded.getvalue())
        return jar

    def policy(self, name, superclass, properties, descriptor="()V"):
        return dict(owner="trial/" + name, super=superclass, constructor=descriptor, properties=properties)

    def test_actual_three_constructor_and_builder_dialects_emit_complete_defaults(self):
        jar = self.fixture()
        block = "net/minecraft/world/level/block/"
        policy = {"bindings": {
            "bell": self.policy("Bell", "trial/BellBase", ["facing", "powered", "waterlogged"]),
            "legacy": self.policy("Legacy", block + "BaseEntityBlock", ["active", "waterlogged"]),
            "stool": self.policy("Stool", "org/violetmoon/zeta/block/ZetaBlock", ["big", "sat_in", "waterlogged"],
                                 "(Lorg/violetmoon/zeta/module/ZetaModule;)V"),
        }}
        output, proof = port_blocks.block_defaults_module(jar, policy, Release(jar).sha256)
        self.assertEqual(proof["bell"]["properties"], {"facing": "up", "powered": "false", "waterlogged": "false"})
        self.assertEqual(proof["legacy"]["properties"], {"active": "true", "waterlogged": "false"})
        self.assertEqual(proof["stool"]["properties"], {"big": "false", "sat_in": "false", "waterlogged": "false"})
        self.assertIn(b'"stool" => "big=false,sat_in=false,waterlogged=false",', output)
        self.assertIn(b'"bell" => "facing=up,powered=false,waterlogged=false",', output)
        self.assertIn(b'"legacy" => "active=true,waterlogged=false",', output)
        self.assertTrue(output.endswith(b"\n"))
        with self.assertRaisesRegex(ValueError, "changed block-default release"):
            port_blocks.block_defaults_module(jar, policy, "0" * 64)

    def test_concrete_virtual_factory_uses_same_actual_supplier_key_and_complete_defaults(self):
        import port_factory_block_entities as factories
        jar = self.fixture()
        digest = Release(jar)
        with zipfile.ZipFile(jar) as archive:
            index = port_factory_receivers.ClassIndex(archive, digest.hashes, {"--tables": "<type>"})
            route = "trial/VirtualRoute"
            index.require({route})
            invoke = ("INVOKEVIRTUAL", route, "registerContent", "()V")
            plain_boot = index.tables["--tables"][(route, "onInitialize", "()V")]
            self.assertEqual(plain_boot[1], ("?",))
            self.assertFalse(factories.before_route(plain_boot, plain_boot.index(invoke) - 1, "0", converges=True))
            body = index.tables["--tables"][(route, "registerBlocks", "(Ltrial/VirtualRegistrar;)V")]
            rows = factories.supplier_rows(index, body, "trial/VirtualRegistrar")
            selected = ("INTERFACE", "interface", "trial/VirtualBlock")
            key = factories.callback_block_registration(index, rows, "trial", selected)
            self.assertEqual(key, ("trial/VirtualKeys", "INTERFACE", factories.IDENT))
            for invalid in (("OTHER", "interface", selected[2]),
                            ("INTERFACE", "other", selected[2]),
                            ("INTERFACE", "interface", "trial/VirtualWrongKey")):
                with self.assertRaisesRegex(ValueError, "selected Fabric block"):
                    factories.callback_block_registration(index, rows, "trial", invalid)
            with self.assertRaisesRegex(ValueError, "ambiguous selected"):
                factories.callback_block_registration(index, rows + rows, "trial", selected)
            proof = port_blocks.ReleasedBlockDefaults(index)
            self.assertEqual(proof.virtual_constructor(selected[2], "trial/VirtualBase", "()V", key),
                             {"active": "false"})
            for name, parent, reason in (
                    ("VirtualWrongKey", "VirtualBase", "concrete virtual-default constructor"),
                    ("VirtualIncomplete", "VirtualBase", "complete declared state"),
                    ("VirtualComputed", "VirtualBase", "nonliteral"),
                    ("VirtualDetached", "DetachedBase", "parent virtual default registration"),
                    ("VirtualShadow", "VirtualBase", "shadows native state definition")):
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                    proof.virtual_constructor("trial/" + name, "trial/" + parent, "()V", key)
        # The synthetic release exercises the actual compiled route row and
        # virtual factory above; its outer loader is not a packaged Fabric mod.
        # The real selected owner must still prove that outer route.
        rule = dict(self.policy("VirtualBlock", "trial/VirtualBase", ["active"]),
                    boolean_constants=True,
                    virtual=dict(namespace="trial", common=route, field="INTERFACE",
                                 load="registerContent", blocks="registerBlocks", entities="registerEntities"))
        def prove_routed_index(routed_index, *args, **kwargs):
            # Observe the actual module-provided typed table while its pinned
            # release archive is still open inside block_defaults_module.
            self.assertEqual(routed_index.readers, {"--typed-tables": "<type>"})
            self.assertIs(routed_index.tables["--tables"], routed_index.tables["--typed-tables"])
            routed_index.require({route})
            typed_boot = routed_index.tables["--tables"][(route, "onInitialize", "()V")]
            self.assertEqual(typed_boot[1], ("CLASS", "Ltrial/VirtualBlock;"))
            self.assertTrue(factories.before_route(typed_boot, typed_boot.index(invoke) - 1, "0", converges=True))
            return key

        with patch.object(factories, "fabric_callback", side_effect=prove_routed_index) as registration:
            output, actual = port_blocks.block_defaults_module(jar, {"bindings": {"interface": rule}}, digest.sha256)
        self.assertEqual(actual["interface"]["properties"], {"active": "false"})
        self.assertIn(b"const INTERFACE_ACTIVE: bool = false;", output)
        self.assertNotIn(b"fn properties(", output)
        registration.assert_called_once()
        self.assertEqual(registration.call_args.kwargs["selected_block"], selected)

    def test_boolean_output_is_opt_in_and_refuses_nonboolean_or_colliding_names(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        old = self.policy("Legacy", "net/minecraft/world/level/block/BaseEntityBlock", ["active", "waterlogged"])
        output, evidence = port_blocks.block_defaults_module(jar, {"bindings": {"legacy": old}}, digest)
        self.assertIn(b'"legacy" => "active=true,waterlogged=false"', output)
        self.assertNotIn("boolean_constants", evidence["legacy"])
        typed = dict(old, boolean_constants=True)
        output, evidence = port_blocks.block_defaults_module(jar, {"bindings": {"legacy": typed}}, digest)
        self.assertIn(b"const LEGACY_ACTIVE: bool = true;", output)
        self.assertIn(b"const LEGACY_WATERLOGGED: bool = false;", output)
        self.assertNotIn(b"fn properties(", output)
        self.assertTrue(evidence["legacy"]["boolean_constants"])
        bad = self.policy("Bell", "trial/BellBase", ["facing", "powered", "waterlogged"])
        with self.assertRaisesRegex(ValueError, "complete boolean"):
            port_blocks.block_defaults_module(jar, {"bindings": {"bell": dict(bad, boolean_constants=True)}}, digest)
        domain = dict(owner="trial/Threshold", field="LEVEL", property="level", count=6, origin="literal")
        with self.assertRaisesRegex(ValueError, "overlapping generated"):
            port_blocks.block_defaults_module(jar, {"bindings": {"legacy": typed},
                                                    "domains": {"legacy_active": domain}}, digest)

    def test_retained_native_boolean_variants_keep_default_order_and_ordinary_regeneration(self):
        jar = self.fixture()
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            archive.writestr("data/trial/tags/item/woods.json", '{"values":["trial:oak"]}')
            archive.writestr("assets/trial/blockstates/oak.json", "{}")
            archive.writestr("data/" + port_item_maps.FUEL,
                             '{"values":{"#trial:woods":{"burn_time":200}}}')
        digest = Release(jar, normalize=False).sha256
        root = (self.root / "variant-repo").resolve()
        port = root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\nversion="0.1.0"\n', encoding="utf-8")
        rule = port / "block_defaults-rules.json"
        output = port / port_blocks.BLOCK_DEFAULTS
        lock = port / port_modules.LOCK
        block = "net/minecraft/world/level/block/"
        previous = {"bindings": {
            "legacy": dict(self.policy("Legacy", block + "BaseEntityBlock", ["active", "waterlogged"]),
                           boolean_constants=True),
            "stool": dict(self.policy("Stool", "org/violetmoon/zeta/block/ZetaBlock",
                                      ["big", "sat_in", "waterlogged"], "(Lorg/violetmoon/zeta/module/ZetaModule;)V"),
                          boolean_constants=True),
            "bell": self.policy("Bell", "trial/BellBase", ["facing", "powered", "waterlogged"]),
        }}
        selected = {"legacy": "rows_and_selector", "stool": "rows"}
        updated = dict(previous, native_boolean_variants=selected)

        def raw(value):
            return (json.dumps(value, indent=2) + "\n").encode()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        rule.write_bytes(raw(previous))
        maps_rule = port / "maps-rules.json"
        maps_rule.write_bytes(raw({"namespace": "trial", "tags": ["trial:woods"]}))
        maps = port / port_modules.output_path(port, "maps")
        entry = dict(port=str(port), jar=str(jar))
        git("init", "-q")
        with patch.object(port_modules, "ROOT", root):
            port_modules.initial_modules(port, jar, ["block_defaults", "maps"], expected=digest, write=True)
            port_modules.refresh([entry], ("block_defaults", "maps"), write=True, explicit=True)
            old_rust, old_lock, old_maps = output.read_bytes(), lock.read_bytes(), maps.read_bytes()
            old_record = json.loads(old_lock)
            old_generated, old_proof = port_blocks.block_defaults_module(jar, previous, digest)
            expected, proof = port_blocks.block_defaults_module(jar, updated, digest)
            self.assertEqual(old_rust, old_generated)
            self.assertEqual(proof, old_proof)
            self.assertEqual(port_blocks.render_locked_boolean_variants(old_rust, previous, updated), expected)
            self.assertTrue(expected.startswith(old_rust))
            suffix = expected[len(old_rust):].decode()
            self.assertEqual(re.findall(r'"(active=[^"]+)"', suffix), [
                "active=true,waterlogged=false", "active=true,waterlogged=true",
                "active=false,waterlogged=false", "active=false,waterlogged=true"])
            self.assertEqual(re.findall(r'"(big=[^"]+)"', suffix), [
                f"big={big},sat_in={sit},waterlogged={wet}"
                for big in ("false", "true") for sit in ("false", "true") for wet in ("false", "true")])
            self.assertIn("[LEGACY_ACTIVE, LEGACY_WATERLOGGED]", suffix)
            self.assertIn("[!LEGACY_ACTIVE, !LEGACY_WATERLOGGED]", suffix)
            self.assertIn("usize::from(values[0] != LEGACY_ACTIVE) << 1", suffix)
            self.assertIn("usize::from(values[1] != LEGACY_WATERLOGGED)", suffix)
            self.assertNotIn("stool_native_selector", suffix)
            for invalid in ({}, {"bell": "rows"}, {"unknown": "rows"}, {"legacy": "select"},
                            {"legacy": True}):
                with self.assertRaises(ValueError):
                    port_blocks.render_locked_boolean_variants(old_rust, previous,
                                                              dict(previous, native_boolean_variants=invalid))
            changed_binding = dict(previous["bindings"]["legacy"], properties=["waterlogged", "active"])
            with self.assertRaisesRegex(ValueError, "only add"):
                port_blocks.render_locked_boolean_variants(old_rust, previous, dict(
                    updated, bindings={**previous["bindings"], "legacy": changed_binding}))
            for false_proof in (old_rust.replace(b"const LEGACY_ACTIVE: bool", b"const LEGACY_ACTIVE: u8"),
                                old_rust + b"pub(crate) const LEGACY_ACTIVE: bool = true;\n"):
                with self.assertRaisesRegex(ValueError, "retained boolean declaration"):
                    port_blocks.render_locked_boolean_variants(false_proof, previous, updated)
            with self.assertRaises(ValueError):
                port_blocks.render_locked_boolean_variants(expected, previous, updated)

            revision = commit("protected original complete defaults")
            git("update-ref", "refs/remotes/origin/main", revision)
            rule.write_bytes(raw(updated))
            commit("reviewed native variant selection")
            render = port_modules.render_locked_boolean_variants
            entries = [{"port": str(port)}]
            maps.write_bytes(old_maps + b"\n")
            with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                render(entries, revision, write=True)
            maps.write_bytes(old_maps)
            output.write_bytes(old_rust + b"\n")
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                render(entries, revision, write=True)
            output.write_bytes(old_rust)
            rule.write_bytes(raw(updated) + b"\n")
            with self.assertRaisesRegex(ValueError, "exact current HEAD tracked rule"):
                render(entries, revision, write=True)
            rule.write_bytes(raw(updated))
            self.assertEqual(lock.read_bytes(), old_lock)
            with self.assertRaisesRegex(ValueError, "port-only"):
                render([dict(entries[0], jar=str(jar))], revision)
            manifest = root / "manifest.json"
            manifest.write_bytes(raw(entries))
            command = ["--render-locked-boolean-variants", str(manifest), "--prior-commit", revision, "--json"]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(command), 1)
            receipt = json.loads(preview.getvalue())
            self.assertFalse(receipt["fresh_archive_verified"])
            self.assertEqual(receipt["ports"][0]["changes"], [port_blocks.BLOCK_DEFAULTS, port_modules.LOCK])
            with redirect_stdout(io.StringIO()) as applied:
                self.assertEqual(port_batch.main(command + ["--write"]), 0)
            self.assertEqual(json.loads(applied.getvalue()), receipt)
            with redirect_stdout(io.StringIO()) as clean:
                self.assertEqual(port_batch.main(command), 0)
            self.assertEqual(json.loads(clean.getvalue())["ports"][0]["changes"], [])
            self.assertEqual(output.read_bytes(), expected)
            self.assertEqual(maps.read_bytes(), old_maps)
            current = json.loads(lock.read_bytes())
            selected_record = current["modules"].pop("block_defaults")
            old_record["modules"].pop("block_defaults")
            self.assertEqual(current, old_record)
            self.assertEqual(selected_record["sha256"], hashlib.sha256(expected).hexdigest())
            self.assertEqual(selected_record["rules"], {rule.name: hashlib.sha256(raw(updated)).hexdigest()})
            self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])

            retained = commit("qualified native variant output")
            oven = dict(owner="trial/LegacyOven", field="COOKSTATE", property="cookstate", origin="literal", count=3)
            after = dict(updated, domains={"oven": oven})
            rule.write_bytes(raw(dict(after, native_boolean_variants={"stool": "rows"})))
            with self.assertRaisesRegex(ValueError, "extend only primary"):
                port_modules.refresh([entry], extend_block_defaults=retained, write=True, explicit=True)
            rule.write_bytes(raw(after))
            port_modules.refresh([entry], extend_block_defaults=retained, write=True, explicit=True)
            complete, _ = port_blocks.block_defaults_module(jar, after, digest)
            self.assertEqual(output.read_bytes(), complete)
            self.assertTrue(complete.endswith(expected[len(old_rust):]))

    def test_refuse_hidden_declared_or_conditional_or_overwritten_defaults(self):
        jar = self.fixture()
        parent = "net/minecraft/world/level/block/Block"
        digest = Release(jar).sha256
        for name, descriptor, reason in (
                ("Missing", "()V", "complete declared state"),
                ("WrongIdentity", "()V", "complete declared state"),
                ("OverrideTail", "()V", "tail after default state"),
                ("WrongName", "()V", "changed block-default property domain"),
                ("Computed", "(Z)V", "nonliteral"),
                ("Conditional", "(Z)V", "conditional or unreachable")):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                port_blocks.block_defaults_module(jar, {"bindings": {
                    "bad": self.policy(name, parent, ["waterlogged"], descriptor)}}, digest)

    def test_three_port_integer_domains_distinguish_literal_legacy_and_vanilla_power(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        def domain(owner, field, name, count, origin="literal"):
            return dict(owner="trial/" + owner, field=field, property=name, origin=origin, count=count)
        policy = {"bindings": {
            "oven": self.policy("LegacyOven", "net/minecraft/world/level/block/Block", ["cookstate"]),
        }, "domains": {
            "oven_cookstate": domain("LegacyOven", "COOKSTATE", "cookstate", 3),
            "switch_level": domain("Threshold", "LEVEL", "level", 6),
            "watcher_power": domain("Watcher", "POWER", "power", 16, "vanilla_power"),
        }}
        output, selected = port_blocks.block_defaults_module(jar, policy, digest)
        self.assertEqual(selected["oven"]["properties"], {"cookstate": "0"})
        self.assertEqual(selected["watcher_power"]["origin"], "vanilla_power")
        self.assertEqual(selected["switch_level"]["maximum"], 5)
        self.assertEqual(selected["oven_cookstate"]["maximum"], 2)
        for name, count in (("OVEN_COOKSTATE", 3), ("SWITCH_LEVEL", 6), ("WATCHER_POWER", 16)):
            self.assertIn(f"const {name}: std::ops::RangeInclusive<u8> = 0..={count - 1};".encode(), output)
        for rule, reason in (
                (domain("ComputedRange", "LEVEL", "level", 6), "unproved static block property initializer"),
                (domain("ChangedRange", "LEVEL", "level", 6), "review released integer property range"),
                (domain("AbsentDomain", "LEVEL", "level", 6), "missing or ambiguous direct integer property"),
                (domain("Watcher", "POWER", "power", 16), "review changed integer property factory")):
            with self.subTest(rule=rule), self.assertRaisesRegex(ValueError, reason):
                port_blocks.block_defaults_module(jar, {"domains": {"bad": rule}}, digest)

    def enum_policy(self):
        def domain(owner, field, name, enum, variants, serializer, aliases=None):
            result = dict(owner="trial/" + owner, field=field, property=name, enum="trial/" + enum,
                          variants=variants, serialization=serializer)
            if aliases is not None:
                result["aliases"] = aliases
            return result
        return {
            "tube_type": domain("TubeEnum", "TYPE", "type", "TubeEnum$Kind", ["STRAIGHT", "TURN", "ELBOW"], "literal_field"),
            "randomizer_power": domain("RandomEnum", "POWERED", "powered", "RandomEnum$Power", ["OFF", "LEFT", "RIGHT"], "locale_root"),
            "whistle_size": domain("WhistleEnum", "SIZE", "size", "WhistleEnum$Size", ["SMALL", "MEDIUM", "LARGE"], "catnip_root",
                                   aliases=[{"owner": "trial/ExtensionEnum", "field": "SIZE"}]),
            "extension_shape": domain("ExtensionEnum", "SHAPE", "shape", "ExtensionEnum$Shape",
                                      ["SINGLE", "DOUBLE", "DOUBLE_CONNECTED"], "catnip_root"),
        }

    def test_three_port_enum_domains_keep_exact_serialized_names_and_nested_helper_authority(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        policy = {"bindings": {"oven": self.policy("LegacyOven", "net/minecraft/world/level/block/Block", ["cookstate"])},
                  "domains": {"switch_level": dict(owner="trial/Threshold", field="LEVEL", property="level",
                                                   origin="literal", count=6)},
                  "enums": self.enum_policy()}
        output, proof = port_blocks.block_defaults_module(jar, policy, digest)
        self.assertEqual(proof["oven"]["properties"], {"cookstate": "0"})
        self.assertEqual(proof["switch_level"]["maximum"], 5)
        self.assertEqual(proof["tube_type"]["variants"], {"STRAIGHT": "straight", "TURN": "turn", "ELBOW": "elbow"})
        self.assertEqual(proof["randomizer_power"]["variants"], {"OFF": "off", "LEFT": "left", "RIGHT": "right"})
        self.assertEqual(proof["whistle_size"]["variants"], {"SMALL": "small", "MEDIUM": "medium", "LARGE": "large"})
        self.assertEqual(proof["extension_shape"]["variants"]["DOUBLE_CONNECTED"], "double_connected")
        self.assertIn(b'const EXTENSION_SHAPE: [&str; 3] = ["single", "double", "double_connected"];', output)
        self.assertIn(b'const RANDOMIZER_POWER: [&str; 3] = ["off", "left", "right"];', output)
        wrong = self.fixture(wrong_catnip=True)
        with self.assertRaisesRegex(ValueError, "unproved embedded Catnip enum serialization"):
            port_blocks.block_defaults_module(wrong, policy, Release(wrong).sha256)

    def test_native_domain_fragments_preserve_proved_enum_and_integer_values(self):
        jar = self.fixture()
        archive_pin = hashlib.sha256(jar.read_bytes()).hexdigest()
        previous = {
            "archive": {"file": jar.name, "sha256": archive_pin},
            "bindings": {
                "legacy": dict(self.policy("Legacy", "net/minecraft/world/level/block/BaseEntityBlock",
                                           ["active", "waterlogged"]), boolean_constants=True),
            },
            "native_boolean_variants": {"legacy": "rows_and_selector"},
            "domains": {"switch_level": dict(owner="trial/Threshold", field="LEVEL", property="level",
                                             origin="literal", count=6)},
            "enums": self.enum_policy(),
        }
        updated = dict(previous, native_domain_fragments=["tube_type", "switch_level", "whistle_size"])
        old_rust, old_proof = port_blocks.block_defaults_module(jar, previous, archive_pin)
        expected, proof = port_blocks.block_defaults_module(jar, updated, archive_pin)
        self.assertEqual(proof, old_proof)
        self.assertTrue(expected.startswith(old_rust))
        retain = port_blocks.render_locked_domain_fragments
        self.assertEqual(retain(old_rust, previous, updated), expected)
        suffix = expected[len(old_rust):].decode()
        self.assertEqual(re.findall(r'"(level=[^"]+)"', suffix), [f"level={i}" for i in range(6)])
        self.assertEqual(re.findall(r'"(type=[^"]+)"', suffix),
                         ["type=straight", "type=turn", "type=elbow"])
        self.assertEqual(re.findall(r'"(size=[^"]+)"', suffix),
                         ["size=small", "size=medium", "size=large"])
        self.assertNotIn("EXTENSION_SHAPE_NATIVE_PROPERTIES", suffix)
        for invalid in ([], ["unknown"], ["legacy"], ["tube_type", "tube_type"], [True], "tube_type"):
            with self.assertRaises(ValueError):
                retain(old_rust, previous, dict(previous, native_domain_fragments=invalid))
        for changed in (
                dict(updated, archive={"file": jar.name, "sha256": "0" * 64}),
                dict(updated, native_boolean_variants={"legacy": "rows"}),
                dict(updated, bindings={"legacy": dict(previous["bindings"]["legacy"], boolean_constants=1)}),
                dict(updated, domains={"switch_level": dict(previous["domains"]["switch_level"], count=6.0)}),
                dict(updated, domains={"switch_level": dict(previous["domains"]["switch_level"], count=7)}),
                dict(updated, enums={**previous["enums"], "tube_type": dict(
                    previous["enums"]["tube_type"], property="different")})):
            with self.assertRaisesRegex(ValueError, "only add"):
                retain(old_rust, previous, changed)
        for wrong in (
                old_rust.replace(b'const SWITCH_LEVEL: std::ops::RangeInclusive<u8> = 0..=5;',
                                 b'const SWITCH_LEVEL: std::ops::RangeInclusive<u8> = 0..=4;'),
                old_rust.replace(b'"straight", "turn", "elbow"', b'"straight", "straight", "elbow"'),
                old_rust.replace(b'"straight", "turn", "elbow"', b'"straight","turn","elbow"'),
                expected):
            self.assertNotEqual(wrong, old_rust)
            with self.assertRaises(ValueError):
                retain(wrong, previous, updated)

        # A protected previous module may be bound to an explicitly reviewed
        # alternate archive. Keep the primary package pin separate, unchanged,
        # and do not extract either archive when rendering the locked fragments.
        root = (self.root / "domain-fragment-repo").resolve()
        port = root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\nversion="0.1.0"\n', encoding="utf-8")
        primary = root / "primary.jar"
        with zipfile.ZipFile(primary, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"primary"}')
        primary_pin = hashlib.sha256(primary.read_bytes()).hexdigest()
        self.assertNotEqual(primary_pin, archive_pin)
        rule = port / "block_defaults-rules.json"
        output = port / port_blocks.BLOCK_DEFAULTS
        lock = port / port_modules.LOCK

        def raw(value):
            return (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        rule.write_bytes(raw(previous))
        output.write_bytes(old_rust)
        old_record = {"format": 1, "mods": ["trial"], "package": "trial", "sha256": primary_pin,
                      "modules": {"block_defaults": {"path": port_blocks.BLOCK_DEFAULTS,
                                  "sha256": hashlib.sha256(old_rust).hexdigest(),
                                  "rules": {rule.name: hashlib.sha256(rule.read_bytes()).hexdigest()}}}}
        old_lock = raw(old_record)
        lock.write_bytes(old_lock)
        git("init", "-q")
        revision = commit("protected exact prior domain module")
        git("update-ref", "refs/remotes/origin/main", revision)
        rule.write_bytes(raw(updated))
        commit("reviewed property fragment selection")
        entries = [{"port": str(port)}]
        with patch.object(port_modules, "ROOT", root):
            output.write_bytes(old_rust + b"\n")
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                port_modules.render_locked_domain_fragments(entries, revision, write=True)
            output.write_bytes(old_rust)
            self.assertEqual(lock.read_bytes(), old_lock)
            manifest = root / "manifest.json"
            manifest.write_bytes(raw(entries))
            command = ["--render-locked-domain-fragments", str(manifest),
                       "--prior-commit", revision, "--json"]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(command), 1)
            receipt = json.loads(preview.getvalue())
            self.assertFalse(receipt["fresh_archive_verified"])
            self.assertEqual(receipt["ports"][0]["retained_domain_archive"], previous["archive"])
            self.assertEqual(receipt["ports"][0]["primary_sha256"], primary_pin)
            self.assertEqual(receipt["ports"][0]["changes"], [port_blocks.BLOCK_DEFAULTS, port_modules.LOCK])
            with redirect_stdout(io.StringIO()) as applied:
                self.assertEqual(port_batch.main(command + ["--write"]), 0)
            self.assertEqual(json.loads(applied.getvalue()), receipt)
            with redirect_stdout(io.StringIO()) as clean:
                self.assertEqual(port_batch.main(command), 0)
            self.assertEqual(json.loads(clean.getvalue())["ports"][0]["changes"], [])
            self.assertEqual(output.read_bytes(), expected)
            record = json.loads(lock.read_bytes())
            self.assertEqual(record["sha256"], primary_pin)
            self.assertEqual(record["modules"]["block_defaults"]["sha256"], hashlib.sha256(expected).hexdigest())

    def test_generic_property_erasure_still_requires_exact_unfiltered_enum_factory(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        slope = dict(owner="trial/GenericBelt", field="SLOPE", property="slope",
                     enum="trial/GenericBelt$Slope", serialization="catnip_root",
                     variants=["HORIZONTAL", "UPWARD", "DOWNWARD", "VERTICAL", "SIDEWAYS"])
        part = dict(owner="trial/GenericBelt", field="PART", property="part",
                    enum="trial/GenericBelt$Part", serialization="catnip_root",
                    variants=["START", "MIDDLE", "END", "PULLEY"])
        size = dict(self.enum_policy()["whistle_size"],
                    aliases=[{"owner": "trial/GenericAlias", "field": "SIZE"}])
        output, proof = port_blocks.block_defaults_module(
            jar, {"enums": {"belt_slope": slope, "belt_part": part, "size": size}}, digest)
        self.assertEqual(proof["belt_slope"]["variants"]["UPWARD"], "upward")
        self.assertIn(b'const BELT_PART: [&str; 4] = ["start", "middle", "end", "pulley"];', output)
        self.assertIn(b'const BELT_SLOPE: [&str; 5] =\n'
                      b'    ["horizontal", "upward", "downward", "vertical", "sideways"];', output)
        for owner, reason in (
                ("GenericFiltered", "unproved complete enum property factory"),
                ("GenericWrong", "unproved complete enum property factory"),
                ("GenericMutable", "enum property is not a static final field")):
            with self.subTest(owner=owner), self.assertRaisesRegex(ValueError, reason):
                port_blocks.block_defaults_module(jar, {"enums": {"bad": dict(slope, owner="trial/" + owner)}}, digest)

    def test_opaque_vanilla_direction_is_confined_to_exact_literal_enum_constructor(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        rule = dict(owner="trial/VerticalEnum", field="VERTICAL_FACING", property="vertical_facing",
                    enum="trial/VerticalFacing", serialization="literal_field",
                    variants=["NO", "UP", "DOWN"], opaque_directions={"NO": "NORTH", "UP": "UP", "DOWN": "DOWN"})
        output, proof = port_blocks.block_defaults_module(jar, {"enums": {"limited_vertical": rule}}, digest)
        self.assertEqual(proof["limited_vertical"]["variants"], {"NO": "no", "UP": "up", "DOWN": "down"})
        self.assertEqual(proof["limited_vertical"]["opaque_directions"], rule["opaque_directions"])
        self.assertIn(b'const LIMITED_VERTICAL: [&str; 3] = ["no", "up", "down"];', output)
        without = dict(rule)
        without.pop("opaque_directions")
        for bad, reason in (
                (without, "unresolved registry field"),
                (dict(rule, opaque_directions={"NO": "SOUTH", "UP": "UP", "DOWN": "DOWN"}),
                 "unproved literal direction enum operands"),
                (dict(rule, owner="trial/ComputedVerticalEnum", enum="trial/ComputedFacing"),
                 "unproved literal direction enum constructor"),
                (dict(rule, serialization="locale_root"), "invalid reviewed block enum-domain binding")):
            with self.subTest(rule=bad), self.assertRaisesRegex(ValueError, reason):
                port_blocks.block_defaults_module(jar, {"enums": {"bad": bad}}, digest)
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / "net/minecraft/core/Direction.class", "net/minecraft/core/Direction.class")
        with self.assertRaisesRegex(ValueError, "release shadows reviewed opaque vanilla direction"):
            port_blocks.block_defaults_module(jar, {"enums": {"bad": rule}}, Release(jar).sha256)

    def test_additive_block_default_extension_reproduces_previous_git_rule_and_locked_output(self):
        jar = self.fixture()
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
        digest = Release(jar).sha256
        root = (self.root / "repo").resolve()
        port = root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf-8")
        rule = port / "block_defaults-rules.json"
        output = port / port_blocks.BLOCK_DEFAULTS
        record = port / port_modules.LOCK
        oven = dict(owner="trial/LegacyOven", field="COOKSTATE", property="cookstate", origin="literal", count=3)
        switch = dict(owner="trial/Threshold", field="LEVEL", property="level", origin="literal", count=6)
        previous = {"domains": {"oven": oven}}
        updated = {"domains": {"oven": oven, "switch": switch}}
        def policy(value):
            rule.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")
        policy(previous)
        previous_output, _ = port_blocks.block_defaults_module(jar, previous, digest)
        output.write_bytes(previous_output)
        entry = dict(port=str(port), jar=str(jar))
        port_modules.refresh([entry], ("block_defaults",), write=True, explicit=True)
        previous_lock = record.read_bytes()
        for args in (["init", "-q"], ["add", "mods"],
                     ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                      "commit", "-qm", "reviewed previous block defaults"]):
            subprocess.run(["git", *args], cwd=root, check=True)
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
        with patch.object(port_modules, "ROOT", root):
            policy({**updated, "archive": {"file": "unreviewed.jar", "sha256": "f" * 64}})
            with (patch.object(port_blocks, "block_defaults_module") as render,
                  self.assertRaisesRegex(ValueError, "extend only primary")):
                port_modules.refresh([entry], extend_block_defaults=revision, write=True, explicit=True)
            render.assert_not_called()
            policy({"domains": {"switch": switch}})
            with self.assertRaisesRegex(ValueError, "cannot edit or retire"):
                port_modules.refresh([entry], extend_block_defaults=revision, write=True, explicit=True)
            self.assertEqual(output.read_bytes(), previous_output)
            self.assertEqual(record.read_bytes(), previous_lock)

            policy(updated)
            subprocess.run(["git", "add", str(rule)], cwd=root, check=True)
            subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                            "commit", "-qm", "different tracked rule"], cwd=root, check=True)
            changed_revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
            with self.assertRaisesRegex(ValueError, "exact locked rules"):
                port_modules.refresh([entry], extend_block_defaults=changed_revision, write=True, explicit=True)
            output.write_bytes(previous_output + b"// local edit\n")
            with self.assertRaisesRegex(ValueError, "cannot reproduce exact previous"):
                port_modules.refresh([entry], extend_block_defaults=revision, write=True, explicit=True)
            self.assertEqual(record.read_bytes(), previous_lock)
            output.write_bytes(previous_output)

            args = [str(jar), "--port-dir", str(port), "--modules", "--json",
                    "--extend-block-defaults", revision]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(args), 1)
            self.assertEqual(set(json.loads(preview.getvalue())[0]["changes"]),
                             {port_blocks.BLOCK_DEFAULTS, port_modules.LOCK})
            self.assertEqual(output.read_bytes(), previous_output)
            self.assertEqual(record.read_bytes(), previous_lock)
            with redirect_stdout(io.StringIO()):
                self.assertEqual(port_batch.main([*args, "--write"]), 0)
                self.assertEqual(port_batch.main([str(jar), "--port-dir", str(port), "--modules", "--json"]), 0)
            expected, _ = port_blocks.block_defaults_module(jar, updated, digest)
            self.assertEqual(output.read_bytes(), expected)
            self.assertEqual(json.loads(record.read_bytes())["sha256"], digest)

    def test_refuse_filtered_enum_ambient_locale_reordered_or_foreign_alias(self):
        jar = self.fixture()
        digest = Release(jar).sha256
        policy = self.enum_policy()
        for rule, reason in (
                (dict(policy["randomizer_power"], owner="trial/FilteredEnum"), "unproved complete enum property factory"),
                (dict(policy["randomizer_power"], owner="trial/AmbientEnum", enum="trial/AmbientEnum$Power"), "exact ROOT locale"),
                (dict(policy["randomizer_power"], variants=["LEFT", "OFF", "RIGHT"]), "review enum binding or order"),
                (dict(policy["whistle_size"], aliases=[{"owner": "trial/ExtensionEnum", "field": "SHAPE"}]), "unproved shared enum property alias")):
            with self.subTest(rule=rule), self.assertRaisesRegex(ValueError, reason):
                port_blocks.block_defaults_module(jar, {"enums": {"bad": rule}}, digest)



class InitialModuleProof(JavaFixture):
    def port(self, name):
        port = self.root / name
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "trial"\nversion = "0.1.0"\n', encoding="utf-8")
        return port

    def machine_source(self):
        jar = self.root / "primary-machine.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            archive.writestr("data/trial/recipe/charging.json", '{"type":"trial:charge"}')
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def machine_policy(self, port):
        rules = dict(rust_module="charging", book="Book", loader="items",
                     return_generation=True, types=["trial:charge"])
        (port / "machine-rules.json").write_text(json.dumps(rules), encoding="utf-8")
        return rules

    def test_actual_machine_initial_cli_requires_pin_and_keeps_receipt_separate(self):
        port = self.port("initial-machine")
        jar, digest = self.machine_source()
        rule = self.machine_policy(port)
        output = port / port_recipes.MACHINE_MODULE
        args = [str(jar), "--port-dir", str(port), "--initial-modules", "machine"]
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            for flags in (["--write"], ["--source-sha256", "0" * 64, "--write"]):
                with self.assertRaises(SystemExit) as refused:
                    port_batch.main([*args, *flags])
                self.assertEqual(refused.exception.code, 2)
            self.assertEqual(port_batch.main([*args, "--source-sha256", digest]), 1)
        self.assertFalse(output.exists())
        self.assertFalse((port / "module-lock.json").exists())
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_batch.main([*args, "--source-sha256", digest, "--write"]), 0)
            self.assertEqual(port_batch.main([*args, "--source-sha256", digest]), 0)
        expected = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(Release(jar), rule))
        self.assertEqual(output.read_bytes(), expected)
        self.assertFalse((port / "module-lock.json").exists())
        port_modules.refresh([dict(port=str(port), jar=str(jar))],
                             adopt=("machine",), write=True, explicit=True)
        lock = port / "module-lock.json"
        recorded = lock.read_bytes()
        with self.assertRaisesRegex(ValueError, "already adopted"):
            port_modules.initial_modules(port, jar, ["machine"], write=True)
        self.assertEqual(lock.read_bytes(), recorded)
        self.assertEqual(output.read_bytes(), expected)

    def test_initial_batch_three_independent_ports_matches_serial_and_never_writes_receipts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            entries, outputs, locks = [], [], {}
            for i, name in enumerate(("pond_initial", "factory_initial", "network_initial"), 1):
                port = root / "mods" / name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
                (port / "src/lib.rs").write_text("// handwritten port\n")
                jar = root / f"{name}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("fabric.mod.json", json.dumps(dict(id=name, version="1")))
                    archive.writestr(f"data/{name}/tags/item/woods.json", json.dumps({"values": [name + ":oak"]}))
                    archive.writestr("data/" + port_item_maps.FUEL, json.dumps({
                        "values": {"#" + name + ":woods": {"burn_time": i * 100}}, "remove": []}))
                    archive.writestr(f"assets/{name}/blockstates/oak.json", "{}")
                    archive.writestr(f"data/{name}/recipe/charging/single.json",
                                     json.dumps(dict(type=name + ":charging", energy=i * 50)))
                pin = hashlib.sha256(jar.read_bytes()).hexdigest()
                (port / "maps-rules.json").write_text(json.dumps(dict(namespace=name, tags=[name + ":woods"])))
                port_modules.initial_modules(port, jar, ["maps"], expected=pin, write=True)
                port_modules.refresh([dict(port=str(port), jar=str(jar))], ["maps"], explicit=True, write=True)
                locks[port / port_modules.LOCK] = (port / port_modules.LOCK).read_bytes()
                (port / "machine-rules.json").write_text(json.dumps(dict(
                    rust_module="charging", book="Book", loader="items",
                    return_generation=True, types=[name + ":charging"])))
                entries.append(dict(port=str(port), jar=str(jar), sha256=pin))
                outputs.append(port / port_recipes.MACHINE_MODULE)

            def tree():
                return {path: path.read_bytes() for path in (root / "mods").rglob("*") if path.is_file()}

            baseline = tree()
            manifest = root / "initial.json"
            manifest.write_text(json.dumps(entries))
            real_pool = port_modules.ProcessPoolExecutor
            reports = []
            with patch.object(port_modules, "ROOT", root):
                for jobs in (1, 3):
                    with (patch.object(port_modules, "ProcessPoolExecutor", wraps=real_pool) as pool,
                          redirect_stdout(io.StringIO()) as report):
                        self.assertEqual(port_batch.main([str(manifest), "--initial-modules", "machine",
                                                         "--json", "-j", str(jobs)]), 1)
                        self.assertEqual(pool.call_count, int(jobs == 3))
                        reports.append(json.loads(report.getvalue()))
                self.assertEqual(*reports)
                self.assertTrue(all(row["changes"] == [port_recipes.MACHINE_MODULE]
                                    and not row["receipt_written"] for row in reports[0]))
                self.assertEqual(tree(), baseline)

                with patch.object(port_modules, "write_files", wraps=port_modules.write_files) as publish:
                    self.assertEqual(port_modules.initial_batch(entries, ["machine"], write=True), reports[0])
                publish.assert_called_once()
                self.assertTrue(publish.call_args.kwargs["missing_only"])
                actual = tree()
                self.assertEqual({path: actual[path] for path in locks}, locks)
                self.assertEqual(set(actual) - set(baseline), set(outputs))
                for row, path in zip(reports[0], outputs, strict=True):
                    self.assertEqual(row["generated_sha256"],
                                     {port_recipes.MACHINE_MODULE: hashlib.sha256(actual[path]).hexdigest()})
                for path in outputs:
                    path.unlink()

                # The final worker's changed local output or release pin is
                # never permitted to publish the first two generated images.
                outputs[-1].write_bytes(b"// unreviewed local edit")
                held = tree()
                with (patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "refuses local edits")):
                    port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                self.assertEqual(tree(), held)
                outputs[-1].unlink()
                wrong = [*entries[:-1], {**entries[-1], "sha256": "0" * 64}]
                with (patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "explicit pin")):
                    port_modules.initial_batch(wrong, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                self.assertEqual(tree(), baseline)

                # Real parent observation includes the unchanged existing
                # receipt and exact policy bytes. A late file/source edit is
                # rejected after all workers, before any parent publication.
                prepare = port_modules._initial_prepared
                policy = Path(entries[-1]["port"]) / "machine-rules.json"
                original_policy = policy.read_bytes()
                jar = Path(entries[-1]["jar"])
                original_jar = jar.read_bytes()
                source_plan = port_modules._source_plan

                def changed_admission(*args, **kwargs):
                    plan = source_plan(*args, **kwargs)
                    policy.write_bytes(original_policy + b" ")
                    return plan

                with (patch.object(port_modules, "_source_plan", side_effect=changed_admission),
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "inputs changed during admission")):
                    port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                policy.write_bytes(original_policy)

                def changed_policy(*args):
                    yield from prepare(*args)
                    policy.write_bytes(original_policy + b" ")

                with (patch.object(port_modules, "_initial_prepared", side_effect=changed_policy),
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "inputs changed")):
                    port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                policy.write_bytes(original_policy)

                def changed_source(*args):
                    yield from prepare(*args)
                    jar.write_bytes(original_jar + b" ")

                with (patch.object(port_modules, "_initial_prepared", side_effect=changed_source),
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "release changed during analysis")):
                    port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                jar.write_bytes(original_jar)
                self.assertEqual(tree(), baseline)

                with (patch.object(port_modules, "write_files", wraps=port_modules.write_files) as publish,
                      redirect_stdout(io.StringIO()) as report):
                    self.assertEqual(port_batch.main([str(manifest), "--initial-modules", "machine",
                                                     "--json", "-j", "3", "--write"]), 0)
                publish.assert_called_once()
                self.assertEqual(reports[0], json.loads(report.getvalue()))
                self.assertEqual(tree(), actual)
                self.assertTrue(all(not row["changes"] for row in
                                    port_modules.initial_batch(entries, ["machine"], jobs=3)))
                line_endings = actual[outputs[0]].replace(b"\n", b"\r\n")
                self.assertNotEqual(line_endings, actual[outputs[0]])
                outputs[0].write_bytes(line_endings)
                with (patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "byte-identical generated output")):
                    port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
                publish.assert_not_called()
                outputs[0].write_bytes(actual[outputs[0]])
                for invalid in ([entries[0], entries[0]], [{**entries[0], "against": entries[0]["jar"]}],
                                [{k: v for k, v in entries[0].items() if k != "sha256"}]):
                    with self.assertRaises(ValueError):
                        port_modules.initial_batch(invalid, ["machine"], write=True)

    def test_initial_shared_archive_is_serial_and_unreviewed_families_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar = root / "shared.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"shared","version":"1"}')
                archive.writestr("data/shared/recipe/charging/single.json",
                                 '{"type":"shared:charging","energy":91}')
            pin = hashlib.sha256(jar.read_bytes()).hexdigest()
            alias = root / "shared-alias.jar"
            if os.name == "posix":
                os.link(jar, alias)
            else:
                alias = jar
            entries = []
            for i, source in enumerate((jar, alias)):
                port = root / "mods" / f"shared_{i}"
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="shared_{i}"\n')
                (port / "machine-rules.json").write_text(json.dumps(dict(
                    rust_module="charging", book="Book", loader="items", return_generation=True,
                    types=["shared:charging"])))
                entries.append(dict(port=str(port), jar=str(source), sha256=pin))
            with (patch.object(port_modules, "ROOT", root),
                  patch.object(port_modules, "ProcessPoolExecutor") as pool):
                report = port_modules.initial_batch(entries, ["machine"], jobs=3, write=True)
            pool.assert_not_called()
            self.assertTrue(all(row["changes"] == [port_recipes.MACHINE_MODULE] for row in report))
            self.assertTrue(all(not (Path(entry["port"]) / port_modules.LOCK).exists() for entry in entries))
            for family in ("egg", "entity", "layouts", "sound", "parts"):
                with (self.subTest(family=family),
                      patch.object(port_modules, "_initial_prepared") as prepared,
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "complete reviewed input closure")):
                    port_modules.initial_batch(entries, ["machine", family], jobs=3, write=True)
                prepared.assert_not_called()
                publish.assert_not_called()

    def test_actual_separate_block_default_source_initial_stage_keeps_primary_receipt(self):
        port = self.port("alternate-defaults")
        primary, primary_pin = self.machine_source()
        self.machine_policy(port)
        port_modules.initial_modules(port, primary, ["machine"], expected=primary_pin, write=True)
        port_modules.refresh([dict(port=str(port), jar=str(primary))],
                             adopt=("machine",), write=True, explicit=True)
        lock_path = port / "module-lock.json"
        before = lock_path.read_bytes()
        alternate = ReleasedBlockDefaultProof.fixture(self)
        with zipfile.ZipFile(alternate, "a") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"2"}')
        digest = hashlib.sha256(alternate.read_bytes()).hexdigest()
        rules = {"archive": {"file": alternate.name, "sha256": digest}, "bindings": {
            "legacy": ReleasedBlockDefaultProof.policy(
                self, "Legacy", "net/minecraft/world/level/block/BaseEntityBlock", ["active", "waterlogged"])
        }}
        (port / "block_defaults-rules.json").write_text(json.dumps(rules), encoding="utf-8")
        output = port / port_blocks.BLOCK_DEFAULTS
        with self.assertRaisesRegex(ValueError, "supply the exact reviewed alternate archive"):
            port_modules.initial_modules(port, primary, ["block_defaults"], write=True)
        self.assertFalse(output.exists())
        row = port_modules.initial_modules(port, alternate, ["block_defaults"], write=True)
        self.assertFalse(row["receipt_written"])
        expected, _ = port_blocks.block_defaults_module(alternate, rules, digest)
        self.assertEqual(output.read_bytes(), expected)
        self.assertEqual(lock_path.read_bytes(), before)
        port_modules.refresh([dict(port=str(port), jar=str(alternate))],
                             adopt=("block_defaults",), write=True, explicit=True)
        final = json.loads(lock_path.read_bytes())
        self.assertEqual(final["sha256"], primary_pin)
        self.assertEqual(set(final["modules"]), {"machine", "block_defaults"})

    def test_actual_scalar_initial_rejects_changed_source_policy_and_local_output(self):
        port = self.port("initial-scalar")
        ReleasedScalarComponentsProof.fixture(self)
        jar, digest = ReleasedScalarComponentsProof.source_jar(self, "initial-scalar")
        rule = ReleasedScalarComponentsProof.policy(self, "deferred", digest)
        rule.pop("sha256")
        policy = port / "scalar_components-rules.json"
        original = json.dumps(rule).encode()
        policy.write_bytes(original)
        output = port / port_factory_components.SCALAR_COMPONENT_MODULE
        actual_render = port_modules.render

        def changed_policy(analysis, names):
            result = actual_render(analysis, names)
            policy.write_bytes(original + b" ")
            return result

        with patch.object(port_modules, "render", side_effect=changed_policy):
            with self.assertRaisesRegex(ValueError, "initial module inputs changed"):
                port_modules.initial_modules(port, jar, ["scalar_components"], expected=digest, write=True)
        self.assertFalse(output.exists())
        policy.write_bytes(original)
        jar_bytes = jar.read_bytes()

        def changed_source(analysis, names):
            result = actual_render(analysis, names)
            jar.write_bytes(jar_bytes + b" ")
            return result

        with patch.object(port_modules, "render", side_effect=changed_source):
            with self.assertRaisesRegex(ValueError, "initial module release changed"):
                port_modules.initial_modules(port, jar, ["scalar_components"], expected=digest, write=True)
        self.assertFalse(output.exists())
        jar.write_bytes(jar_bytes)
        row = port_modules.initial_modules(port, jar, ["scalar_components"], expected=digest, write=True)
        self.assertFalse(row["receipt_written"])
        generated = output.read_bytes()
        output.write_bytes(generated + b"// local change\n")
        with self.assertRaisesRegex(ValueError, "refuses local edits"):
            port_modules.initial_modules(port, jar, ["scalar_components"], expected=digest, write=True)
        self.assertEqual(output.read_bytes(), generated + b"// local change\n")
        self.assertFalse((port / "module-lock.json").exists())

    def test_initial_never_overwrites_new_local_file_or_ignores_project_receipt(self):
        port = self.port("initial-races")
        jar, digest = self.machine_source()
        self.machine_policy(port)
        output = port / port_recipes.MACHINE_MODULE
        project_record = port / port_modules.port_sync.LOCK
        actual_render = port_modules.render
        actual_write = port_modules.write_files

        def changed_project(analysis, names):
            result = actual_render(analysis, names)
            project_record.write_bytes(b"another generated project receipt")
            return result

        with patch.object(port_modules, "render", side_effect=changed_project):
            with self.assertRaisesRegex(ValueError, "initial module inputs changed"):
                port_modules.initial_modules(port, jar, ["machine"], expected=digest, write=True)
        self.assertFalse(output.exists())
        self.assertEqual(project_record.read_bytes(), b"another generated project receipt")
        project_record.unlink()

        def conflicting_write(files, **options):
            output.write_bytes(b"new local file")
            return actual_write(files, **options)

        with patch.object(port_modules, "write_files", side_effect=conflicting_write):
            with self.assertRaisesRegex(ValueError, "refuses local edits"):
                port_modules.initial_modules(port, jar, ["machine"], expected=digest, write=True)
        self.assertEqual(output.read_bytes(), b"new local file")
        output.unlink()

        def identical_write(files, **options):
            output.write_bytes(files[output])
            return actual_write(files, **options)

        with patch.object(port_modules, "write_files", side_effect=identical_write):
            row = port_modules.initial_modules(port, jar, ["machine"], expected=digest, write=True)
        self.assertFalse(row["receipt_written"])
        self.assertEqual(port_modules.initial_modules(port, jar, ["machine"], expected=digest)["changes"], [])
        self.assertFalse((port / "module-lock.json").exists())


    def test_actual_initial_namespaced_outline_uses_same_plain_block_and_item_registration(self):
        port = self.port("rust-crate-alias")
        forge = "net/minecraftforge/registries/"
        self.compile_fixture({
            forge + "ForgeRegistries": """
                public class ForgeRegistries {
                    public static final Object BLOCKS = null, ITEMS = null;
                }""",
            forge + "RegistryObject": """
                public class RegistryObject<T> implements java.util.function.Supplier<T> {
                    public T get() { throw new AssertionError(); }
                }""",
            forge + "DeferredRegister": """
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(Object root, String id) { throw new AssertionError(); }
                    public RegistryObject<T> register(String id, java.util.function.Supplier<T> supplier) {
                        throw new AssertionError();
                    }
                }""",
            port_blocks.BEHAVIOUR: """
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties of() { throw new AssertionError(); }
                        public Properties strength(float hardness, float resistance) { throw new AssertionError(); }
                    }
                }""",
            port_blocks.BLOCK: """
                public class Block {
                    public Block(net.minecraft.world.level.block.state.BlockBehaviour.Properties properties) {}
                }""",
            "net/minecraft/world/item/Item": """
                public class Item { public static class Properties {} }""",
            port_blocks.BLOCK_ITEM: """
                public class BlockItem extends Item {
                    public BlockItem(net.minecraft.world.level.block.Block block, Item.Properties properties) {}
                }""",
            "trial/Items": """
                import java.util.function.Supplier;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.block.Block;
                import net.minecraftforge.registries.*;
                public class Items {
                    static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, "trial");
                    static RegistryObject<Item> linked(String name, Supplier<Block> block) {
                        return ITEMS.register(name, () -> new BlockItem(block.get(), new Item.Properties()));
                    }
                }""",
            "trial/Blocks": """
                import java.util.function.Supplier;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.minecraftforge.registries.*;
                public class Blocks {
                    static final DeferredRegister<Block> BLOCKS = DeferredRegister.create(ForgeRegistries.BLOCKS, "trial");
                    static RegistryObject<Block> linked(String name, Supplier<Block> factory) {
                        RegistryObject<Block> holder = BLOCKS.register(name, factory);
                        Items.linked(name, holder);
                        return holder;
                    }
                    static final RegistryObject<Block> STONE = linked("stone", () -> new Block(Properties.of().strength(5f, 6f)));
                }""",
        })
        jar = self.root / "outline-material.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("META-INF/mods.toml", '[[mods]]\nmodId="trial"\n')
            for owner in ("trial/Blocks", "trial/Items"):
                archive.write(self.root / (owner + ".class"), owner + ".class")
            archive.writestr("assets/trial/blockstates/stone.json", "{}")
        pin = hashlib.sha256(jar.read_bytes()).hexdigest()
        name = "full_outline_materials"
        rule = dict(source_sha256=pin, namespace="trial", kind="forge_plain", owner="trial/Blocks",
                    item_registry="trial/Items", ids=["stone"])
        (port / (name + "-rules.json")).write_text(json.dumps(rule), encoding="utf-8")
        expected = f"# Released source SHA-256: {pin}\ntrial:stone\n".encode()
        output = port / "resources/assets/trial/moddedmc/full_outline_materials.txt"
        self.assertEqual(port_blocks.full_outline_materials(jar, rule, pin), expected)
        row = port_modules.initial_modules(port, jar, [name], expected=pin, write=True)
        self.assertFalse(row["receipt_written"])
        self.assertEqual(output.read_bytes(), expected)
        self.assertFalse((port / "module-lock.json").exists())
        self.assertFalse((port / "resources/assets/rust-crate-alias").exists())
        port_modules.refresh([dict(port=str(port), jar=str(jar))], adopt=(name,), write=True, explicit=True)
        lock = port_modules.read_lock(port)
        self.assertEqual(lock["modules"][name]["path"], output.relative_to(port).as_posix())
        self.assertEqual(lock["mods"], ["trial"])


class DemandAwareModuleRefresh(unittest.TestCase):
    @staticmethod
    def lock(port, family):
        port.mkdir(parents=True)
        (port / port_modules.LOCK).write_text(json.dumps(dict(
            format=1, package="trial", mods=["trial"], sha256="a" * 64,
            modules={family: {"path": port_modules.OUTPUTS[family]}})))

    def test_mixed_refresh_partitions_current_and_recorded_release_evidence(self):
        import port_goals

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ports = [root / name for name in ("machine", "mob", "other")]
            for port, family in zip(ports, ("settings", "goal", "persisted"), strict=True):
                self.lock(port, family)
            entries = []
            for i, (port, count) in enumerate(zip(ports, (1, 2, 2), strict=True)):
                entry = dict(port=str(port))
                for j, key in enumerate(("jar", "against")[:count]):
                    jar = root / f"{i}-{j}.jar"
                    with zipfile.ZipFile(jar, "w") as archive:
                        archive.writestr("fabric.mod.json", '{"id":"trial"}')
                        archive.writestr("assets/trial/text.txt", str((i, j)))
                    entry[key] = str(jar)
                entries.append(entry)
            expected_rows = [dict(port=str(ports[1]), jar=entries[1][key]) for key in ("jar", "against")]
            captured = []

            def survey(planned):
                self.assertEqual(planned, [(row, {"goal"}) for row in expected_rows])
                return [dict(row, sha256=Release(row["jar"], normalize=False).sha256,
                             classes={}, entities={}, breeding={}) for row, _ in planned]

            def prepare(port, current, previous, *_):
                for evidence, key in ((current, "jar"), (previous, "against")):
                    if evidence is None:
                        self.assertNotIn(key, entries[ports.index(port)])
                        continue
                    self.assertEqual(evidence["port"], str(port))
                    self.assertEqual(evidence["jar"], entries[ports.index(port)][key])
                    self.assertEqual(evidence["sha256"], hashlib.sha256(Path(evidence["jar"]).read_bytes()).hexdigest())
                    self.assertEqual("classes" in evidence, port == ports[1])
                captured.append(port)
                return {}, {}, port_modules.read_lock(port)

            with (
                patch.object(port_goals, "module_rows", side_effect=survey) as behavior,
                patch.object(port_modules, "prepare", side_effect=prepare),
            ):
                out = port_modules.refresh(entries)
                self.assertEqual(captured, ports)
                self.assertEqual([row["port"] for row in out], list(map(str, ports)))
                self.assertEqual(behavior.call_count, 1)

    def test_machine_only_batch_bigger_than_raw_cache_does_not_reinflate_its_own_sources(self):
        import port_goals
        import port_jar

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            entries = []
            member = "data/demo/recipe/charging/single.json"
            policy = dict(rust_module="charging", book="Book", loader="items",
                          return_generation=True, types=["demo:charging"])
            # Seven actual independently adopted source receipts, wider than
            # the four raw-cache entries; no mock of module generation.
            for i in range(7):
                jar = root / f"machine-{i}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("fabric.mod.json", '{"id":"demo"}')
                    archive.writestr(member, '{"type":"demo:charging"}')
                    archive.writestr("assets/demo/identity.txt", str(i))
                port = root / f"port-{i}"
                output = port / port_recipes.MACHINE_MODULE
                output.parent.mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="trial{i}"\n')
                (port / "machine-rules.json").write_text(json.dumps(policy))
                release = Release(jar, normalize=False)
                output.write_bytes(port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, policy)))
                entry = dict(port=str(port), jar=str(jar))
                port_modules.refresh([entry], adopt={"machine"}, explicit=True, write=True)
                entries.append(entry)

            reads, original = [], zipfile.ZipFile.read

            def counted(archive, entry, *args, **kwargs):
                if (entry.filename if isinstance(entry, zipfile.ZipInfo) else entry) == member:
                    reads.append(str(archive.filename))
                return original(archive, entry, *args, **kwargs)

            with (
                patch.object(zipfile.ZipFile, "read", counted),
                patch.object(port_jar, "MAX_RAW_REUSE_ENTRIES", 4),
                patch.object(port_goals, "module_rows", side_effect=AssertionError("unowned behavior survey")),
            ):
                result = port_modules.refresh(entries)
            self.assertEqual([row["port"] for row in result], [row["port"] for row in entries])
            self.assertTrue(all(row["modules"] == ["machine"] and not row["changes"] for row in result))
            self.assertCountEqual(reads, [row["jar"] for row in entries])

    def test_independent_parallel_refresh_generates_the_same_three_real_port_outputs(self):
        # These are independent miniature release archives, not cached mock
        # prepare/render calls or claims about a third-party release.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            entries, outputs = [], {}
            families = (("pond_sample", "spawn"), ("factory_sample", "maps"), ("network_sample", "machine"))
            for name, family in families:
                port = root / "mods" / name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
                (port / "src/lib.rs").write_text("// handwritten port\n")
                if family == "spawn":
                    rule = {name + ":eel": {"location": "in_water", "carrier_rules": False}}
                elif family == "maps":
                    rule = dict(namespace=name, tags=[name + ":woods"])
                else:
                    rule = dict(rust_module="charging", book="Book", loader="items",
                                return_generation=True, types=[name + ":charging"])
                (port / f"{family}-rules.json").write_bytes((json.dumps(rule) + "\n").encode())
                archives = []
                for version, value in (("old", 2), ("new", 7)):
                    jar = root / f"{name}-{version}.jar"
                    with zipfile.ZipFile(jar, "w") as archive:
                        archive.writestr("fabric.mod.json", json.dumps(dict(id=name, version=version)))
                        if family == "spawn":
                            archive.writestr(f"data/{name}/worldgen/biome/lake.json", json.dumps(dict(
                                spawners=dict(water_ambient=[dict(type=name + ":eel", weight=value,
                                                                  minCount=1, maxCount=2)]))))
                        elif family == "maps":
                            archive.writestr(f"data/{name}/tags/item/woods.json",
                                             json.dumps({"values": [name + ":oak"]}))
                            archive.writestr("data/" + port_item_maps.FUEL, json.dumps({
                                "values": {"#" + name + ":woods": {"burn_time": value * 100}}, "remove": []}))
                            archive.writestr(f"assets/{name}/blockstates/oak.json", "{}")
                        else:
                            archive.writestr(f"data/{name}/recipe/charging/single.json",
                                             json.dumps(dict(type=name + ":charging", energy=value)))
                    archives.append(jar)
                old, new = archives
                port_modules.initial_modules(port, old, [family],
                                             expected=hashlib.sha256(old.read_bytes()).hexdigest(), write=True)
                port_modules.refresh([dict(port=str(port), jar=str(old))], [family], explicit=True, write=True)
                entries.append(dict(port=str(port), jar=str(new), against=str(old)))
                outputs[family] = port / port_modules.OUTPUTS[family]

            def tree():
                return {path: path.read_bytes() for path in (root / "mods").rglob("*") if path.is_file()}

            baseline = tree()
            manifest = root / "releases.json"
            manifest.write_text(json.dumps(entries))
            real_pool = port_modules.ProcessPoolExecutor
            with patch.object(port_modules, "ROOT", root):
                results = []
                for jobs in (1, 3):
                    with (patch.object(port_modules, "ProcessPoolExecutor", wraps=real_pool) as pool,
                          redirect_stdout(io.StringIO()) as report):
                        self.assertEqual(port_batch.main(
                            [str(manifest), "--modules", "--json", "-j", str(jobs)]), 1)
                        self.assertEqual(pool.call_count, int(jobs == 3))
                        if jobs == 3:
                            self.assertEqual(pool.call_args.kwargs["max_workers"], 3)
                        results.append(json.loads(report.getvalue()))
                self.assertEqual(*results)
                self.assertEqual(tree(), baseline)
                self.assertEqual(port_modules.refresh(entries, write=True), results[0])
                serial = tree()
                self.assertIn(b"weight: 7,", serial[outputs["spawn"]])
                self.assertIn(b'"factory_sample:oak", 700', serial[outputs["maps"]])
                self.assertEqual(serial[outputs["machine"]], baseline[outputs["machine"]])
                self.assertTrue(all(serial[Path(row["port"]) / port_modules.LOCK] !=
                                    baseline[Path(row["port"]) / port_modules.LOCK] for row in entries))
                for path, raw in baseline.items():
                    path.write_bytes(raw)

                # A failure in the last worker cannot publish the first two ports.
                last = outputs["machine"]
                last.write_bytes(b"// unreviewed local edit\n")
                held = tree()
                with (patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "locally edited")):
                    port_modules.refresh(entries, jobs=3, write=True)
                publish.assert_not_called()
                self.assertEqual(tree(), held)
                last.write_bytes(baseline[last])

                # The dependency admission observes exact policy bytes. A
                # line-ending-only edit still has the same normalized lock
                # digest, but must not reuse the earlier admission snapshot.
                policy_path = outputs["spawn"].parent.parent / "spawn-rules.json"
                admitted = port_modules._parallel_sources
                changed_rule = baseline[policy_path].replace(b"\n", b"\r\n")
                self.assertNotEqual(changed_rule, baseline[policy_path])
                self.assertEqual(port_modules.port_sync.digest(changed_rule),
                                 port_modules.port_sync.digest(baseline[policy_path]))
                def changed_policy(*args):
                    plan = admitted(*args)
                    policy_path.write_bytes(changed_rule)
                    return plan
                with (patch.object(port_modules, "_parallel_sources", side_effect=changed_policy),
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "policies changed during parallel evidence planning")):
                    port_modules.refresh(entries, jobs=3, write=True)
                publish.assert_not_called()
                self.assertEqual(tree(), {**baseline, policy_path: changed_rule})
                policy_path.write_bytes(baseline[policy_path])

                # Even a successfully rendered batch may not publish after a
                # local source changes, because the parent owns the final fence.
                prepare = port_modules._prepared_entries
                manual = outputs["spawn"]
                def changed(*args):
                    yield from prepare(*args)
                    manual.write_bytes(b"// concurrent manual edit\n")
                with (patch.object(port_modules, "_prepared_entries", side_effect=changed),
                      patch.object(port_modules, "write_files") as publish,
                      self.assertRaisesRegex(ValueError, "inputs changed")):
                    port_modules.refresh(entries, jobs=3, write=True)
                publish.assert_not_called()
                self.assertEqual(tree(), {**baseline, manual: b"// concurrent manual edit\n"})
                manual.write_bytes(baseline[manual])

                with patch.object(port_modules, "write_files", wraps=port_modules.write_files) as publish:
                    self.assertEqual(port_modules.refresh(entries, jobs=3, write=True), results[0])
                publish.assert_called_once()
                self.assertEqual(tree(), serial)
                self.assertTrue(all(not row["changes"] for row in
                                    port_modules.refresh([dict(port=row["port"], jar=row["jar"]) for row in entries],
                                                         jobs=3)))

    def test_parallel_admission_keeps_shared_archive_and_alternate_dependencies_serial(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            ports = [root / name for name in ("first", "second", "third")]
            entries = []
            for i, port in enumerate(ports):
                self.lock(port, "machine_owners")
                jar = root / f"source{i}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("fabric.mod.json", json.dumps(dict(id="fixture" + str(i))))
                entries.append(dict(port=str(port), jar=str(jar)))
            locks = {port: port_modules.read_lock(port) for port in ports}
            self.assertEqual(port_modules._parallel_sources(entries, locks)[0], {})
            shared = Path(entries[0]["jar"])
            repeated = [entries[0], {**entries[1], "jar": str(shared)}, entries[2]]
            self.assertIsNone(port_modules._parallel_sources(repeated, locks))
            rule = ports[1] / "machine_owners-rules.json"
            source = root / "alternate.jar"
            source.write_bytes(shared.read_bytes())
            pin = hashlib.sha256(source.read_bytes()).hexdigest()
            rule.write_text(json.dumps(dict(archive=dict(file=source.name, sha256=pin))))
            planned, observed, _ = port_modules._parallel_sources(entries, locks)
            self.assertEqual(planned, {source: pin})
            self.assertEqual(observed[ports[1]][rule], rule.read_bytes())
            rule.write_text(json.dumps(dict(archive=dict(file=shared.name, sha256=pin))))
            self.assertIsNone(port_modules._parallel_sources(entries, locks))
            rule.unlink()
            if os.name == "posix":
                alias = root / "physical-alias.jar"
                os.link(shared, alias)
                self.assertIsNone(port_modules._parallel_sources(
                    [entries[0], {**entries[1], "against": str(alias)}, entries[2]], locks))

            # Every real sibling consumer is part of the same admission:
            # partials, nested bucket provider, value-box, material and stress.
            def sibling_rules(file):
                dep = dict(jar=file, sha256=pin, classes=["library/Block"])
                return {
                    "parts": dict(namespace="fixture1", groups={"part": {"dependency": dict(
                        file=file, sha256=pin, namespace="fixture0", owner="library/Parts",
                        consumer="fixture/Renderer", methods=[["render", "()V"]])}}),
                    "fluids": dict(bucket_items=dict(member="META-INF/jarjar/library.jar", sha256=pin,
                                                    provider=file, provider_sha256=pin)),
                    "layouts": dict(value_box_library=dict(jar=file, sha256=pin), value_box_targets={"BOX": {}}),
                    "material": dict(dependency=dep),
                    "stress": dict(dependency=dep),
                }

            for family, policy in sibling_rules(source.name).items():
                with self.subTest(family=family):
                    locks[ports[1]] = {**locks[ports[1]], "modules": {family: {}}}
                    rule = ports[1] / f"{family}-rules.json"
                    rule.write_text(json.dumps(policy))
                    planned, observed, actual = port_modules._parallel_sources(entries, locks)
                    self.assertEqual(planned, {source: pin})
                    self.assertEqual(observed[ports[1]][rule], rule.read_bytes())
                    rule.write_text(json.dumps(sibling_rules(shared.name)[family]))
                    self.assertIsNone(port_modules._parallel_sources(entries, locks))
                    rule.unlink()

            # A primary matching the value-box pin is the actual provider even
            # if its declared sibling name does not exist (or differs).
            primary = Path(entries[1]["jar"])
            primary_pin = hashlib.sha256(primary.read_bytes()).hexdigest()
            locks[ports[1]] = {**locks[ports[1]], "modules": {"layouts": {}}}
            rule = ports[1] / "layouts-rules.json"
            rule.write_text(json.dumps(dict(value_box_targets={"BOX": {}},
                                           value_box_library=dict(jar="missing-sibling.jar", sha256=primary_pin))))
            planned, _, actual = port_modules._parallel_sources(entries, locks)
            self.assertEqual(planned, {primary: primary_pin})
            self.assertEqual(actual, {primary: primary_pin})

    def test_changed_lock_cannot_reuse_earlier_demand_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            port = Path(tmp) / "port"
            self.lock(port, "settings")
            jar = Path(tmp) / "source.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"trial"}')
            original = port_modules._module_evidence

            def changed(*args):
                result = original(*args)
                lock = port_modules.read_lock(port)
                lock["sha256"] = "b" * 64
                (port / port_modules.LOCK).write_text(json.dumps(lock))
                return result

            with (
                patch.object(port_modules, "_module_evidence", side_effect=changed),
                patch.object(port_modules, "prepare") as prepare,
                self.assertRaisesRegex(ValueError, "changed during module evidence planning"),
            ):
                port_modules.refresh([dict(port=str(port), jar=str(jar))])
            prepare.assert_not_called()

    def test_prepare_refuses_lock_change_after_outer_plan_check(self):
        with tempfile.TemporaryDirectory() as tmp:
            port = Path(tmp) / "port"
            self.lock(port, "settings")
            jar = Path(tmp) / "source.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"trial"}')
            original = port_modules.read_lock
            reads = 0

            def later_lock(candidate):
                nonlocal reads
                reads += 1
                if reads == 3:
                    lock = original(candidate)
                    lock["sha256"] = "b" * 64
                    (candidate / port_modules.LOCK).write_text(json.dumps(lock))
                return original(candidate)

            with (
                patch.object(port_modules, "read_lock", side_effect=later_lock),
                self.assertRaisesRegex(ValueError, "changed during module evidence planning"),
            ):
                port_modules.refresh([dict(port=str(port), jar=str(jar))])
            self.assertEqual(reads, 3)

    def test_scope_keeps_unlocked_color_consistency_guard_for_eggs_and_entities(self):
        import port_plan

        for name in ("egg", "entity"):
            with (
                self.subTest(name=name),
                patch.object(port_plan, "generated", return_value=[dict(family="colors", status="differs")]) as generate,
                self.assertRaisesRegex(ValueError, "review spawn egg colors"),
            ):
                port_modules.render({}, {name})
            self.assertEqual(generate.call_args.kwargs["families"], {name, "colors"})


class OwnerMethodIndexProof(JavaFixture):
    def test_actual_lazy_owner_selection_preserves_reviewed_handler_and_overloads(self):
        import port_layouts

        parent, owner, other = "trial/Bank", "trial/Handler", "trial/Other"
        self.compile_fixture({
            parent: "public class Bank { Bank(int slots) {} }",
            owner: """public class Handler extends Bank {
                public Handler() { super(3); }
                public int getSlotLimit(int slot) { return 16; }
                public int sample(int value) { return value; }
                public int sample(String value) { return 4; }
            }""",
            other: "public class Other { public int getSlots() { return 99; } }",
        })
        jar = self.root / "owner-index.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for cls in (parent, owner, other):
                archive.write(self.root / (cls + ".class"), cls + ".class")
        release = Release(jar, normalize=False)
        with zipfile.ZipFile(jar) as archive:
            index = port_factory_receivers.ClassIndex(archive, release.hashes, {"--tables": "<type>"})
            index.require([owner])
            methods = index.tables["--tables"]
            self.assertIsInstance(methods, port_classfile.MethodRows)
            self.assertEqual(port_layouts.fixed_handler(methods, owner, parent), dict(slots=3, limit=16))
            self.assertEqual(port_blocks.inheritance_parent(methods, owner), parent)
            values = list(port_classfile.owner_method_items(methods, owner, "sample"))
            self.assertCountEqual([key[2] for key, _ in values], ["(I)I", "(Ljava/lang/String;)I"])
            self.assertEqual(values, [(key, body) for key, body in methods.items() if key[:2] == (owner, "sample")])
            previous = methods.owner_index()
            self.assertEqual(list(port_classfile.owner_method_items(methods, other)), [])
            self.assertNotIn(other, index.loaded)  # no implicit source read
            index.require([other])
            self.assertIsNot(methods.owner_index(), previous)
            self.assertEqual(port_layouts.fixed_handler(methods, owner, parent), dict(slots=3, limit=16))
            self.assertEqual(list(port_classfile.owner_method_items(methods, owner, "sample")), values)
            self.assertEqual(len(list(port_classfile.owner_method_items(methods, other, "getSlots"))), 1)

    def test_ordered_owner_rows_refresh_after_mapping_mutation_or_optional_index_failure(self):
        a, b = ("trial/A", "over", "(I)I"), ("trial/B", "over", "()I")
        c, d = ("trial/A", "over", "(Z)I"), ("trial/A", "other", "()I")
        methods = port_classfile.MethodRows({a: [("RETURN",)], b: [], c: []})
        owner = a[0]

        def owned(table):
            actual = list(port_classfile.owner_method_items(table, owner))
            self.assertEqual(actual, [(key, body) for key, body in table.items() if key[0] == owner])
            return actual

        self.assertEqual([key for key, _ in owned(methods)], [a, c])
        first = methods.owner_index()
        methods[a] = [("IRETURN",)]
        self.assertEqual(owned(methods)[0][1], [("IRETURN",)])
        self.assertIs(methods.owner_index(), first)  # replacement does not change key authority
        methods.setdefault(d, [])
        self.assertEqual([key for key, _ in owned(methods)], [a, c, d])
        sibling = methods.copy()
        methods.pop(c)
        methods |= {c: [("ARETURN",)]}
        self.assertEqual([key for key, _ in owned(methods)], [a, d, c])
        self.assertEqual([key for key, _ in owned(sibling)], [a, c, d])
        del methods[d]
        methods.update({d: []})
        self.assertEqual([key for key, _ in owned(methods)], [a, c, d])
        methods.popitem()
        with patch.object(port_classfile.MethodRows, "owner_index", side_effect=MemoryError):
            self.assertEqual([key for key, _ in owned(methods)], [a, c])
        self.assertEqual(owned(dict(methods)), owned(methods))
        methods.clear()
        self.assertEqual(owned(methods), [])


class DenseLiteralArrayProof(JavaFixture):
    def test_actual_compiled_arrays_feed_three_existing_reviewed_extractors(self):
        import port_layouts
        import port_settings

        owner = "trial/Arrays"
        self.compile_fixture({owner: """
            public class Arrays {
                static final int[] Slots = {2, 0, 1};
                static final int[] Duplicate = {0, 0};
                static final int[] Outside = {4};
                static int[] armor() { return new int[]{1, 3, 2, 4}; }
                static Integer[] boxed() { return new Integer[]{4, 2, 1, 3}; }
                static int[] computed(int n) { return new int[]{1, n, 2, 4}; }
                static String[] names() { return new String[]{"trial:a", "trial:b"}; }
                static String[] dynamic(String n) { return new String[]{"trial:a", n}; }
            }
        """})
        jar = self.root / "array.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / (owner + ".class"), owner + ".class")
        release = Release(jar, normalize=False)
        with zipfile.ZipFile(jar) as archive:
            index = port_factory_receivers.ClassIndex(archive, release.hashes,
                {"--tables": "<type>", "--device-slots": "<type>"})
            index.require([owner])
            methods, devices = index.tables["--tables"], index.tables["--device-slots"]
        for name, descriptor, want in (("armor", "()[I", (1, 3, 2, 4)),
                                       ("boxed", "()[Ljava/lang/Integer;", (4, 2, 1, 3))):
            code = methods[owner, name, descriptor]
            values, tail = port_item_profiles.literal_armor_array(code[1:])
            self.assertEqual(values, want)
            self.assertEqual(tail, [("ARETURN",)])
            changed = code[1:]
            changed[changed.index(("INT", "0"), 3)] = ("INT", "1")
            with self.assertRaisesRegex(ValueError, "armor array operand"):
                port_item_profiles.literal_armor_array(changed)
        with self.assertRaisesRegex(ValueError, "armor array operand"):
            port_item_profiles.literal_armor_array(methods[owner, "computed", "(I)[I"][1:])
        names = methods[owner, "names", "()[Ljava/lang/String;"]
        self.assertEqual(port_settings.literal_string_array(names, 1), len(names) - 1)
        self.assertIsNone(port_settings.literal_string_array(methods[owner, "dynamic",
            "(Ljava/lang/String;)[Ljava/lang/String;"], 1))
        self.assertEqual(port_layouts.literal_slots(devices, owner, (owner, "Slots", "[I"), 4), [2, 0, 1])
        for field in ("Duplicate", "Outside"):
            with self.assertRaisesRegex(ValueError, "bounded static final slot array"):
                port_layouts.literal_slots(devices, owner, (owner, field, "[I"), 4)

    def test_record_constructors_still_require_exact_array_indices_and_scope(self):
        record, desc = "trial/Entry", "(I)V"
        rows = [("INT", "2"), ("ANEWARRAY", record)]
        for i, value in enumerate(("17", "23")):
            rows.extend([("DUP",), ("INT", str(i)), ("NEW", record), ("DUP",), ("INT", value),
                         ("INVOKESPECIAL", record, "<init>", desc), ("AASTORE",)])
        self.assertEqual(list(port_items.record_array(rows, record, desc, 1)), [[("INT", "17")], [("INT", "23")]])
        for changed in ([*rows[:3], ("INT", "1"), *rows[4:]],
                        [*rows[:-1], ("IASTORE",)], [*rows[:4], ("NEW", "trial/Other"), *rows[5:]],
                        [*rows[:-2], ("INVOKESPECIAL", record, "<init>", "(J)V"), rows[-1]]):
            with self.assertRaisesRegex(ValueError, "record constructor or array index"):
                list(port_items.record_array(changed, record, desc, 1))
        for changed in (rows[:-1], [*rows, ("RETURN",)], [("INT", "0"), *rows[1:]]):
            with self.assertRaisesRegex(ValueError, "computed or empty record array"):
                list(port_items.record_array(changed, record, desc, 1))


class StraightLineReaderProof(JavaFixture):
    def test_selected_owner_retains_release_member_bound(self):
        import port_jar

        owner = "trial/LargeOwner"
        fields = "\n".join(
            f'private static final String PAD{i} = "{chr(65 + i) * 32_000}";' for i in range(9)
        )
        self.compile_fixture({owner: "public class LargeOwner {" + fields +
                              "public static int selected() { return 7; }}"})
        body = (self.root / (owner + ".class")).read_bytes()
        self.assertGreater(len(body), port_factory_receivers.MAX_RECEIVER_CLASS)
        self.assertLess(len(body), port_jar.MAX_MEMBER)
        jar = self.root / "large-owner.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr(owner + ".class", body)
        release = Release(jar, normalize=False)
        with zipfile.ZipFile(jar) as archive:
            narrow = port_factory_receivers.ClassIndex(archive, release.hashes, {"--tables": "<type>"})
            self.assertIsNone(narrow.read_class(owner))
            selected = port_factory_receivers.ClassIndex(
                archive, release.hashes, {"--tables": "<type>"}, max_member=port_jar.MAX_MEMBER
            )
            self.assertEqual(selected.read_class(owner), body)
            selected.require([owner])
            method = selected.tables["--tables"][owner, "selected", "()I"]
            self.assertIn(("INT", "7"), method)
            self.assertEqual(method[-1], ("IRETURN",))

    def test_actual_compiled_throw_switch_and_early_return_are_not_linear_factories(self):
        import port_factories
        import port_fluids
        import port_layouts

        owner = "trial/Linear"
        self.compile_fixture({owner: """
            public class Linear {
                private int n;
                public Linear() { n = 3; }
                public Linear(boolean stop) { if (stop) return; n = 3; }
                public static int accepted() { return 3; }
                public static Object refused() { throw new IllegalStateException(); }
                public static int selected(int n) { return switch (n) { case 0 -> 3; case 1 -> 4; default -> 9; }; }
            }
        """})
        jar = self.root / "linear.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / (owner + ".class"), owner + ".class")
        release = Release(jar, normalize=False)
        with zipfile.ZipFile(jar) as archive:
            index = port_factory_receivers.ClassIndex(archive, release.hashes, {"--tables": "<type>"})
            index.require([owner])
            methods = index.tables["--tables"]
        accepted = methods[owner, "accepted", "()I"]
        refused = methods[owner, "refused", "()Ljava/lang/Object;"]
        selected = methods[owner, "selected", "(I)I"]
        self.assertIn(("ATHROW",), refused)
        self.assertTrue(any(op[0].endswith("SWITCH") for op in selected))
        from port_classfile import control_edges, control_reachable

        # This same actual compiled method has a value return. Only the
        # original typed-return callers opt in; saved-field void proof does not.
        edges = control_edges(accepted[1:], value_returns=True)
        self.assertEqual(edges, [(1,), ()])
        self.assertEqual(control_reachable(edges, 0), {0, 1})
        with self.assertRaisesRegex(ValueError, "saved-field control flow falls out of method"):
            control_edges(accepted[1:])
        self.assertEqual(control_edges(refused[1:], value_returns=True)[-1], ())
        with self.assertRaisesRegex(ValueError, "unsupported saved-field control flow"):
            control_edges(selected[1:], value_returns=True)
        for admit in (port_factories.straight, port_fluids.straight):
            self.assertTrue(admit(accepted))
            self.assertFalse(admit(refused))
            self.assertFalse(admit(selected))
        self.assertTrue(port_layouts.straight_constructor(methods[owner, "<init>", "()V"]))
        self.assertFalse(port_layouts.straight_constructor(methods[owner, "<init>", "(Z)V"]))

    def test_shared_control_flow_keeps_scope_and_operand_fences_distinct(self):
        from port_classfile import (control_edges, control_predecessors, control_reachable,
                                    linear_predecessors, owned_control_scope)

        body = [("LOAD", "0"), ("IFEQ", "4"), ("INT", "1"), ("GOTO", "5"),
                ("INT", "2"), ("IRETURN",)]
        graph = control_edges(body, value_returns=True)
        self.assertEqual(graph, [(1,), (4, 2), (3,), (5,), (5,), ()])
        predecessors = control_predecessors(graph)
        self.assertEqual(predecessors[5], {3, 4})
        self.assertEqual(predecessors[0], set())
        self.assertTrue(linear_predecessors(predecessors, 2, 4))
        self.assertFalse(linear_predecessors(predecessors, 4, 6))
        self.assertEqual(control_reachable(graph, 0, 4), {0, 1, 2, 3, 5})
        self.assertEqual(control_reachable(graph, 0), set(range(6)))

        loop = control_edges([("INT", "1"), ("IFEQ", "3"), ("GOTO", "1"), ("RETURN",)])
        self.assertEqual(control_reachable(loop, 2), {1, 2, 3})
        self.assertEqual(control_reachable(loop, 2, forward=True), {2})
        self.assertEqual(control_reachable(loop, 0, 1, forward=True), {0})
        self.assertEqual(control_reachable(loop, 0, forward=True), {0, 1, 2, 3})

        owner = "trial/Machine"
        guarded = [("LOAD", "0"), ("INVOKEVIRTUAL", owner, "active", "()Z"),
                   ("IFEQ", "4"), ("NOP",), ("RETURN",)]
        guarded_edges = control_edges(guarded)
        self.assertTrue(owned_control_scope(guarded, guarded_edges, 3, owner, "active"))
        self.assertFalse(owned_control_scope(guarded, guarded_edges, 3, owner, None))
        self.assertFalse(owned_control_scope(guarded, guarded_edges, 3, "trial/Other", "active"))
        self.assertTrue(owned_control_scope(guarded, guarded_edges, 0, owner, None))

        for body, error in (
            ([("GOTO", "9"), ("RETURN",)], "invalid saved-field branch"),
            ([("IFEQ", "0")], "saved-field control flow falls out of method"),
            ([("JSR", "1"), ("RETURN",)], "unsupported saved-field control flow"),
            ([("RET", "0"), ("RETURN",)], "unsupported saved-field control flow"),
            ([("TABLESWITCH", "2"), ("RETURN",)], "unsupported saved-field control flow"),
            ([("NOP",)], "saved-field control flow falls out of method"),
        ):
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, error):
                control_edges(body)

    def test_all_three_readers_refuse_opaque_or_unreachable_suffixes(self):
        import port_factories
        import port_fluids
        import port_layouts

        for bad in (("?",), ("CONTROL_FLOW",), ("SWITCH", "2"), ("JSR", "2"), ("RET", "1"),
                    ("ATHROW",), ("RETURN",), ("IRETURN",)):
            with self.subTest(op=bad):
                body = [("INSTANCE",), bad, ("LOAD", "0"), ("RETURN",)]
                self.assertFalse(port_factories.straight(body))
                self.assertFalse(port_fluids.straight(body))
                self.assertFalse(port_layouts.straight_constructor(body))
        self.assertTrue(port_factories.straight([("RETURN",)]))
        self.assertTrue(port_fluids.straight([("IRETURN",)]))


class NestedLibraryBatchProof(JavaFixture):
    owners = ["trial/One", "trial/Two"]
    member = "META-INF/jarjar/provider.jar"

    def library(self, *, versioned=False):
        self.compile_fixture({
            "trial/One": "public class One { public static int one() { return 7; } }",
            "trial/Two": "public class Two { public static int two() { return 9; } }",
        })
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w") as archive:
            for owner in self.owners:
                archive.write(self.root / (owner + ".class"), owner + ".class")
            if versioned:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
                archive.write(self.root / "trial/One.class", "META-INF/versions/25/trial/One.class")
        return buffer.getvalue()

    def outer(self, label, raw, *, shadow=False):
        jar = self.root / (label + ".jar")
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr(self.member, raw)
            archive.writestr("fabric.mod.json", '{"id":"trial"}')
            if shadow:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
                archive.write(self.root / "trial/One.class", "META-INF/versions/25/trial/One.class")
        return jar

    def test_two_real_compiled_classes_share_one_nested_member_and_reader(self):
        import port_items

        raw = self.library()
        jar = self.outer("group", raw)
        release = Release(jar, normalize=False)
        expected = hashlib.sha256(raw).hexdigest()
        visits, original = [], zipfile.ZipFile.read

        def counted(archive, name, *args, **kwargs):
            visits.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
            return original(archive, name, *args, **kwargs)

        with patch.object(zipfile.ZipFile, "read", counted), patch.object(
                port_items, "method_groups", wraps=port_items.method_groups) as reads:
            combined = port_items.nested_methods_many(jar, self.member, self.owners,
                                                       expected=expected, outer=release)
            self.assertEqual(visits.count(self.member), 1)
            self.assertEqual(reads.call_count, 1)
            self.assertIn(("INT", "7"), combined["trial/One", "one", "()I"])
            self.assertIn(("INT", "9"), combined["trial/Two", "two", "()I"])
            separate = {}
            for owner in self.owners:
                separate.update(port_items.nested_methods(jar, self.member, owner,
                                                          expected=expected, outer=release))
            self.assertEqual(separate, combined)
            self.assertEqual(visits.count(self.member), 3)
            self.assertEqual(reads.call_count, 3)

    def test_nested_and_outer_identity_and_effective_shadows_refused(self):
        import port_items

        raw = self.library()
        normal = self.outer("normal", raw)
        original = Release(normal, normalize=False)
        with self.assertRaisesRegex(ValueError, "outer nested library release changed"):
            port_items.nested_methods_many(normal, self.member, self.owners, outer_sha256="0" * 64)
        with self.assertRaisesRegex(ValueError, "nested library changed"):
            port_items.nested_methods_many(normal, self.member, self.owners, outer=original, expected="0" * 64)
        with zipfile.ZipFile(normal, "a") as archive:
            archive.writestr("changed.txt", "changed")
        with self.assertRaisesRegex(ValueError, "outer nested library release changed"):
            port_items.nested_methods_many(normal, self.member, self.owners, outer=original)
        shadowed = self.outer("outer-shadow", raw, shadow=True)
        with self.assertRaisesRegex(ValueError, "shadowed in outer"):
            port_items.nested_methods_many(shadowed, self.member, self.owners,
                                            outer=Release(shadowed, normalize=False))
        active = self.outer("nested-shadow", self.library(versioned=True))
        with self.assertRaisesRegex(ValueError, "version-specific nested"):
            port_items.nested_methods_many(active, self.member, self.owners,
                                            outer=Release(active, normalize=False))


class IndependentGameplayModules(unittest.TestCase):
    def test_adopt_independent_owner_without_replacing_existing_port_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            port = Path(tmp) / "trial"
            (port / "src").mkdir(parents=True)
            (port / "Cargo.toml").write_text("[package]\nname = 'trial'\n", encoding="utf-8")
            data = b'pub(crate) const FIRST: [&str; 1] = ["trial:first"];\n'
            mod = port_modules.OUTPUTS["machine_owners"]
            (port / mod).write_bytes(data)
            jar = port / "gameplay.jar"
            sha = "a" * 64
            rules = port / "machine_owners-rules.json"
            rules.write_text(json.dumps(dict(archive=dict(file=jar.name, sha256=sha))), encoding="utf-8")
            old = dict(format=1, package="trial", mods=["trial"], sha256="b" * 64,
                       modules=dict(settings=dict(path=port_modules.OUTPUTS["settings"], sha256="c" * 64)))
            record = port / port_modules.LOCK
            record.write_text(json.dumps(old), encoding="utf-8")
            current = dict(port=str(port), jar=jar, sha256=sha)

            def render(entry, names):
                self.assertEqual(names, {"machine_owners"})
                return ({**old, "sha256": sha, "modules": {"machine_owners": dict(path=mod)}},
                        {"machine_owners": data})

            with patch.object(port_modules, "render", side_effect=render):
                _, writes, lock = port_modules.prepare(port, current, None, ["machine_owners"])
                self.assertEqual(set(writes), {record})
                self.assertEqual(lock["sha256"], old["sha256"])
                self.assertEqual(lock["modules"]["settings"], old["modules"]["settings"])
                self.assertIn("machine_owners", lock["modules"])
                (port / mod).write_bytes(b"locally changed")
                with self.assertRaisesRegex(ValueError, "adoption requires an exact generated match"):
                    port_modules.prepare(port, current, None, ["machine_owners"])
            with self.assertRaises(ValueError):
                port_modules.prepare(port, {**current, "sha256": "d" * 64}, None, ["machine_owners"])


class ReleasedMachineBooks(unittest.TestCase):
    def test_two_books_share_only_stable_data_and_keep_exact_types(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "machines.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                for family in ("charge", "roll"):
                    archive.writestr(f"data/demo/recipe/{family}.json", json.dumps({"type": f"demo:{family}"}))
            release = Release(jar, normalize=False)
            charging = dict(rust_module="charging", book="Book", loader="items",
                            return_generation=True, types=["demo:charge"])
            rolling = dict(rust_module="rolling", book="Book", loader="typed_items",
                           return_generation=False, types=["demo:roll"])
            rules = dict(charging, profiles={"rolling": rolling})
            result = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, rules))
            self.assertTrue(result.startswith(port_recipes.machine_recipe_module(charging)))
            self.assertEqual(result.count(b"static CACHE: RecipeCache<Book>"), 2)
            self.assertIn(b"pub(crate) mod rolling", result)
            self.assertIn(b'demo:roll', result)
            self.assertIn(b'item_recipe_book', result)
            for invalid in (
                dict(rolling, types=["demo:unknown"]),
                dict(rolling, profiles={"recursive": rolling}),
                dict(rolling, fluid_recipes={"namespace": "demo"}),
                dict(rolling, types=["demo:roll", "demo:charge"]),
            ):
                with self.assertRaises(ValueError):
                    port_recipes.machine_recipe_policy(release, dict(charging, profiles={"rolling": invalid}))

    def test_retained_machine_results_keep_all_raw_resources_and_ordinary_regeneration(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jar = root / "machine-source.jar"
            def raw(value):
                return json.dumps(value).encode()
            def sha(value):
                return hashlib.sha256(value).hexdigest()
            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()
            def commit(message):
                git("add", "mods")
                git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
                return git("rev-parse", "HEAD")
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("META-INF/neoforge.mods.toml", '[[mods]]\nmodId="demo"\nversion="1"\n')
                for _, family, _, _ in port_recipes.MACHINE_CODECS.values():
                    namespace, name = family.split(":")
                    archive.writestr(f"data/{namespace}/recipe/{name}.json", raw({
                        "type": family, "ingredients": [{"item": "minecraft:iron_ingot"}],
                        "results": [{"id": "minecraft:gold_ingot"}],
                        "processing_time": 20, "energy": 50, "max_charge_rate": 20, "energy_needed": 50,
                    }))
                archive.writestr("data/demo/recipe/fill.json", raw({
                    "type": "create:filling",
                    "ingredients": [{"item": "minecraft:glass_bottle"},
                                    {"type": "neoforge:single", "amount": 125, "fluid": "minecraft:water"}],
                    "results": [{"id": "minecraft:potion"}],
                }))
                archive.writestr("data/demo/tags/item/woods.json", raw({"values": ["demo:oak"]}))
                archive.writestr("assets/demo/blockstates/oak.json", "{}")
                archive.writestr("data/" + port_item_maps.FUEL, raw({
                    "values": {"#demo:woods": {"burn_time": 200}}}))
            release = Release(jar, normalize=False)
            self.assertEqual(release.inline_bucket, 1000)
            # Portable Create-family siblings already have an immutable
            # collar source. It differs from their selected alias projection.
            part_policy = {"namespace": "demo", "owner": "demo/Parts",
                           "groups": {"port": {"mode": "provider", "fields": {
                               "middle": "MIDDLE", "middle_powered": "MIDDLE_POWERED", "top": "TOP"}}},
                           "collar": {"controller": "demo/Controller", "renderer": "demo/Renderer",
                                      "movement": "demo/Movement", "groups": ["port"]}}
            part_asset = raw({"port/middle": "demo:block/middle",
                              "port/middle_powered": "demo:block/on", "port/top": "demo:block/top",
                              "other": {"native": True}})
            part_path = "resources/assets/demo/moddedmc/display_parts.json"
            part_digest = port_modules.resource_digest(part_asset,
                                                        {"port/middle", "port/middle_powered", "port/top"})
            with self.assertRaisesRegex(ValueError, "unsupported retained display projection"):
                port_modules.retained_binding_resource(
                    "parts", part_path, part_asset, part_digest, {"parts-rules.json": raw(part_policy)})
            port_modules.retained_binding_resource(
                "parts", part_path, part_asset, part_digest, {"parts-rules.json": raw(part_policy)},
                allow_locked_collar=True)
            for bad in ({**part_policy["collar"], "groups": ["other"]},
                        {**part_policy["collar"], "movement": ""},
                        {**part_policy["collar"], "dependency": "unknown"}):
                with self.assertRaisesRegex(ValueError, "unsupported retained portable collar"):
                    port_modules.retained_binding_resource(
                        "parts", part_path, part_asset, part_digest,
                        {"parts-rules.json": raw(dict(part_policy, collar=bad))}, allow_locked_collar=True)
            with self.assertRaisesRegex(ValueError, "retained display projection differs"):
                port_modules.retained_binding_resource(
                    "parts", part_path, part_asset, "0" * 64,
                    {"parts-rules.json": raw(part_policy)}, allow_locked_collar=True)
            git("init", "-q")
            originals, entries = [], []
            with patch.object(port_modules, "ROOT", root):
                for codec, (loader, family, _, _) in port_recipes.MACHINE_CODECS.items():
                    port = root / "mods" / codec
                    (port / "src").mkdir(parents=True)
                    (port / "Cargo.toml").write_text(f'[package]\nname="{codec}"\n', encoding="utf-8")
                    rule = port / "machine-rules.json"
                    before = dict(rust_module="recipes", book="Book", loader=loader,
                                  return_generation=False, types=[family], codec=codec,
                                  file_policy="exclude_manual_only" if loader == "native" else "all",
                                  fluid_recipes=dict(namespace="demo", conditions="unconditional",
                                                     serializers=["create:filling"]))
                    after = dict(before, native_result_binding=True)
                    rule.write_bytes(raw(before))
                    output = port / port_modules.output_path(port, "machine")
                    lock = port / port_modules.LOCK
                    (port / "maps-rules.json").write_bytes(raw({"namespace": "demo", "tags": ["demo:woods"]}))
                    port_modules.initial_modules(port, jar, ["machine", "maps"], expected=release.sha256, write=True)
                    entry = dict(port=str(port), jar=str(jar))
                    port_modules.refresh([entry], ("machine", "maps"), write=True, explicit=True)
                    old_rust, old_lock = output.read_bytes(), lock.read_bytes()
                    expected = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, after))
                    self.assertEqual(port_recipes.render_locked_machine_result_binding(old_rust, before, after), expected)
                    self.assertTrue(expected.startswith(old_rust))
                    self.assertNotEqual(expected, old_rust)
                    suffix = expected[len(old_rust):]
                    if codec == "create_processing":
                        self.assertIn(b"impl ResultStack", suffix)
                        self.assertIn(b"self.amount.is_some()", suffix)
                        self.assertNotIn(b"self.chance", suffix)
                    elif codec == "charging":
                        self.assertIn(b"Vec<u8>, f64", suffix)
                        self.assertIn(b"1..=64", suffix)
                        self.assertIn(b"0.0..=1.0", suffix)
                        self.assertIn(b".any(|key|", suffix)
                        self.assertIn(b"    Some((\n        moddedmc_processing_results::stack_bytes(stack, count)?,\n"
                                      b"        chance,\n    ))\n", suffix)
                    else:
                        self.assertIn(b"ItemTemplate, i32, f32", suffix)
                        self.assertIn(b"1..=99", suffix)
                        self.assertIn(b"!chance.is_finite() || chance <= 0.", suffix)
                        self.assertNotIn(b".any(|key|", suffix)
                    for changed in (dict(after, native_result_binding=1), dict(after, book="Other"),
                                    dict(after, fluid_recipes={}), dict(after, types=["demo:other"])):
                        with self.assertRaises(ValueError):
                            port_recipes.render_locked_machine_result_binding(old_rust, before, changed)
                    with self.assertRaisesRegex(ValueError, "exact protected prior machine code"):
                        port_recipes.render_locked_machine_result_binding(old_rust + b"\n", before, after)
                    for bad in (dict(before, native_result_binding=False),
                                dict(before, native_result_binding="true"),
                                dict(before, profiles={"bad": {**after}})):
                        with self.assertRaises(ValueError):
                            port_recipes.machine_recipe_policy(release, bad)
                    original_record = json.loads(old_lock)
                    resources = original_record["modules"]["machine"]["resources"]
                    self.assertTrue(resources)
                    recorded = {port / name: (port / name).read_bytes()
                                for name in resources}
                    self.assertTrue(all(sha(value) == resources[path.relative_to(port).as_posix()]
                                        for path, value in recorded.items()))
                    originals.append(dict(port=port, rule=rule, output=output, lock=lock,
                                          old_rust=old_rust, old_lock=old_lock, before=before,
                                          after=after, expected=expected, resources=recorded))
                    entries.append({"port": str(port)})
                revision = commit("protected old machine output")
                git("update-ref", "refs/remotes/origin/main", revision)
                first = originals[0]
                first["rule"].write_bytes(first["rule"].read_bytes() + b"\n")
                wrong = commit("same decoded policy, changed raw prior bytes")
                for row in originals:
                    row["rule"].write_bytes(raw(row["after"]))
                commit("reviewed native result bindings")
                render = port_modules.render_locked_machine_results
                with self.assertRaisesRegex(ValueError, "protected main"):
                    render(entries, wrong, write=True)
                git("update-ref", "refs/remotes/origin/main", wrong)
                with self.assertRaisesRegex(ValueError, "locked digest"):
                    render(entries, wrong, write=True)
                git("update-ref", "refs/remotes/origin/main", revision)
                current = first["rule"].read_bytes()
                first["rule"].write_bytes(current + b"\n")
                with self.assertRaisesRegex(ValueError, "exact current HEAD tracked rule"):
                    render(entries, revision, write=True)
                first["rule"].write_bytes(current)

                last = originals[-1]
                asset, content = next(iter(last["resources"].items()))
                asset.write_bytes(content + b"\n")
                with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                    render(entries, revision, write=True)
                asset.unlink()
                with self.assertRaises(ValueError):
                    render(entries, revision, write=True)
                asset.write_bytes(content)
                if os.name != "nt":
                    copy = root / "exact-copy.json"
                    copy.write_bytes(content)
                    asset.unlink()
                    asset.symlink_to(copy)
                    with self.assertRaises(ValueError):
                        render(entries, revision, write=True)
                    asset.unlink()
                    asset.write_bytes(content)
                sibling = last["port"] / port_modules.output_path(last["port"], "maps")
                sibling_old = sibling.read_bytes()
                sibling.write_bytes(sibling_old + b"\n")
                with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                    render(entries, revision, write=True)
                sibling.write_bytes(sibling_old)
                last["output"].write_bytes(last["old_rust"] + b"\n")
                with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                    render(entries, revision, write=True)
                last["output"].write_bytes(last["old_rust"])
                for row in originals:
                    self.assertEqual(row["output"].read_bytes(), row["old_rust"])
                    self.assertEqual(row["lock"].read_bytes(), row["old_lock"])
                with self.assertRaisesRegex(ValueError, "port-only"):
                    render([dict(entries[0], jar=str(jar))], revision)
                manifest = root / "manifest.json"
                manifest.write_bytes(raw(entries))
                command = ["--render-locked-machine-results", str(manifest), "--prior-commit", revision, "--json"]
                with redirect_stdout(io.StringIO()) as preview:
                    self.assertEqual(port_batch.main(command), 1)
                receipt = json.loads(preview.getvalue())
                self.assertFalse(receipt["fresh_archive_verified"])
                self.assertEqual(len(receipt["ports"]), 3)
                expected_changes = [port_recipes.MACHINE_MODULE, port_modules.LOCK]
                for row, prior in zip(receipt["ports"], originals, strict=True):
                    self.assertFalse(row["fresh_archive_verified"])
                    self.assertEqual(row["changes"], expected_changes)
                    self.assertEqual(row["retained_machine_resources"],
                                     json.loads(prior["old_lock"])["modules"]["machine"]["resources"])
                with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    port_batch.main(command + ["--modules"])
                with redirect_stdout(io.StringIO()) as applied:
                    self.assertEqual(port_batch.main(command + ["--write"]), 0)
                self.assertEqual(json.loads(applied.getvalue()), receipt)
                with redirect_stdout(io.StringIO()) as no_change:
                    self.assertEqual(port_batch.main(command), 0)
                self.assertTrue(all(not row["changes"] for row in json.loads(no_change.getvalue())["ports"]))
                for prior in originals:
                    self.assertEqual(prior["output"].read_bytes(), prior["expected"])
                    current_lock = json.loads(prior["lock"].read_bytes())
                    old_record = json.loads(prior["old_lock"])
                    actual = current_lock["modules"].pop("machine")
                    previous = old_record["modules"].pop("machine")
                    self.assertEqual(current_lock, old_record)
                    self.assertEqual(actual["resources"], previous["resources"])
                    self.assertEqual(actual["sha256"], sha(prior["expected"]))
                    self.assertEqual(actual["rules"], {"machine-rules.json": sha(prior["rule"].read_bytes())})
                    for path, value in prior["resources"].items():
                        self.assertEqual(path.read_bytes(), value)
                    # Independently re-run ordinary release-backed generation on this
                    # synthetic archive; no retained mode or manual renderer is involved.
                    self.assertEqual(port_modules.refresh([
                        dict(port=str(prior["port"]), jar=str(jar))
                    ])[0]["changes"], [])
                complete = first["lock"].read_bytes()
                first["lock"].write_bytes(first["old_lock"])
                with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                    render(entries, revision)
                first["lock"].write_bytes(complete)

    def test_machine_serializer_follows_the_stored_constructor_not_nearby_literals(self):
        owner = "demo/CookingRecipes"
        root = "net/minecraftforge/registries/DeferredRegister"
        holder = "Lnet/minecraftforge/registries/RegistryObject;"
        recipe = "demo/CustomerRecipe"
        serializer = "net/minecraft/world/item/crafting/SimpleCookingSerializer"
        factory = f"()L{serializer}$CookieBaker;"
        supplier = (owner, "lambda$recipe$0", "()Lnet/minecraft/world/item/crafting/RecipeSerializer;")
        static = (owner, "<clinit>", "()V")
        rules = dict(owner=owner, field="FURNACE", serializer=serializer, recipe=recipe)
        reg = [
            ("STATIC",),
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "RECIPE_SERIALIZER",
                "Lnet/minecraft/resources/ResourceKey;"),
            ("STRING", "demo"),
            ("INVOKESTATIC", root, "create", f"(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)L{root};"),
            ("PUTSTATIC", owner, "REGISTRAR", f"L{root};"),
            ("GETSTATIC", owner, "REGISTRAR", f"L{root};"),
            ("STRING", "furnace"),
            ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", *supplier),
            ("INVOKEVIRTUAL", root, "register", f"(Ljava/lang/String;Ljava/util/function/Supplier;){holder}"),
            ("PUTSTATIC", owner, "FURNACE", holder),
            ("RETURN",),
        ]
        build = [
            ("STATIC",), ("NEW", serializer), ("DUP",),
            ("LAMBDA", "cook", factory, "CONSTRUCTOR", recipe, "<init>", "()V"),
            ("INT", "100"),
            ("INVOKESPECIAL", serializer, "<init>", f"({factory[2:]}I)V"),
            ("ARETURN",),
        ]
        self.assertEqual(port_recipes.recipe_serializer_source({static:reg, supplier:build}, rules,
                                                                "demo:furnace"), {"default_ticks":100})
        for registration, allocation, recipe_type in (
            (reg[:5] + [("GETSTATIC", owner, "OTHER", f"L{root};")] + reg[6:], build, "demo:furnace"),
            (reg, build[:4] + [("INT", "75"), ("IADD",)] + build[4:], "demo:furnace"),
            (reg, build[:3] + [(*build[3][:4], "demo/OtherRecipe", *build[3][5:])] + build[4:], "demo:furnace"),
            (reg, build, "unrelated:furnace"),
        ):
            with self.assertRaisesRegex(ValueError, "unverified machine serializer"):
                port_recipes.recipe_serializer_source({static:registration, supplier:allocation}, rules, recipe_type)



class RetainedNativeArmorProof(JavaFixture):
    def test_retained_native_armor_adopts_only_exact_compiled_proof_and_primary(self):
        import port_plan
        from test_port_fast_tooling import PackModTests

        # Real Java 25 legacy material: the original ordinal, constructor
        # operands and field getter identities are all read by the old importer.
        self.compile_fixture({
            "net/minecraft/world/item/ArmorItem": """
                public class ArmorItem {
                    public enum Type { BOOTS, LEGGINGS, CHESTPLATE, HELMET }
                }""",
            "net/minecraft/sounds/SoundEvent": """
                public class SoundEvent { public static final SoundEvent EQUIP = new SoundEvent(); }""",
            "demo/Material": """
                import net.minecraft.world.item.ArmorItem;
                import net.minecraft.sounds.SoundEvent;
                public class Material {
                    private static final int[] BASE = {13, 15, 16, 11};
                    private final int multiplier;
                    private final int[] defense;
                    private final int enchant;
                    private final float toughness, knockback;
                    public Material(String name, int multiplier, int[] defense,
                                    int enchant, SoundEvent sound, float toughness, float knockback) {
                        this.multiplier = multiplier;
                        this.defense = defense;
                        this.enchant = enchant;
                        this.toughness = toughness;
                        this.knockback = knockback;
                    }
                    public int m_266425_(ArmorItem.Type slot) {
                        return BASE[slot.ordinal()] * this.multiplier;
                    }
                    public int m_7366_(ArmorItem.Type slot) { return this.defense[slot.ordinal()]; }
                    public int m_6646_() { return this.enchant; }
                    public float m_6651_() { return this.toughness; }
                    public float m_6649_() { return this.knockback; }
                }""",
            "demo/Registry": """
                import net.minecraft.sounds.SoundEvent;
                public class Registry {
                    public static final Material ARMOR = new Material("armor", 3,
                        new int[] {1, 4, 6, 2}, 7, SoundEvent.EQUIP, 1.25f, .5f);
                }""",
        })
        jar = self.root / "legacy.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"alexscaves","version":"1"}')
            for path in sorted(self.root.rglob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())
        pin = hashlib.sha256(jar.read_bytes()).hexdigest()
        old_policy = dict(namespace="alexscaves", sha256=pin, owner="demo/Registry", tools=[],
                          armor={"armor": dict(kind="legacy", owner="demo/Registry", field="ARMOR",
                                                type="demo/Material")})
        old_raw = port_item_profiles.released_tool_module(jar, old_policy)
        self.assertIn(b"defense: [1, 4, 6, 2]", old_raw)
        self.assertIn(b"durability: Some([39, 45, 48, 33])", old_raw)
        self.assertIn(b"enchantability: 7", old_raw)

        def exercise(root):
            def raw(value):
                return (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()

            def sha(value):
                return hashlib.sha256(value).hexdigest()

            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

            def commit(message):
                git("add", "mods", "reference-client-testkit")
                git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                    "commit", "-qm", message)
                return git("rev-parse", "HEAD")

            git("init", "-q")
            kit = root / "reference-client-testkit/neo-26.1/epic-knights.json"
            kit.parent.mkdir(parents=True)
            kit_raw = raw({"magistuarmory": {"file": "epic.jar", "sha256": "f" * 64},
                           "dependency": {"file": "dep.jar", "sha256": "e" * 64}})
            kit.write_bytes(kit_raw)
            rows = []
            for port_name, namespace, mode, digest in (
                ("create", "create", "logical_item", "c" * 64),
                ("alexscaves", "alexscaves", "logical_attribute", pin),
                ("epic-knights", "magistuarmory", "vanilla_slot", "f" * 64),
            ):
                port = root / "mods" / port_name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname = "{port_name}"\n')
                previous = old_policy if mode == "logical_attribute" else dict(
                    namespace=namespace, sha256=digest, owner="demo/Registry", tools=[])
                if mode == "logical_item":
                    previous["armor"] = {"armor": dict(kind="registered", owner="demo/Registry", field="ARMOR")}
                if mode == "vanilla_slot":
                    previous["armor_pieces"] = dict(owner="demo/Registry", provider="demo/Provider",
                        materials="demo/Materials", material="demo/Material", config_member="armor", items=["helm"])
                rule_raw = raw(previous)
                # The two other forms model a trusted protected prior compiled
                # module. Only the legacy form above makes a fresh fixture-archive claim.
                compiled = old_raw if mode == "logical_attribute" else (
                    b"// Generated from original registered item properties by scripts/port_factories.py --tools.\n\n"
                    b"pub(crate) const OLD: u16 = 4;\n")
                rule = port / "tool-rules.json"
                output = port / "src/release_tool_properties.rs"
                rule.write_bytes(rule_raw)
                output.write_bytes(compiled)
                lock = port / port_modules.LOCK
                old_lock = None
                if mode != "vanilla_slot":
                    sibling_rule = port / "block_strengths-rules.json"
                    sibling_output = port / port_modules.OUTPUTS["block_strengths"]
                    sibling_rule.write_bytes(b"{}\n")
                    sibling_output.write_bytes(b"// old sibling\n")
                    other = dict(path=port_modules.OUTPUTS["block_strengths"], sha256=sha(sibling_output.read_bytes()),
                                 rules={sibling_rule.name: sha(sibling_rule.read_bytes())})
                    old_lock = dict(format=1, package=port_name, mods=[namespace], sha256=digest,
                                    modules={"block_strengths": other})
                    lock.write_bytes(raw(old_lock))
                rows.append(dict(port=port, mode=mode, previous=previous, rule=rule, rule_raw=rule_raw,
                                 output=output, compiled=compiled, lock=lock, old_lock=old_lock))
            proof = commit("exact historical compiled standalone")
            # Siblings may advance independently before the selected adoption.
            create = rows[0]
            sibling = create["port"] / port_modules.OUTPUTS["block_strengths"]
            sibling.write_bytes(b"// protected current sibling\n")
            create["old_lock"]["modules"]["block_strengths"]["sha256"] = sha(sibling.read_bytes())
            create["lock"].write_bytes(raw(create["old_lock"]))
            prior = commit("current protected siblings")
            git("update-ref", "refs/remotes/origin/main", prior)
            for row in rows:
                after = dict(row["previous"], native_armor_components=dict(
                    modifier_identity=row["mode"], prior_compiled=dict(commit=proof,
                        rule_sha256=sha(row["rule_raw"]), rust_sha256=sha(row["compiled"]))))
                row["after"] = after
                row["rule"].write_bytes(raw(after))
            commit("reviewed native armor policy")
            entries = [{"port": str(row["port"])} for row in rows]
            with patch.object(port_modules, "ROOT", root), patch.object(port_modules, "RETAINED_ARMOR_PROOF", proof):
                # Exact first and current protected data are both necessary.
                old = sibling.read_bytes()
                sibling.write_bytes(b"// local drift\n")
                with self.assertRaisesRegex(ValueError, "retained sibling"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True)
                sibling.write_bytes(old)
                kit.write_bytes(kit_raw + b" ")
                with self.assertRaisesRegex(ValueError, "retained sibling"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True)
                kit.write_bytes(kit_raw)
                project = rows[2]["port"] / "release-lock.json"
                project.write_bytes(b"{}\n")
                with self.assertRaisesRegex(ValueError, "retained sibling"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True)
                project.unlink()
                legacy = rows[1]
                legacy["output"].write_bytes(legacy["compiled"] + b"// drift\n")
                with self.assertRaisesRegex(ValueError, "not the exact old or complete rendered pair"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True)
                legacy["output"].write_bytes(legacy["compiled"])
                reviewed = legacy["rule"].read_bytes()
                legacy["rule"].write_bytes(reviewed + b" ")
                with self.assertRaisesRegex(ValueError, "exact current HEAD tracked policy"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True)
                legacy["rule"].write_bytes(reviewed)
                with patch.object(port_modules, "RETAINED_ARMOR_PROOF", prior):
                    with self.assertRaisesRegex(ValueError, "exact prior compiled proof"):
                        port_modules.render_locked_binding(entries, prior, "tool", write=True)
                with self.assertRaisesRegex(ValueError, "exact generated pair bytes"):
                    port_modules.render_locked_binding(entries, prior, "tool", write=True, receipt_patch=True)
                for row in rows:
                    self.assertEqual(row["output"].read_bytes(), row["compiled"])
                    self.assertEqual(row["lock"].exists(), row["old_lock"] is not None)
                preview = port_modules.render_locked_binding(entries, prior, "tool")
                self.assertEqual([len(row["changes"]) for row in preview], [2, 2, 2])
                self.assertEqual([row["initial_lock"] for row in preview], [False, False, True])
                self.assertTrue(all(not row["fresh_archive_verified"] for row in preview))
                self.assertEqual(preview, port_modules.render_locked_binding(entries, prior, "tool", write=True))
                for row in rows:
                    result = row["output"].read_bytes()
                    self.assertTrue(result.startswith(row["compiled"]))
                    self.assertEqual(result, port_item_profiles.render_retained_native_armor(
                        row["compiled"], row["previous"], row["after"]))
                    current = json.loads(row["lock"].read_bytes())
                    baseline = {} if row["old_lock"] is None else row["old_lock"]["modules"]
                    self.assertEqual({k: v for k, v in current["modules"].items() if k != "tool"}, baseline)
                    self.assertEqual(current["modules"]["tool"], {
                        "path": "src/release_tool_properties.rs", "sha256": sha(result),
                        "rules": {"tool-rules.json": sha(row["rule"].read_bytes())},
                    })
                self.assertTrue(all(not row["changes"] for row in
                                    port_modules.render_locked_binding(entries, prior, "tool", write=True)))
                legacy = rows[1]
                self.assertEqual(port_item_profiles.released_tool_module(jar, legacy["after"]),
                                 legacy["output"].read_bytes())
                entry = {"port": str(legacy["port"]), "jar": str(jar), "sha256": pin}
                generated, = port_plan.generated(entry, entry, families={"tool"})
                self.assertEqual(generated["status"], "matches")
                self.assertEqual(generated["module"], json.loads(legacy["lock"].read_bytes())["modules"]["tool"])
                errors = io.StringIO()
                with redirect_stderr(errors):
                    self.assertEqual(port_factories.main([str(jar), "--port", str(legacy["port"]), "--tools", "--write"]), 2)
                self.assertIn("receipt-owned", errors.getvalue())
                self.assertEqual(legacy["output"].read_bytes(), port_item_profiles.released_tool_module(jar, legacy["after"]))
                malformed = dict(legacy["after"], native_armor_components=None)
                with self.assertRaises(ValueError):
                    port_item_profiles.released_tool_module(jar, malformed)
                bad = dict(legacy["after"], armor={})
                with self.assertRaises(ValueError):
                    port_item_profiles.render_retained_native_armor(legacy["compiled"], legacy["previous"], bad)

        PackModTests()._with_isolated_git_fixture(exercise)


class NativeMachineEnvelopesProof(JavaFixture):
    def test_actual_retained_native_envelopes_keep_prior_serializer_defaults_and_ordinary_regeneration(self):
        from test_port_fast_tooling import PackModTests

        # A shared byte prefix may end inside a multibyte UTF-8 character.
        splice, used = port_modules._locked_patch_splice("module-lock.json", b"\xc3\xa9", b"\xc3\xaa", 2)
        self.assertEqual((splice["offset"], used), (1, 2))
        self.assertEqual(base64.b64decode(splice["removed_b64"], validate=True), b"\xa9")
        self.assertEqual(base64.b64decode(splice["inserted_b64"], validate=True), b"\xaa")

        self.compile_fixture({
            "net/minecraft/resources/ResourceKey": "public class ResourceKey {}",
            "net/minecraft/core/registries/Registries": """
                public class Registries {
                    public static final net.minecraft.resources.ResourceKey RECIPE_SERIALIZER = null;
                }""",
            "net/minecraftforge/registries/RegistryObject": "public class RegistryObject {}",
            "net/minecraftforge/registries/DeferredRegister": """
                public class DeferredRegister {
                    public static DeferredRegister create(net.minecraft.resources.ResourceKey key, String name) {
                        return null;
                    }
                    public RegistryObject register(String name, java.util.function.Supplier<
                            net.minecraft.world.item.crafting.RecipeSerializer> serializer) {
                        return null;
                    }
                }""",
            "net/minecraft/world/item/crafting/RecipeSerializer": "public interface RecipeSerializer {}",
            "net/minecraft/world/item/crafting/SimpleCookingSerializer": """
                public class SimpleCookingSerializer implements RecipeSerializer {
                    public interface CookieBaker { Object cook(); }
                    public SimpleCookingSerializer(CookieBaker maker, int defaultTicks) {}
                }""",
            "demo/PlainSerializer": """
                public class PlainSerializer implements net.minecraft.world.item.crafting.RecipeSerializer {
                    public interface Factory { Object create(); }
                    public PlainSerializer(Factory factory) {}
                }""",
            "demo/CustomerRecipe": "public class CustomerRecipe {}",
            "demo/Recipes": """
                import net.minecraft.core.registries.Registries;
                import net.minecraftforge.registries.DeferredRegister;
                import net.minecraftforge.registries.RegistryObject;
                import net.minecraft.world.item.crafting.SimpleCookingSerializer;
                public class Recipes {
                    public static final DeferredRegister REGISTRAR =
                        DeferredRegister.create(Registries.RECIPE_SERIALIZER, "demo");
                    public static final RegistryObject FURNACE = REGISTRAR.register("furnace",
                        () -> new SimpleCookingSerializer(CustomerRecipe::new, 100));
                    public static final RegistryObject PRINTING = REGISTRAR.register("printing",
                        () -> new PlainSerializer(CustomerRecipe::new));
                    public static final RegistryObject GRINDING = REGISTRAR.register("grinding",
                        () -> new PlainSerializer(CustomerRecipe::new));
                }""",
        })
        jar = self.root / "envelopes.jar"
        def raw(value):
            return json.dumps(value).encode()
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("META-INF/mods.toml", '[[mods]]\nmodId="demo"\nversion="1"\n')
            for source in sorted(self.root.rglob("*.class")):
                archive.write(source, source.relative_to(self.root).as_posix())
            archive.writestr("data/createaddition/recipe/charging.json", raw({
                "type": "createaddition:charging", "ingredients": [{"item": "minecraft:iron_ingot"}],
                "results": [{"id": "minecraft:gold_ingot"}], "energy": 10, "max_charge_rate": 1,
            }))
            archive.writestr("data/demo/recipe/rolling.json", raw({"type": "demo:rolling"}))
            archive.writestr("data/demo/tags/item/woods.json", raw({"values": ["demo:oak"]}))
            archive.writestr("assets/demo/blockstates/oak.json", "{}")
            archive.writestr("data/" + port_item_maps.FUEL, raw({
                "values": {"#demo:woods": {"burn_time": 200}}}))
        release = Release(jar, normalize=False)

        def book(module, family, loader, registration=None):
            row = dict(rust_module=module, book="Book", loader=loader,
                       return_generation=False, types=[family])
            if registration is not None:
                row["registration"] = registration
            return row

        def registration(field, serializer):
            return dict(owner="demo/Recipes", field=field, serializer=serializer, recipe="demo/CustomerRecipe")

        charge = dict(book("charging", "createaddition:charging", "items"), codec="charging",
                      native_result_binding=True, file_policy="all",
                      profiles={"rolling": book("rolling", "demo:rolling", "typed_items")})
        legacy = dict(book("printer", "demo:printing", "legacy_json", registration("PRINTING", "demo/PlainSerializer")),
                      profiles={"grinding": book("grinding", "demo:grinding", "legacy_json",
                                                registration("GRINDING", "demo/PlainSerializer"))})
        cooking = book("furnace", "demo:furnace", "typed_items",
                       registration("FURNACE", "net/minecraft/world/item/crafting/SimpleCookingSerializer"))
        cases = {
            "rolling": (charge, {"rolling": {"mode": "enabled_single_pair"}}, b"native_enabled_single_pair"),
            "legacy": (legacy, {"root": {"mode": "legacy_printing_single"},
                                "grinding": {"mode": "legacy_single_fluid_result", "fluid": "demo:experience"}},
                       b"native_legacy_fluid_recipe"),
            "cooking": (cooking, {"root": {"mode": "typed_cooking"}}, b"native_typed_cooking"),
        }
        originals = {}
        for name, (before, bindings, signature) in cases.items():
            after = dict(before, native_envelope_bindings=bindings)
            prior = port_recipes.machine_recipe_policy(release, before)
            ordinary = port_recipes.machine_recipe_policy(release, after)
            old = port_recipes.machine_recipe_module(prior)
            new = port_recipes.machine_recipe_module(ordinary)
            self.assertEqual(port_recipes.render_locked_native_machine_envelope_binding(old, before, after), new)
            self.assertTrue(new.startswith(old))
            self.assertIn(signature, new[len(old):])
            for invalid in (
                dict(after, return_generation=not before["return_generation"]),
                dict(after, native_envelope_bindings={"missing": {"mode": "typed_cooking"}}),
                dict(after, native_envelope_bindings={}),
            ):
                with self.assertRaises(ValueError):
                    port_recipes.render_locked_native_machine_envelope_binding(old, before, invalid)
            with self.assertRaises(ValueError):
                port_recipes.render_locked_native_machine_envelope_binding(old + b"\n", before, after)
            originals[name] = old, new, after
        self.assertIn(b"pub(crate) const DEFAULT_TICKS: u32 = 100;", originals["cooking"][0])
        self.assertIn(b"None => DEFAULT_TICKS", originals["cooking"][1])
        self.assertIn(b"native_legacy_printing", originals["legacy"][1])
        self.assertIn(b'!= "demo:experience"', originals["legacy"][1])
        for invalid in (
            dict(legacy, native_envelope_bindings={"root": {"mode": "typed_cooking"}}),
            dict(legacy, native_envelope_bindings={"grinding": {
                "mode": "legacy_single_fluid_result", "fluid": "outside:experience"}}),
            dict(legacy, native_envelope_bindings={"grinding": {"mode": "legacy_printing_single"},
                                                   "root": {"mode": "legacy_printing_single"}}),
            dict(cooking, native_envelope_bindings={"root": {"mode": "typed_cooking", "default_ticks": 5}}),
        ):
            with self.assertRaises(ValueError):
                port_recipes.machine_recipe_policy(release, invalid)

        def exercise(root):
            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args]).decode().strip()
            def commit(label):
                git("add", "mods")
                git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", label)
                return git("rev-parse", "HEAD")
            rows, entries = [], []
            with patch.object(port_modules, "ROOT", root):
                for name, (before, _, _) in cases.items():
                    port = root / "mods" / name
                    (port / "src").mkdir(parents=True)
                    (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
                    rule = port / "machine-rules.json"
                    sibling = port / "maps-rules.json"
                    rule.write_bytes(raw(before))
                    sibling.write_bytes(raw({"namespace": "demo", "tags": ["demo:woods"]}))
                    output, lock = port / port_modules.output_path(port, "machine"), port / port_modules.LOCK
                    port_modules.initial_modules(port, jar, ["machine", "maps"], expected=release.sha256, write=True)
                    self.assertEqual(output.read_bytes(), originals[name][0])
                    self.assertFalse(lock.exists())
                    port_modules.refresh([dict(port=str(port), jar=str(jar))],
                                         ("machine", "maps"), write=True, explicit=True)
                    rows.append((name, rule, sibling, output, lock, lock.read_bytes()))
                    entries.append({"port": str(port)})
                git("init", "-q")
                prior = commit("prior verified module")
                git("update-ref", "refs/remotes/origin/main", prior)
                for name, rule, *_ in rows:
                    rule.write_bytes(raw(originals[name][2]))
                commit("native envelope policy")
                manifest = root / "manifest.json"
                manifest.write_bytes(raw(entries))
                args = ["--render-locked-native-machine-envelopes", str(manifest),
                        "--prior-commit", prior, "--json"]

                def invoke(command):
                    with redirect_stdout(io.StringIO()) as stdout, redirect_stderr(io.StringIO()):
                        status = port_batch.main(command)
                    return status, json.loads(stdout.getvalue())

                # An altered sibling or protected raw output must stop the
                # entire batch; neither a new default nor a partial pair is proof.
                _, rule, sibling, output, lock, prior_lock = rows[-1]
                for path in (rule, sibling, output):
                    exact = path.read_bytes()
                    path.write_bytes(exact + b"\n")
                    try:
                        with self.assertRaises(ValueError):
                            port_modules.render_locked_native_machine_envelopes(entries, prior, write=True)
                        with self.assertRaises(ValueError):
                            port_modules.render_locked_binding(
                                entries, prior, "machine_envelopes", write=True, receipt_patch=True)
                        self.assertEqual(lock.read_bytes(), prior_lock)
                        self.assertEqual(rows[0][3].read_bytes(), originals[rows[0][0]][0])
                    finally:
                        path.write_bytes(exact)
                with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as rejected:
                    port_batch.main([*args[:-1], "--receipt-patch"])
                self.assertEqual(rejected.exception.code, 2)
                code, baseline = invoke(args)
                self.assertEqual(code, 1)
                self.assertTrue(all("patch_receipt" not in row for row in baseline["ports"]))
                patch_args = [*args, "--receipt-patch"]
                code, preview = invoke(patch_args)
                self.assertEqual(code, 1)
                self.assertEqual(baseline, {**preview, "ports": [
                    {k: v for k, v in row.items() if k != "patch_receipt"} for row in preview["ports"]
                ]})
                self.assertFalse(preview["fresh_archive_verified"])
                self.assertEqual(len(preview["ports"]), 3)
                for row in preview["ports"]:
                    self.assertEqual(row["modules"], ["machine"])
                    self.assertEqual(row["changes"], [port_recipes.MACHINE_MODULE, port_modules.LOCK])
                    self.assertEqual(row["retained_siblings"], ["maps"])
                    self.assertEqual([file["path"] for file in row["patch_receipt"]], row["changes"])
                sizes = [len(base64.b64decode(file["removed_b64"], validate=True))
                         + len(base64.b64decode(file["inserted_b64"], validate=True))
                         for row in preview["ports"] for file in row["patch_receipt"]]
                self.assertEqual(len(sizes), 6)
                self.assertLess(max(sizes), sum(sizes))
                # Each file fits alone, but the whole manifest does not. The
                # optional receipt must fail before publishing any port.
                with patch.object(port_modules, "LOCKED_PATCH_RECEIPT_MAX", sum(sizes) - 1):
                    with self.assertRaisesRegex(ValueError, "aggregate changed byte bound"):
                        port_modules.render_locked_binding(
                            entries, prior, "machine_envelopes", write=True, receipt_patch=True)
                for name, rule, sibling, output, lock, prior_lock in rows:
                    self.assertEqual((output.read_bytes(), lock.read_bytes()), (originals[name][0], prior_lock))
                self.assertEqual(invoke([*patch_args, "--write"]), (0, preview))
                for (name, rule, sibling, output, lock, prior_lock), report in zip(rows, preview["ports"], strict=True):
                    old = {port_recipes.MACHINE_MODULE: originals[name][0], port_modules.LOCK: prior_lock}
                    current = {port_recipes.MACHINE_MODULE: output.read_bytes(), port_modules.LOCK: lock.read_bytes()}
                    unrelated = json.loads(current[port_modules.LOCK])
                    unrelated["modules"]["maps"]["sha256"] = "0" * 64
                    altered_lock = (json.dumps(unrelated, sort_keys=True, indent=2) + "\n").encode()
                    for old_lock, new_lock in ((prior_lock + b"\n", current[port_modules.LOCK]),
                                               (prior_lock, altered_lock)):
                        with self.assertRaisesRegex(ValueError, "canonical lock bytes and only the selected lock row"):
                            port_modules._locked_patch_receipts([dict(report)], [(
                                rule.parent, {output: old[port_recipes.MACHINE_MODULE], lock: old_lock}, {},
                                {output: current[port_recipes.MACHINE_MODULE], lock: new_lock})])
                    for file in report["patch_receipt"]:
                        self.assertEqual(file["format"], "byte-splice-v1")
                        before, after = old[file["path"]], current[file["path"]]
                        self.assertEqual((file["before_bytes"], file["before_sha256"]),
                                         (len(before), hashlib.sha256(before).hexdigest()))
                        self.assertEqual((file["after_bytes"], file["after_sha256"]),
                                         (len(after), hashlib.sha256(after).hexdigest()))
                        offset = file["offset"]
                        removed = base64.b64decode(file["removed_b64"], validate=True)
                        inserted = base64.b64decode(file["inserted_b64"], validate=True)
                        self.assertEqual(before[offset:offset + len(removed)], removed)
                        self.assertEqual(after[offset:offset + len(inserted)], inserted)
                        self.assertEqual(before[:offset] + inserted + before[offset + len(removed):], after)
                        self.assertEqual(after[:offset] + removed + after[offset + len(inserted):], before)
                    self.assertEqual(output.read_bytes(), originals[name][1])
                    before, after = json.loads(prior_lock), json.loads(lock.read_bytes())
                    self.assertEqual({k: v for k, v in before.items() if k != "modules"},
                                     {k: v for k, v in after.items() if k != "modules"})
                    self.assertEqual(before["modules"]["maps"], after["modules"]["maps"])
                    self.assertEqual(before["modules"]["machine"].get("resources"),
                                     after["modules"]["machine"].get("resources"))
                    entry = dict(port=str(rule.parent), jar=str(jar), sha256=release.sha256)
                    self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])
                code, repeat = invoke(patch_args)
                self.assertEqual(code, 0)
                self.assertTrue(all(not row["changes"] and not row["patch_receipt"] for row in repeat["ports"]))

        PackModTests()._with_isolated_git_fixture(exercise)


class ReleasedPlacement(unittest.TestCase):
    def test_property_receives_actual_direction_from_the_only_returning_path(self):
        b=port_blocks; side=("port/Barrel","FACING")
        m=(*side[:1],"place",f"(L{b._PCTX};)L{b.STATE};")
        prop=("GETSTATIC",*side,f"L{b._PPROP}EnumProperty;")
        get=("INVOKEVIRTUAL",b._PCTX,"getNearestLookingDirection",f"()L{b._PDIR};")
        direct=[("INSTANCE",),("LOAD","0"),("INVOKEVIRTUAL",side[0],"defaultBlockState",f"()L{b.STATE};"),
                prop,("LOAD","1"),get,b._OPPOSITE,b._PSET,("CHECKCAST",b.STATE),("ARETURN",)]
        policy={"property":side}
        self.assertEqual(b.placement_write({},m,direct,policy),"NearestOpposite")
        for divergent in (direct[:1]+[("GOTO","6")]+direct[1:],direct[:3]+[prop]+direct[3:],
                          direct[:4]+[("LOAD","2")]+direct[5:],direct[:6]+direct[7:],
                          direct[:-1]+[("POP",),("LOAD","0"),("ARETURN",)],
                          direct[:5]+[("INVOKEVIRTUAL","port/Other",*get[2:])]+direct[6:]):
            with self.assertRaises(ValueError): b.placement_write({},m,divergent,policy)
        with self.assertRaises(ValueError): b.placement_write({},(*m[:2],"()V"),direct,policy)

    def test_compiler_switch_rejects_unguarded_or_redirected_missing_field_writes(self):
        b=port_blocks; owner="port/Mode$1"; cls="port/Mode"
        ops=[("STATIC",),("INVOKESTATIC",cls,"values",f"()[L{cls};"),("ARRAYLENGTH",),("INT_ARRAY",),
             ("PUTSTATIC",owner,"cases","[I"),("GETSTATIC",owner,"cases","[I"),("GETSTATIC",cls,"WEST",f"L{cls};"),
             ("INVOKEVIRTUAL",cls,"ordinal","()I"),("INT","3"),("IASTORE",),("GOTO","11"),("STORE","0"),("RETURN",)]
        code=(owner,"<enum-switch-init>","()V"); guards=(owner,"<enum-switch-guards>","()V")
        methods={code:ops,guards:[("MISSING","4","9","10")]}
        self.assertEqual(b.enum_switch_assignments(methods,owner),{"cases":{"3":"WEST"}})
        for rest in ([],[("MISSING","3","9","10")],[("MISSING","4","9","11")]):
            with self.assertRaises(ValueError): b.enum_switch_assignments({**methods,guards:rest},owner)
        with self.assertRaises(ValueError):
            b.enum_switch_assignments({**methods,code:ops[:9]+[("POP",)]+ops[10:]},owner)


class ReleasedComparator(unittest.TestCase):
    def test_fraction_recipient_precision_and_same_storage(self):
        b = port_blocks
        block, entity, tank = "pack/Block", "pack/Entity", "pack/FluidInventory"
        ratio = (entity, "getFillState", "()F")
        handler = (block, "getAnalogOutputSignal", b._SIGNAL_DESCRIPTOR)
        boxed = f"(L{entity};)Ljava/lang/Integer;"
        lift = (block, "lambda$analogue$8", boxed)
        receiver = ("GETFIELD", entity, "tank", f"L{tank};")
        code = {
            handler: [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"), ("LOAD", "3"),
                ("INVOKEVIRTUAL", block, "getBlockEntityOptional", b._SIGNAL_ENTITY_LOOKUP),
                (*b._SIGNAL_LAMBDA, "VIRTUAL", entity, "getControllerBE", f"()L{entity};"), b._SIGNAL_MAP,
                (*b._SIGNAL_LAMBDA, "STATIC", *lift), b._SIGNAL_MAP, ("INT", "0"), b._SIGNAL_BOX,
                ("INVOKEVIRTUAL", "java/util/Optional", "orElse", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                ("IRETURN",),
            ],
            lift: [
                ("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", *ratio), ("F2D",),
                ("INVOKESTATIC", b._SIGNAL_RATIO, "fractionToRedstoneLevel", "(D)I"), b._SIGNAL_BOX, ("ARETURN",),
            ],
            ratio: [
                ("INSTANCE",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", tank, "getFluidAmount", "()I"),
                ("I2F",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", tank, "getCapacity", "()I"),
                ("I2F",), ("FDIV",), ("FRETURN",),
            ],
        }
        self.assertEqual(b.fraction_comparator(code, block, handler[1]), entity)
        for method, index, substitute in (
            (handler, 5, (*b._SIGNAL_LAMBDA, "VIRTUAL", entity, "getControllerIfUnloaded", f"()L{entity};")),
            (handler, 9, ("INT", "15")),
            (lift, 3, ("I2D",)),
            (ratio, 6, ("GETFIELD", entity, "displayTank", f"L{tank};")),
            (ratio, 7, ("INVOKEVIRTUAL", tank, "getFluidAmount", "()I")),
        ):
            changed = dict(code)
            changed[method] = original = list(code[method])
            original[index] = substitute
            with self.assertRaises(ValueError):
                b.fraction_comparator(changed, block, handler[1])


class ReleasedFuels(unittest.TestCase):
    def test_registered_delegate_preserves_actual_item_stack_and_furnace_recipe(self):
        from port_registrate import ENTRY, constant_burn
        sig = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/crafting/RecipeType;)I"
        field = ("items/Registry","PELLET","L"+ENTRY+";")
        fields = {field:("pellet","items/Pellet")}
        pellet = [("INSTANCE",),("INT","6400"),("IRETURN",)]
        block = [("INSTANCE",),("GETSTATIC",*field),("INVOKEVIRTUAL",ENTRY,"get","()Ljava/lang/Object;"),
                 ("CHECKCAST","items/Pellet"),("LOAD","1"),("LOAD","2"),("INVOKEVIRTUAL","items/Pellet","getBurnTime",sig),
                 ("INT","9"),("IMUL",),("IRETURN",)]
        fs = {"block":block,"pellet":pellet}
        self.assertEqual(constant_burn("block",fs,fields,sig),57600)
        for wrong in ([*block[:4],("ACONST_NULL",),*block[5:]], [*block[:-2],("IADD",),block[-1]],
                      [*block[:3],("CHECKCAST","items/Other"),*block[4:]], [*block[:7],("INT","500000"),*block[8:]]):
            with self.assertRaises(ValueError):
                constant_burn("block",dict(fs,block=wrong),fields,sig)
        with self.assertRaisesRegex(ValueError,"cyclic"):
            constant_burn("block",fs,{field:("block","items/Pellet")},sig)

    def test_saved_range_is_unsigned_but_data_representation_is_signed(self):
        maps = dict(compost={}, item_fuels={"demo:pellet": 6400},
                    block_fuels={"demo:fuel_block": 57600}, excluded=[])
        commands = list(port_item_maps.steps(maps))
        self.assertTrue(any("lit_total_time:-7936s" in c for c in commands))
        self.assertTrue(any("lit_total_time:6400s" in c for c in commands))

    def test_fuel_sources_keep_the_original_loader_and_hold_unrepresentable_durations(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root)/"fuels.jar"
            with zipfile.ZipFile(path,"w") as z:
                z.writestr("META-INF/neoforge.mods.toml",'modLoader="javafml"\n[[mods]]\nmodId="demo"')
                z.writestr("data/"+port_item_maps.FUEL, json.dumps({"values":{
                    "demo:short":{"burn_time":65535},"demo:too_long":{"burn_time":65536}}}))
            release=Release(path)
            policy=dict(namespace="demo",item_fuels=["demo:short","demo:too_long"],
                        release_fuels={"neoforge_map":port_item_maps.FUEL},held_above_u16=["demo:too_long"])
            self.assertEqual(port_item_maps.reviewed(release,policy)["item_fuels"],{"demo:short":65535})
            with self.assertRaisesRegex(ValueError,"oversized"):
                port_item_maps.reviewed(release,dict(policy,held_above_u16=[]))
            with self.assertRaisesRegex(ValueError,"loader"):
                port_item_maps.reviewed(release,dict(policy,release_fuels={"forge_1_20_1_item_tags":["wooden_doors"]}))

    def test_reviewed_wide_fuels_keep_exact_int_durations_and_refuse_unreviewed_changes(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root)/"wide_fuels.jar"
            with zipfile.ZipFile(path,"w") as z:
                z.writestr("META-INF/neoforge.mods.toml",'modLoader="javafml"\n[[mods]]\nmodId="demo"')
                z.writestr("data/"+port_item_maps.FUEL, json.dumps({"values":{
                    "demo:short":{"burn_time":65535},
                    "demo:wide":{"burn_time":65536},
                    "demo:maximum":{"burn_time":2147483647}}}))
            release = Release(path)
            policy = dict(namespace="demo",item_fuels=["demo:short","demo:wide","demo:maximum"],
                          release_fuels={"neoforge_map":port_item_maps.FUEL},
                          admitted_above_u16=["demo:wide","demo:maximum"])
            maps = port_item_maps.reviewed(release, policy)
            self.assertEqual(maps["item_fuels"], {
                "demo:short":65535, "demo:wide":65536, "demo:maximum":2147483647})
            commands = list(port_item_maps.steps(maps))
            self.assertTrue(any("lit_total_time:-1s" in c for c in commands))
            self.assertTrue(any("lit_total_time:65536}" in c for c in commands))
            self.assertTrue(any("lit_total_time:2147483647}" in c for c in commands))
            self.assertIn(b'Some(2147483647)', port_item_maps.module(maps,standalone=True))
            for changed in (dict(admitted_above_u16=[]),
                            dict(admitted_above_u16=["demo:short","demo:wide","demo:maximum"]),
                            dict(held_above_u16=["demo:wide"])):
                with self.assertRaises(ValueError):
                    port_item_maps.reviewed(release, dict(policy, **changed))
            split = dict(policy, admitted_above_u16=["demo:maximum"], held_above_u16=["demo:wide"])
            self.assertEqual(port_item_maps.reviewed(release, split)["item_fuels"], {
                "demo:short":65535, "demo:maximum":2147483647})
            data, raw = release.data[port_item_maps.FUEL]
            for invalid in (0, -1, 2147483648):
                values = dict(data["values"], **{"demo:maximum":{"burn_time":invalid}})
                release.data[port_item_maps.FUEL] = (dict(data,values=values), raw)
                with self.assertRaises(ValueError):
                    port_item_maps.reviewed(release, policy)
            release.data[port_item_maps.FUEL] = (data, raw)

    def test_retained_native_fuel_defaults_preserve_old_maps_and_ordinary_generation(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_native_fuel_defaults)

    def _exercise_native_fuel_defaults(self, root):
        def raw(value):
            return json.dumps(value).encode()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        git("init", "-q")
        originals, entries = [], []
        with patch.object(port_modules, "ROOT", root):
            for wide in (False, True):
                name = "wide" if wide else "narrow"
                jar = root / f"{name}.jar"
                values = {"demo:pellet": {"burn_time": 6400}, "demo:oak": {"burn_time": 300}}
                selected = ["demo:pellet"]
                before = dict(namespace="demo", item_fuels=selected)
                if wide:
                    values.update({"demo:maximum": {"burn_time": 2147483647},
                                   "demo:held": {"burn_time": 65536}})
                    selected.extend(["demo:maximum", "demo:held"])
                    before.update(release_fuels={"neoforge_map": port_item_maps.FUEL},
                                  admitted_above_u16=["demo:maximum"], held_above_u16=["demo:held"])
                else:
                    values["demo:straw"] = {"burn_time": 100}
                    selected.append("demo:straw")
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("META-INF/neoforge.mods.toml",
                                     'modLoader="javafml"\n[[mods]]\nmodId="demo"\nversion="1"\n')
                    archive.writestr("data/" + port_item_maps.FUEL, raw({"values": values}))
                    archive.writestr("assets/demo/blockstates/oak.json", raw({
                        "variants": {"": {"model": "minecraft:block/stone"}}}))
                release = Release(jar, normalize=False)
                after = dict(before, native_item_fuel_defaults=True)
                old_maps = port_item_maps.reviewed(release, before)
                new_maps = port_item_maps.reviewed(release, after)
                self.assertEqual(new_maps, old_maps)
                old_rust = port_item_maps.module(old_maps, standalone=True)
                new_rust = port_item_maps.module(new_maps, standalone=True, native_item_fuel_defaults=True)
                self.assertEqual(new_rust, port_item_maps.render_locked_native_item_fuel_defaults(
                    old_rust, before, after))
                self.assertTrue(new_rust.startswith(old_rust))
                suffix = new_rust[len(old_rust):]
                self.assertIn(b'item_fuel(id).map(|burn_time|', suffix)
                self.assertIn(
                    b'        (\n            "minecraft:cooking_fuel",\n'
                    b'            fastnbt::nbt!({"burn_time": burn_time}),\n        )\n', suffix)
                self.assertIn(b'return Ok(None);', suffix)
                self.assertNotIn(b'"count"', suffix)
                self.assertIn(b'"id", fastnbt::Value::String(carrier.into())', suffix)
                if wide:
                    self.assertIn(b'"demo:maximum" => Some(2147483647)', old_rust)
                    self.assertNotIn(b'"demo:held" => Some(', old_rust)
                self.assertEqual(list(port_item_maps.steps(old_maps)), list(port_item_maps.steps(new_maps)))
                for invalid in (dict(after, native_item_fuel_defaults=False),
                                dict(after, native_item_fuel_defaults="true"),
                                dict(after, item_fuels=["demo:oak"])):
                    with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                        port_item_maps.render_locked_native_item_fuel_defaults(old_rust, before, invalid)
                bad = old_rust.replace(b'"demo:pellet" => Some(6400)', b'"demo:pellet" => Some(0)', 1)
                self.assertNotEqual(bad, old_rust)
                with self.assertRaises(ValueError):
                    port_item_maps.render_locked_native_item_fuel_defaults(bad, before, after)
                with self.assertRaises(ValueError):
                    port_item_maps.render_locked_native_item_fuel_defaults(new_rust, before, after)
                with self.assertRaises(ValueError):
                    port_item_maps.module(new_maps, standalone=False, native_item_fuel_defaults=True)
                with self.assertRaises(ValueError):
                    port_item_maps.reviewed(release, dict(before, native_item_fuel_defaults=1))
                port = root / "mods" / name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n', encoding="utf-8")
                rule = port / "maps-rules.json"
                rule.write_bytes(raw(before))
                (port / "models-rules.json").write_bytes(raw({"demo:oak": [""]}))
                port_modules.initial_modules(port, jar, ["maps", "models"], expected=release.sha256, write=True)
                entry = {"port": str(port), "jar": str(jar)}
                port_modules.refresh([entry], ["maps", "models"], write=True, explicit=True)
                output, lock = port / port_item_maps.OUTPUT, port / port_modules.LOCK
                self.assertEqual(output.read_bytes(), old_rust)
                prior_lock = lock.read_bytes()
                model = port / json.loads(prior_lock)["modules"]["models"]["path"]
                originals.append(dict(port=port, rule=rule, output=output, lock=lock, old=old_rust,
                                      new=new_rust, prior_lock=prior_lock, after=after, sibling=model,
                                      sibling_raw=model.read_bytes(), entry=entry))
                entries.append({"port": str(port)})
            revision = commit("protected old item maps")
            git("update-ref", "refs/remotes/origin/main", revision)
            for row in originals:
                row["rule"].write_bytes(raw(row["after"]))
            commit("reviewed standalone native fuel wire binding")
            render = port_modules.render_locked_native_item_fuel_defaults
            last = originals[-1]
            for path, prior in ((last["sibling"], last["sibling_raw"]),
                                (last["rule"], last["rule"].read_bytes())):
                path.write_bytes(prior + b"\n")
                with self.assertRaises(ValueError):
                    render(entries, revision, write=True)
                path.write_bytes(prior)
            last["output"].write_bytes(last["new"])
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                render(entries, revision, write=True)
            last["output"].write_bytes(last["old"])
            for row in originals:
                self.assertEqual((row["output"].read_bytes(), row["lock"].read_bytes()),
                                 (row["old"], row["prior_lock"]))
            manifest = root / "native-fuel-ports.json"
            manifest.write_bytes(raw(entries))
            argv = ["--render-locked-native-item-fuel-defaults", str(manifest), "--prior-commit",
                    revision, "--json"]
            reports = []
            for args, status in ((argv, 1), ([*argv, "--write"], 0), (argv, 0)):
                with redirect_stdout(io.StringIO()) as report:
                    self.assertEqual(port_batch.main(args), status)
                reports.append(json.loads(report.getvalue()))
            self.assertEqual(reports[0], reports[1])
            self.assertFalse(reports[1]["fresh_archive_verified"])
            self.assertTrue(all(row["changes"] == [] for row in reports[2]["ports"]))
            for row, result in zip(originals, reports[1]["ports"], strict=True):
                self.assertEqual(result["changes"], [port_item_maps.OUTPUT, port_modules.LOCK])
                self.assertEqual(row["output"].read_bytes(), row["new"])
                self.assertEqual(row["sibling"].read_bytes(), row["sibling_raw"])
                prior = json.loads(row["prior_lock"])
                actual = json.loads(row["lock"].read_bytes())
                self.assertEqual(actual, {**prior, "modules": {**prior["modules"], "maps": {
                    **prior["modules"]["maps"], "sha256": hashlib.sha256(row["new"]).hexdigest(),
                    "rules": {"maps-rules.json": hashlib.sha256(row["rule"].read_bytes()).hexdigest()},
                }}})
                self.assertEqual(port_modules.refresh([row["entry"]])[0]["changes"], [])


    def test_forge_tag_fuel_never_treats_nonflammable_or_conditional_wood_as_positive(self):
        with tempfile.TemporaryDirectory() as root:
            path=Path(root)/"woods.jar"
            with zipfile.ZipFile(path,"w") as z:
                z.writestr("META-INF/mods.toml",'modLoader="javafml"\n[[mods]]\nmodId="demo"\n'
                    '[[dependencies.demo]]\nmodId="forge"\nmandatory=true\nversionRange="[47.0,)"')
                z.writestr("pack.mcmeta",'{"pack":{"pack_format":15}}')
                z.writestr("data/minecraft/tags/items/wooden_doors.json",json.dumps({"values":["demo:oak","demo:warped"]}))
                z.writestr("data/minecraft/tags/items/non_flammable_wood.json",json.dumps({"values":["demo:warped"]}))
                z.writestr("assets/demo/blockstates/oak.json","{}")
            release=Release(path);policy=dict(namespace="demo",release_fuels={"forge_1_20_1_item_tags":["wooden_doors"]})
            self.assertEqual(port_item_maps.reviewed(release,policy)["block_fuels"],{"demo:oak":200})
            for patch in ({"replace":True},{"values":["#demo:nested"]},{"forge:conditions":[]}):
                tag="minecraft/tags/item/wooden_doors.json"
                old=release.data[tag];release.data[tag]=(dict(old[0],**patch),b"")
                with self.assertRaises(ValueError):
                    port_item_maps.reviewed(release,policy)
                release.data[tag]=old


class ModuleUpdates(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_modules, "ROOT", self.root))
        self.old = self.jar("old", 2)
        self.new = self.jar("new", 7)
        self.port = self.project("demo")
        self.output = self.port / "src/release_spawns.rs"
        self.lock = self.port / port_modules.LOCK

    def jar(self, name, weight, *, bay=True, mod="demo"):
        jar = self.root / (name + ".jar")
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("fabric.mod.json", json.dumps(dict(id=mod)))
            for biome in (["bay", "lake"] if bay else ["lake"]):
                release.writestr(f"data/demo/worldgen/biome/{biome}.json", json.dumps(dict(
                    spawners=dict(water_ambient=[dict(type="demo:eel", weight=weight, minCount=1, maxCount=2)]))))
        return str(jar)

    def project(self, name):
        port = self.root / "mods" / name
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
        (port / "src/lib.rs").write_text("mod release_spawns;\n")
        rules = port / "spawn-rules.json"
        rules.write_text('{"demo:eel":{"location":"in_water","carrier_rules":false}}')
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([self.old, "--port", str(port), "--spawns", str(rules), "--write"]), 0)
        return port

    def adopt(self, port, write=True):
        return port_modules.refresh([dict(jar=self.old, port=str(port))], ["spawn"], write=write, explicit=True)

    def update(self, *ports, jar=None, against=None, write=True):
        entries = [dict(port=str(p), jar=jar or self.new, against=against or self.old) for p in ports]
        return port_modules.refresh(entries, write=write)

    def test_adopt_reproducible_machine_wrapper_from_a_pinned_family(self):
        jar = self.root / "charger.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            z.writestr("data/demo/recipe/charging/single.json", '{"type":"demo:charging"}')
        rules = dict(rust_module="charging", book="Book", loader="items",
                     return_generation=True, types=["demo:charging"])
        (self.port / "machine-rules.json").write_text(json.dumps(rules))
        module = self.port / port_recipes.MACHINE_MODULE
        release = Release(jar, normalize=False)
        module.write_bytes(port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, rules)))
        result = port_modules.refresh([dict(jar=str(jar), port=str(self.port))],
                                      ["machine"], write=True, explicit=True)
        self.assertEqual(result[0]["modules"], ["machine"])
        self.assertEqual(port_modules.read_lock(self.port)["sha256"], release.sha256)
        self.assertIn("item_recipe_book::<Book>", module.read_text())
        self.assertIn("Option<(u64, Arc<Book>)>", module.read_text())
        with self.assertRaisesRegex(ValueError, "missing in pinned release"):
            port_recipes.machine_recipe_policy(release, dict(rules, types=["demo:unobserved"]))
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, rust_module="other::arbitrary"))
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, ingredient="guess"))
        plain = port_recipes.machine_recipe_module(rules)
        strict = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, ingredient="item_tag_union")))
        legacy = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, ingredient="legacy_create_union")))
        self.assertTrue(strict.startswith(plain))
        self.assertTrue(legacy.startswith(plain))
        self.assertIn(b"append_ingredient(entry, tags, items)?;", strict)
        self.assertIn(b'items.extend(tags(value.get("tag")?.as_str()?));', strict)
        self.assertNotIn(b"strip_prefix", strict)
        self.assertIn(b"append_ingredient(entry, tags, items);", legacy)
        self.assertIn(b"strip_prefix('#')", legacy)
        self.assertIn(b'format!("minecraft:{id}")', legacy)
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, result="coerce"))
        wrapped = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="legacy_wrapped")))
        single = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="fields_f32")))
        double = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="fields_f64")))
        self.assertIn(b"Wrapped { item: ResultItem }", wrapped)
        self.assertIn(b'value.as_f64()? as f32', single)
        self.assertIn(b'Option<(&str, i32, f64)>', double)
        self.assertNotIn(b'as f32', double)
        for emitted in (wrapped, single, double):
            self.assertTrue(emitted.startswith(plain))

    def test_unified_machine_codecs_delegate_but_legacy_output_is_stable(self):
        jar = self.root / "codecs.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            for _, family, _, _ in port_recipes.MACHINE_CODECS.values():
                ns, name = family.split(":")
                z.writestr(f"data/{ns}/recipe/machine.json", json.dumps({"type": family}))
        release = Release(jar, normalize=False)
        for codec, (loader, family, ingredient, result) in port_recipes.MACHINE_CODECS.items():
            with self.subTest(codec=codec):
                old = dict(rust_module="recipes", book="Book", loader=loader,
                           return_generation=False, types=[family], ingredient=ingredient, result=result)
                new = {k: v for k, v in old.items() if k not in ("ingredient", "result")}
                new["codec"] = codec
                old_rust = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, old))
                rendered = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, new))
                # Old locked transitional adapters remain self-contained.
                self.assertNotIn(b"moddedmc_processing_results", old_rust)
                self.assertNotIn(b"moddedmc_processing_ingredients", old_rust)
                self.assertIn(b"fn append_ingredient(", old_rust)
                # Named releases bind an envelope but do not generate another decoder.
                self.assertNotIn(b"fn append_ingredient(", rendered)
                self.assertNotIn(b"fastnbt::", rendered)
                self.assertIn(b"item_template as result_template, roll_processing_count", rendered)
                self.assertEqual(rendered.count(b"moddedmc_processing_ingredients::RecipeInput::compile("), 1)
                self.assertIn(b"moddedmc_processing_results::predicate_stack(", rendered)
                self.assertIn(b"moddedmc_processing_results::predicate_component,", rendered)
                self.assertIn(
                    b"append_legacy_processing as append_ingredient" if codec == "create_processing"
                    else b"strict_item_tag_union as ingredient_items",
                    rendered,
                )
                if codec == "charging":
                    self.assertIn(b"pub(crate) use moddedmc_processing_results::result_fields;", rendered)
                elif codec == "energising":
                    self.assertIn(b"Some((id, count, chance as f32))", rendered)
                if codec == "create_processing":
                    self.assertIn(b'#[serde(alias = "heatRequirement")]', rendered)
                    self.assertIn(b'single_recipe_input(&self.ingredients, self.ingredient.as_ref())', rendered)
                else:
                    self.assertIn(f'== "{family}"'.encode(), rendered)
                    self.assertIn(b'single_recipe_input(self.raw.get("ingredients")?.as_array()?, None)', rendered)
                    cap = 16 if codec == "charging" else 4
                    self.assertIn(f'bounded_recipe_results(results, {cap})'.encode(), rendered)
                    self.assertEqual(b'None => Some(0)' in rendered, codec == "energising")
                with self.assertRaisesRegex(ValueError, "one reviewed machine codec"):
                    port_recipes.machine_recipe_policy(release, dict(new, ingredient=ingredient))
                other = next(x[1] for x in port_recipes.MACHINE_CODECS.values() if x[1] != family)
                with self.assertRaisesRegex(ValueError, "released recipe family"):
                    port_recipes.machine_recipe_policy(release, dict(new, types=[other]))
                native = codec == "create_processing"
                profile = "exclude_manual_only" if native else "all"
                policy = port_recipes.machine_recipe_policy(release, dict(new, file_policy=profile))
                walk = port_recipes.machine_recipe_module(policy)
                self.assertTrue(walk.endswith(port_recipes.machine_codec_module(new).encode()))
                self.assertIn(b'_manual_only.json' if native else b'item_recipe_book_filtered', walk)
                with self.assertRaisesRegex(ValueError, "resource policy"):
                    port_recipes.machine_recipe_policy(
                        release, dict(new, file_policy="all" if native else "exclude_manual_only"))
                with self.assertRaisesRegex(ValueError, "resource policy"):
                    port_recipes.machine_recipe_policy(release, dict(old, file_policy=profile))

    def test_map_refresh_expands_local_fuel_tags_and_protects_removed_entries(self):
        def release(name, ticks, remove):
            path = self.root / (name + ".jar")
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("fabric.mod.json", json.dumps({"id": "demo"}))
                z.writestr("data/demo/tags/item/cabinets.json",
                           json.dumps({"values": ["demo:oak", "demo:crimson"]}))
                z.writestr("data/" + port_item_maps.FUEL, json.dumps({
                    "values": {"#demo:cabinets": {"burn_time": ticks}}, "remove": remove}))
                for key in ("oak", "crimson"):
                    z.writestr("assets/demo/blockstates/" + key + ".json", "{}")
            return str(path)

        policy = self.port / "maps-rules.json"
        policy.write_text(json.dumps(dict(namespace="demo", tags=["demo:cabinets"])))
        old = release("original", 200, ["demo:crimson"])
        new = release("changed", 300, ["demo:crimson"])
        output = self.port / port_item_maps.OUTPUT
        with redirect_stdout(io.StringIO()):
            port_item_maps.main([old, "--port", str(self.port), "--write", "--scenario", str(self.root / "maps.txt")])
        self.assertNotIn("crimson", output.read_text())
        self.assertIn('lit=false] if data block', (self.root / "maps.txt").read_text())
        port_modules.refresh([dict(port=str(self.port), jar=old)], ["maps"], write=True, explicit=True)
        self.update(self.port, jar=new, against=old)
        self.assertIn('("demo:oak", 300)', output.read_text())
        with self.assertRaisesRegex(ValueError, "review retired or reclassified"):
            self.update(self.port, jar=release("retired", 300, []), against=new)
        self.assertNotIn("crimson", output.read_text())

    def test_adoption_and_update_preserve_manual_code_and_resume_before_lock_publication(self):
        args = [self.old, "--port-dir", str(self.port), "--modules", "--adopt", "spawn"]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_batch.main(args), 1)
            self.assertFalse(self.lock.exists())
            self.assertEqual(port_batch.main([*args, "--write"]), 0)
            self.assertEqual(port_batch.main([self.old, "--port-dir", str(self.port), "--plan"]), 0)
            self.assertEqual(port_batch.main([self.new, "--port-dir", str(self.port), "--plan"]), 1)
        original = self.lock.read_bytes()
        manual = self.port / "src/lib.rs"
        manual.write_text("// keep this work\n")
        with self.assertRaisesRegex(ValueError, "recorded release"):
            self.update(self.port, against=self.new)
        preview, = self.update(self.port, write=False)
        self.assertEqual(preview["changes"], ["src/release_spawns.rs", "module-lock.json"])
        self.assertIn("weight: 2,", self.output.read_text())
        self.update(self.port)
        self.assertIn("weight: 7,", self.output.read_text())
        self.lock.write_bytes(original)
        resumed, = self.update(self.port)
        self.assertEqual(resumed["changes"], ["module-lock.json"])
        replay, = self.update(self.port)
        self.assertFalse(replay["changes"])
        self.assertEqual(manual.read_text(), "// keep this work\n")
        self.assertFalse((self.port / "release-lock.json").exists())

    def test_guard_every_port_before_writing_any_of_them(self):
        other = self.project("other")
        self.adopt(self.port)
        self.adopt(other)
        source = other / "src/release_spawns.rs"
        original = source.read_bytes()
        source.write_text("// changed")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            self.update(self.port, other)
        self.assertIn("weight: 2,", self.output.read_text())
        self.assertEqual(source.read_text(), "// changed")
        source.unlink()
        with self.assertRaisesRegex(ValueError, "missing reviewed file"):
            self.update(other)
        source.write_bytes(original)
        policy = other / "spawn-rules.json"
        policy.write_text(policy.read_text().replace("false", "true"))
        with self.assertRaisesRegex(ValueError, "recorded policy"):
            self.update(other)
        policy.unlink()
        with self.assertRaisesRegex(ValueError, "missing rules"):
            self.update(other)
        self.assertEqual(source.read_bytes(), original)

    def test_generator_refresh_is_scoped_to_unchanged_reviewed_inputs(self):
        other = self.project("second")
        for port in (self.port, other):
            self.adopt(port)
        entries = [dict(port=str(port), jar=self.old) for port in (self.port, other)]
        manifest = self.root / "ports.json"
        manifest.write_text(json.dumps(entries))
        args = [str(manifest), "--modules", "--regenerate", "spawn"]
        old = self.output.read_bytes()
        lock = self.lock.read_bytes()
        manual = self.port / "src/lib.rs"
        manual.write_text("// optimized by hand")
        source = other / "src/release_spawns.rs"
        policy = other / "spawn-rules.json"
        rules = policy.read_bytes()
        optimized = b"// reviewed generator change\n" + old
        with patch.object(port_spawns, "module", return_value=optimized), redirect_stdout(io.StringIO()):
            self.assertEqual(port_batch.main(args), 1)
            with self.assertRaisesRegex(ValueError, "generator changed"):
                port_modules.refresh(entries, write=True)
            with self.assertRaisesRegex(ValueError, "recorded release"):
                port_modules.refresh([dict(entries[0], jar=self.new)], regenerate=["spawn"], write=True)
            source.write_text("// local tuning")
            with self.assertRaisesRegex(ValueError, "locally edited"):
                port_modules.refresh(entries, regenerate=["spawn"], write=True)
            self.assertEqual(source.read_text(), "// local tuning")
            source.write_bytes(old)
            policy.write_bytes(rules.replace(b"false", b"true"))
            with self.assertRaisesRegex(ValueError, "policy changed"):
                port_modules.refresh(entries, regenerate=["spawn"], write=True)
            policy.write_bytes(rules)
            with self.assertRaisesRegex(ValueError, "no reviewed output"):
                port_modules.refresh(entries, regenerate=["spawn", "motion"], write=True)
            self.assertEqual(self.output.read_bytes(), old)
            self.assertEqual(self.lock.read_bytes(), lock)
            self.assertEqual(port_batch.main([*args, "--write"]), 0)
            self.assertEqual(port_batch.main(args), 0)
        self.assertEqual(self.output.read_text(), optimized.decode().replace("\r\n", "\n"))
        self.assertEqual(source.read_bytes(), self.output.read_bytes())
        self.assertNotEqual(self.lock.read_bytes(), lock)
        self.assertEqual(manual.read_text(), "// optimized by hand")

    def test_require_review_for_retired_spawns_edits_and_tampered_paths(self):
        data = self.output.read_bytes()
        self.output.write_text("// manual")
        with self.assertRaisesRegex(ValueError, "exact generated match"):
            self.adopt(self.port)
        self.assertFalse(self.lock.exists())
        self.output.write_bytes(data)
        self.adopt(self.port)
        with self.assertRaisesRegex(ValueError, "retired spawn"):
            self.update(self.port, jar=self.jar("removed", 4, bay=False))
        with self.assertRaisesRegex(ValueError, "identity changed"):
            self.update(self.port, jar=self.jar("changed", 4, mod="other"))
        old = json.loads(self.lock.read_bytes())
        old["modules"]["spawn"]["path"] = "../lib.rs"
        self.lock.write_text(json.dumps(old))
        with self.assertRaisesRegex(ValueError, "invalid spawn path"):
            self.update(self.port)
        with self.assertRaisesRegex(ValueError, "directly under mods"):
            self.update(self.root)
        self.assertEqual(self.output.read_bytes(), data)

    def test_edit_during_another_ports_analysis_is_preserved(self):
        second = self.project("second")
        self.adopt(self.port)
        self.adopt(second)
        prepare = port_modules.prepare

        def concurrent(port, *args):
            if port == second:
                self.output.write_text("// work in progress")
            return prepare(port, *args)

        with patch.object(port_modules, "prepare", side_effect=concurrent):
            with self.assertRaisesRegex(ValueError, "inputs changed"):
                self.update(self.port, second)
        self.assertEqual(self.output.read_text(), "// work in progress")
        self.assertIn("weight: 2,", (second / "src/release_spawns.rs").read_text())


class BatchRegistrationProcessProof(JavaFixture):
    REUSE_READER_PROCESS = False

    def class_frames(self):
        self.compile_fixture({
            "trial/Owner": """
                public class Owner {
                    private final int value = 12;
                    public Owner() {}
                    public int get() { return value; }
                    private static int privateValue() { return 27; }
                }""",
            "trial/Other": """
                public class Other {
                    public static int answer() { return 42; }
                }""",
        })
        frames = []
        for owner in ("trial/Owner", "trial/Other"):
            raw = (self.root / (owner + ".class")).read_bytes()
            frames.append(bytearray(struct.pack(">I", len(raw)) + raw))
        return frames

    def test_actual_one_jvm_preserves_four_existing_reader_modes_and_nested_scope(self):
        first, second = self.class_frames()
        grouped = first + struct.pack(">i", -1) + second
        requests = [
            (first, ("--tables",)),
            (second, ("--typed-tables", "--private-members")),
            (grouped, ("--tables", "--source-digest")),
            (grouped, ("--index-views", "--tables", "--factory-receivers",
                       "--settings-facades")),
        ]
        java = port_classfile._resolve_jdk_tool("java")
        prefix = [java, "-Xmx256m", "-Xlog:all=off:stdout",
                  "-Xlog:all=warning:stderr"]
        with patch.object(port_classfile.subprocess, "run",
                          wraps=port_classfile.subprocess.run) as cold_launches:
            expected = [port_classfile.read_classes("ReadRegistrations", frames, *options)
                        for frames, options in requests]
            java_commands = [call.args[0] for call in cold_launches.call_args_list
                             if call.args[0][0] == java]
            self.assertEqual([cmd[:4] for cmd in java_commands], [prefix] * len(requests))
        # The standalone baseline already compiled exactly this local helper.
        # Count actual OS process starts, not mocked reader results.
        with patch.object(port_classfile.subprocess, "Popen",
                          wraps=port_classfile.subprocess.Popen) as launches:
            with port_factory_receivers.reuse_class_tables():
                first_rows = port_classfile.read_classes("ReadRegistrations", first, "--tables")
                scope = port_classfile._REGISTRATION_PROCESS.get()
                worker = scope["worker"]
                child = worker.child
                with port_factory_receivers.reuse_class_tables():
                    rest = [port_classfile.read_classes("ReadRegistrations", frames, *options)
                            for frames, options in requests[1:]]
                    self.assertIs(scope["worker"].child, child)
                again = port_classfile.read_classes("ReadRegistrations", first, "--tables")
                self.assertIs(scope["worker"].child, child)
                self.assertEqual(launches.call_count, 1)
                self.assertEqual(launches.call_args.args[0][:4], prefix)
                self.assertEqual([first_rows, *rest], expected)
                self.assertEqual(again, expected[0])
                self.assertIsNone(child.poll())
            self.assertIsNotNone(child.poll())
        self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
        self.assertIsNone(worker.child)

    def test_large_bidirectional_stream_keeps_every_actual_release_boundary(self):
        frame, _ = self.class_frames()
        # Fill both pipe directions; a write-then-read implementation can
        # deadlock here even though individual class selection is tiny.
        count = max(256, (256 << 10) // len(frame))
        frames = bytearray(struct.pack(">i", -1)).join([frame] * count)
        expected = port_classfile.read_classes("ReadRegistrations", frames, "--tables")
        self.assertGreater(len(frames), 128 << 10)
        self.assertGreater(sum(len(line) + 1 for line in expected), 64 << 10)
        self.assertEqual(expected.count("="), count - 1)
        before = bytes(frames)
        with port_factory_receivers.reuse_class_tables():
            actual = port_classfile.read_classes("ReadRegistrations", frames, "--tables")
        self.assertEqual(bytes(frames), before)
        self.assertEqual(actual, expected)

    def test_dead_idle_process_is_restarted_before_the_next_valid_request(self):
        first, second = self.class_frames()
        expected = port_classfile.read_classes("ReadRegistrations", second, "--tables")
        with port_factory_receivers.reuse_class_tables():
            port_classfile.read_classes("ReadRegistrations", first, "--tables")
            scope = port_classfile._REGISTRATION_PROCESS.get()
            old = scope["worker"]
            child = old.child
            # A dead idle helper owns no unfinished request. Recreate it as
            # the standalone reader would, not fail the next valid selection.
            child.kill()
            child.wait(timeout=10)
            self.assertEqual(port_classfile.read_classes("ReadRegistrations", second, "--tables"), expected)
            self.assertIsNone(old.child)
            self.assertIsNot(scope["worker"], old)
            self.assertIsNone(scope["worker"].child.poll())

    def test_actual_failed_request_is_not_reused_or_returned_partially(self):
        first, second = self.class_frames()
        expected = port_classfile.read_classes("ReadRegistrations", second, "--tables")
        emitted = port_classfile.read_classes("ReadRegistrations", first, "--tables")
        # Deliberately cross at least TWO output chunks before the bad class.
        # An invalid frame at the start alone would not prove that actual
        # already-sent rows are discarded when the final fence is lost.
        weight = sum(len(line) + 1 for line in emitted)
        self.assertGreater(weight, 0)
        count = (128 << 10) // weight + 1
        broken = bytearray(struct.pack(">i", -1)).join([first] * count)
        broken += struct.pack(">iI", -1, 4) + b"BAD!"
        before = bytes(broken)
        with self.assertRaisesRegex(ValueError, "JDK 25\\+ ReadRegistrations failed") as cold_error:
            port_classfile.read_classes("ReadRegistrations", broken, "--tables")
        marker = 'Exception in thread "main" '
        def diagnostic(error):
            message = str(error)
            self.assertIn(marker, message)
            return message.split(marker, 1)[1].splitlines()[0]
        # JAVA_TOOL_OPTIONS produces real startup stderr even on a successful
        # parser. The next failed request must expose its own exception, not
        # accidentally prepend that already-completed startup diagnostic.
        options = (os.environ.get("JAVA_TOOL_OPTIONS", "") + " -Dmoddedmc.readerFixture=1").strip()
        with patch.dict(os.environ, {"JAVA_TOOL_OPTIONS": options}), port_factory_receivers.reuse_class_tables():
            port_classfile.read_classes("ReadRegistrations", first, "--tables")
            scope = port_classfile._REGISTRATION_PROCESS.get()
            worker = scope["worker"]
            failed_child = worker.child
            self.assertGreater(worker.error_at, 0)
            with self.assertRaisesRegex(ValueError, "JDK 25\\+ ReadRegistrations failed") as warm_error:
                port_classfile.read_classes("ReadRegistrations", broken, "--tables")
            self.assertNotIn("moddedmc.readerFixture", str(warm_error.exception))
            self.assertEqual(diagnostic(warm_error.exception), diagnostic(cold_error.exception))
            self.assertEqual(bytes(broken), before)
            self.assertIsNone(worker.child)
            self.assertIsNotNone(failed_child.poll())
            self.assertEqual(port_classfile.read_classes("ReadRegistrations", second, "--tables"), expected)
            self.assertIsNot(scope["worker"], worker)


    def test_actual_grouped_and_multiview_inputs_stream_original_buffers(self):
        first, second = self.class_frames()
        a, b, empty = (port_items.Registrations() for _ in range(3))
        a.classes, b.classes = first, second
        repeat = ((128 << 10) + 4) // (len(first) + len(second) + 12) + 1
        groups = [a, empty, b] * repeat
        views = [a, b] * 12
        modes = ("--tables", "--factory-receivers", "--settings-facades")
        batch = port_classfile.GroupedRegistrationFrames(reg.classes for reg in groups)
        self.assertGreater(len(batch), 128 << 10)
        self.assertIs(batch.groups[0], first)
        self.assertIs(batch.groups[1], empty.classes)
        self.assertIs(batch.groups[2], second)
        original = bytes(first), bytes(second)
        expected = list(port_items.method_groups(groups, "--tables"))
        expected_views = list(port_items.method_views(views, modes))
        # Actual cold vs warm JDK tables. An assertion here would be a
        # production-path aggregate copy, not a mocked parser output.
        with (port_factory_receivers.reuse_class_tables(),
              patch.object(port_classfile.GroupedRegistrationFrames, "contiguous",
                           side_effect=AssertionError("aggregate registration input copied"))):
            self.assertEqual(list(port_items.method_groups(groups, "--tables")), expected)
            worker = port_classfile._REGISTRATION_PROCESS.get()["worker"]
            self.assertEqual(list(port_items.method_views(views, modes)), expected_views)
            self.assertIs(port_classfile._REGISTRATION_PROCESS.get()["worker"], worker)
        self.assertEqual((bytes(first), bytes(second)), original)
        self.assertEqual(empty.classes, b"")

    def test_actual_segmented_partial_output_failure_reaps_worker(self):
        first, second = self.class_frames()
        expected = port_classfile.read_classes("ReadRegistrations", second, "--tables")
        emitted = port_classfile.read_classes("ReadRegistrations", first, "--tables")
        weight = sum(len(line) + 1 for line in emitted)
        self.assertGreater(weight, 0)
        count = (128 << 10) // weight + 1
        malformed = struct.pack(">I", 4) + b"BAD!"
        grouped = port_classfile.GroupedRegistrationFrames([first] * count + [malformed])
        original = bytes(first), bytes(second)
        with (port_factory_receivers.reuse_class_tables(),
              patch.object(port_classfile.GroupedRegistrationFrames, "contiguous",
                           side_effect=AssertionError("aggregate registration input copied"))):
            port_classfile.read_classes("ReadRegistrations", first, "--tables")
            scope = port_classfile._REGISTRATION_PROCESS.get()
            worker = scope["worker"]
            child = worker.child
            with self.assertRaisesRegex(ValueError, r"JDK 25\+ ReadRegistrations failed"):
                port_classfile.read_classes("ReadRegistrations", grouped, "--tables")
            self.assertIsNone(worker.child)
            self.assertIsNotNone(child.poll())
            valid = port_classfile.GroupedRegistrationFrames([second])
            self.assertEqual(port_classfile.read_classes("ReadRegistrations", valid, "--tables"), expected)
            self.assertIsNot(scope["worker"], worker)
        self.assertEqual((bytes(first), bytes(second)), original)


class MultiRegistrationIndexViews(JavaFixture):
    modes = {"--tables": "<type>", "--factory-services": "<factory-service>",
             "--settings-facades": "<settings-facade>"}

    def make_jar(self):
        self.compile_fixture({
            "trial/Provider": """
                public interface Provider {
                    String selected(String input);
                }""",
            "trial/Owner": """
                public class Owner implements Provider {
                    private final String value;
                    public Owner(String value) { this.value = value; }
                    public String selected(String input) { return value + input; }
                    public static Provider make() { return new Owner("x"); }
                }""",
        })
        jar = self.root / "multi-index.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            for name in ("trial/Owner.class", "trial/Provider.class"):
                archive.write(self.root / name, name)
        owners = ["trial/Provider", "trial/Owner"]
        return jar, owners

    def test_real_multi_view_stream_is_byte_semantic_ordered_equivalent_and_one_jvm(self):
        jar, owners = self.make_jar()
        hashes = Release(jar, normalize=False).hashes
        with zipfile.ZipFile(jar) as archive:
            expected = {}
            for mode, marker in self.modes.items():
                single = port_factory_receivers.ClassIndex(archive, hashes, {mode: marker})
                single.require(owners)
                expected[mode] = single.tables[mode]
            with patch.object(port_items, "read_classes", wraps=port_items.read_classes) as calls:
                both = port_factory_receivers.ClassIndex(archive, hashes, self.modes)
                both.require(owners)
                self.assertEqual(calls.call_count, 1)
                self.assertEqual(calls.call_args.args[2:], ("--index-views", *self.modes))
            self.assertEqual(both.tables, expected)
            for mode in self.modes:
                self.assertEqual(list(both.tables[mode].items()), list(expected[mode].items()))

    def test_partial_cache_hits_do_not_expand_another_view_or_reparse_hits(self):
        jar, owners = self.make_jar()
        hashes = Release(jar, normalize=False).hashes
        with port_factory_receivers.reuse_class_tables(), zipfile.ZipFile(jar) as archive:
            first = port_factory_receivers.ClassIndex(archive, hashes, {"--tables": "<type>"})
            first.require([owners[0]])
            with (patch.object(port_items, "read_classes", wraps=port_items.read_classes) as calls,
                  patch.object(port_factory_receivers, "Registrations",
                               wraps=port_factory_receivers.Registrations) as frames,
                  patch.object(archive, "read", wraps=archive.read) as members):
                index = port_factory_receivers.ClassIndex(archive, hashes, self.modes)
                index.require(owners)
                self.assertEqual(calls.call_count, 2)
                self.assertEqual(frames.call_count, len(owners))
                self.assertEqual([call.args[2:] for call in calls.call_args_list],
                    [("--tables",), ("--index-views", "--factory-services", "--settings-facades")])
                again = port_factory_receivers.ClassIndex(archive, hashes, self.modes)
                again.require(owners)
                self.assertEqual(calls.call_count, 2)
                # All warm views still verify every original archive member,
                # but never build another raw registration frame.
                self.assertEqual(frames.call_count, len(owners))
                self.assertEqual(members.call_count, 2 * len(owners))
            self.assertEqual(index.tables, again.tables)
            marker = (owners[0], "<type>", "java/lang/Object")
            self.assertIn(marker, again.tables["--tables"])
            index.tables["--tables"][marker].append(("invented",))
            self.assertNotEqual(index.tables["--tables"][marker], again.tables["--tables"][marker])

    def test_multi_output_limit_falls_back_to_unchanged_independent_readers(self):
        jar, owners = self.make_jar()
        regs = []
        with zipfile.ZipFile(jar) as archive:
            for owner in owners:
                reg = port_items.Registrations()
                reg.markers = (b"",)
                reg("class", owner + ".class", archive.read(owner + ".class"))
                regs.append(reg)
        modes = tuple(self.modes)
        expected = list(zip(*(list(port_items.method_groups(regs, mode)) for mode in modes), strict=True))
        actual_read = port_items.read_classes

        def capped(reader, frames, *options):
            if options[0] == "--index-views":
                raise ValueError("Oversized registration index")
            return actual_read(reader, frames, *options)

        with patch.object(port_items, "read_classes", side_effect=capped):
            self.assertEqual(list(port_items.method_views(regs, modes)), expected)

    def test_missing_reordered_or_duplicate_view_fences_never_cross_authority(self):
        jar, owners = self.make_jar()
        reg = port_items.Registrations()
        reg.markers = (b"",)
        with zipfile.ZipFile(jar) as archive:
            reg("class", owners[0] + ".class", archive.read(owners[0] + ".class"))
        modes = ("--tables", "--factory-services")
        row = "trial/Provider\t<type>\tjava/lang/Object"
        for lines in ([row], ["@view:1", row], ["@view:0", row, "@view:0", row],
                      ["@view:0", row, row, "@view:1"], ["@view:0", row],
                      ["@view:0", "@view:1", "=", "@view:0", "@view:1"]):
            with (self.subTest(lines=lines), patch.object(port_items, "read_classes", return_value=lines),
                  self.assertRaises(ValueError)):
                list(port_items.method_views([reg], modes))



class SharedReleaseClassMembers(unittest.TestCase):
    def test_actual_verified_raw_and_normalized_releases_share_one_class_inventory(self):
        import port_crop_interactions
        import port_effects

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "release-classes.jar"
            base = "trial/Base.class"
            paths = (base, "META-INF/versions/not_version/trial/Broad.class",
                     "META-INF/versions/08/trial/Early.class",
                     "META-INF/versions/0009/trial/ZeroPrefix.class",
                     "META-INF/versions/9/trial/Active.class",
                     "META-INF/versions/2147483648/trial/TooBig.class",
                     "META-INF/versions/25/trial/invalid-name.class")
            manifest = "META-INF/MANIFEST.MF"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(manifest, "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.writestr("data/trial/recipe/demo.json", json.dumps({
                    "type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stone"],
                    "result": {"id": "minecraft:gold_ingot", "count": 1}}))
                archive.writestr("assets/trial/models/item/ordinary.json", "{}")
                for path in paths:
                    # Only original path metadata is under test here. No
                    # opaque class bytes are passed to a JDK or treated as code.
                    archive.writestr(path, b"path witness")
            with (reuse_release_metadata(),
                  patch.object(port_classfile, "index_class_members",
                               wraps=port_classfile.index_class_members) as builds):
                raw = Release(jar, normalize=False)
                normalized = Release(jar)
                alternative = Release(jar, basin_bucket=81)
                index = port_classfile.class_members(raw.hashes)
                self.assertIs(index, port_classfile.class_members(normalized.hashes))
                self.assertIs(index, port_classfile.class_members(alternative.hashes))
                self.assertEqual(index.paths, paths)
                self.assertEqual(index.manifests, (manifest,))
                broad = {"trial/Broad", "trial/Early", "trial/ZeroPrefix", "trial/Active",
                         "trial/TooBig", "trial/invalid-name"}
                numeric = broad - {"trial/Broad"}
                self.assertEqual(index.conservative_shadows, broad)
                self.assertEqual(index.numeric_shadows, numeric)
                self.assertEqual(index.jvm_shadows, {"trial/Active"})
                self.assertEqual(port_crop_interactions.versioned_classes(raw.hashes), broad)
                self.assertEqual(list(port_effects.property_class_names(normalized)),
                    [base, "trial/Broad.class", "trial/Early.class", "trial/ZeroPrefix.class",
                     "trial/Active.class", "trial/TooBig.class", "trial/invalid-name.class"])
                with zipfile.ZipFile(jar) as archive:
                    self.assertEqual(port_factory_receivers.versioned_owners(archive, normalized.hashes),
                                     {"trial/Active"})
                    self.assertEqual(port_factory_receivers.versioned_owners(archive, alternative.hashes),
                                     {"trial/Active"})
                # One verified initial class path indexing operation over
                # three actual normalized release instances and all consumers.
                self.assertEqual(builds.call_count, 1)
                normalized.hashes.pop(("class", paths[1]))
                normalized.hashes[("class", "META-INF/versions/25/trial/New.class")] = "new witness"
                mutated = port_classfile.class_members(normalized.hashes)
                self.assertEqual(builds.call_count, 2)
                self.assertEqual(len(raw.hashes), len(normalized.hashes))
                self.assertNotIn("trial/Broad", mutated.conservative_shadows)
                self.assertIn("trial/New", mutated.jvm_shadows)
                self.assertEqual(index.conservative_shadows, broad)
                self.assertIs(index, port_classfile.class_members(raw.hashes))
                third = Release(jar, basin_bucket=81)
                self.assertIs(index, port_classfile.class_members(third.hashes))
                self.assertEqual(builds.call_count, 2)

    def test_real_warm_landing_trade_visitors_use_index_instead_of_reinflating_shadows(self):
        import port_landings
        import port_trades

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "warm.jar"
            base, shadow = "trial/Base.class", "META-INF/versions/25/trial/Base.class"
            lang, item = "assets/trial/lang/en_us.json", "assets/trial/models/item/base.json"
            irrelevant = "assets/trial/blockstates/unused.json"
            with zipfile.ZipFile(path, "w") as archive:
                for name, raw in ((base, b"class witness"), (shadow, b"alternate class witness"),
                                  (lang, "{}"), (item, "{}"), (irrelevant, "{}")):
                    archive.writestr(name, raw)
            reads, original_read = [], zipfile.ZipFile.read

            def counted(archive, entry, *args, **kwargs):
                reads.append(entry.filename if isinstance(entry, zipfile.ZipInfo) else entry)
                return original_read(archive, entry, *args, **kwargs)

            with reuse_release_metadata():
                release = Release(path, normalize=False)
                with patch.object(zipfile.ZipFile, "read", counted):
                    landings = port_landings.scan(path, expected=release.sha256)
                    trades, _ = port_trades.scan(path, expected=release.sha256)
                self.assertEqual(landings["overrides"], {})
                self.assertEqual(trades["offers"], [])
                self.assertEqual(reads, [base, lang, item, base, lang, item])
                self.assertIn("trial/Base", port_classfile.class_members(release.hashes).numeric_shadows)
            # The selected rebound owner still refuses an alternate class,
            # even though the verified shadow bytes are not re-read warm.
            rebound = Path(tmp) / "rebound.jar"
            with zipfile.ZipFile(rebound, "w") as archive:
                archive.writestr(base, port_landings.REBOUND.encode())
                archive.writestr(shadow, b"alternate")
                archive.writestr(irrelevant, "{}")
            reads.clear()
            with reuse_release_metadata():
                Release(rebound, normalize=False)
                with (patch.object(zipfile.ZipFile, "read", counted),
                      self.assertRaisesRegex(ValueError, "version-dependent")):
                    port_landings.rebound_profile(rebound, "trial/Base")
                self.assertEqual(reads, [base])

    def test_optional_index_memory_failure_does_not_change_verified_hashes(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "small.jar"
            raw = b"actual path witness"
            path = "trial/Root.class"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(path, raw)
            with reuse_release_metadata(), patch.object(port_classfile, "index_class_members", side_effect=MemoryError):
                first = Release(jar, normalize=False)
                repeated = Release(jar, normalize=False)
            self.assertEqual(first.hashes, {("class", path): hashlib.sha256(raw).hexdigest()})
            self.assertEqual(first.hashes, repeated.hashes)
            self.assertEqual(port_classfile.class_members(first.hashes).paths, (path,))

    def test_mutable_hash_mapping_api_and_plain_fallback_preserve_shadow_strengths(self):
        base = ("class", "trial/Root.class")
        old = ("class", "META-INF/versions/9/trial/Former.class")
        new = ("class", "META-INF/versions/25/trial/Later.class")
        initial = port_classfile.IndexedReleaseHashes({base: "1", old: "2"})
        original = port_classfile.class_members(initial)
        self.assertEqual(original.jvm_shadows, {"trial/Former"})
        for mutate in (lambda h: h.__setitem__(new, "3"), lambda h: h.__delitem__(old),
                       lambda h: h.clear(), lambda h: h.pop(old), lambda h: h.popitem(),
                       lambda h: h.setdefault(new, "3"), lambda h: h.update({new: "3"}),
                       lambda h: h.__ior__({new: "3"})):
            cloned = initial.copy()
            self.assertIs(port_classfile.class_members(cloned), original)
            mutate(cloned)
            fresh = port_classfile.class_members(cloned)
            self.assertEqual(fresh, port_classfile.class_members(dict(cloned)))
            self.assertIsNot(fresh, original)
            self.assertEqual(initial, {base: "1", old: "2"})
            self.assertIs(port_classfile.class_members(initial), original)
        broad = port_classfile.class_members({("class", "META-INF/versions/unknown/trial/Shadow.class"): "x"})
        self.assertEqual(broad.conservative_shadows, {"trial/Shadow"})
        self.assertFalse(broad.numeric_shadows)
        self.assertFalse(broad.jvm_shadows)


class DirectEffectApplications(JavaFixture):
    owner = "trial/Applications"
    living = "Lnet/minecraft/world/entity/LivingEntity;"
    effect = "Lnet/minecraft/world/effect/MobEffectInstance;"

    def make_jar(self):
        self.compile_fixture({
            "net/minecraft/core/Holder": "public interface Holder {}",
            "net/minecraft/world/effect/MobEffect": "public class MobEffect {}",
            "net/minecraft/world/effect/MobEffects": """
                import net.minecraft.core.Holder;
                public class MobEffects {
                    public static final Holder MOVEMENT_SLOWDOWN = null;
                    public static final MobEffect WEAKNESS = null;
                }""",
            "net/minecraft/world/effect/MobEffectInstance": """
                import net.minecraft.core.Holder;
                public class MobEffectInstance {
                    public MobEffectInstance(Holder effect, int ticks, int strength) {}
                    public MobEffectInstance(Holder effect, int ticks, int strength, boolean ambient, boolean visible) {}
                    public MobEffectInstance(MobEffect effect, int ticks, int strength, boolean ambient, boolean visible) {}
                }""",
            "net/minecraft/world/entity/LivingEntity": """
                import net.minecraft.world.effect.MobEffectInstance;
                public class LivingEntity {
                    public boolean addEffect(MobEffectInstance effect) { return true; }
                    public boolean m_7292_(MobEffectInstance effect) { return true; }
                }""",
            "trial/Other": """
                import net.minecraft.world.effect.MobEffectInstance;
                public class Other { public boolean addEffect(MobEffectInstance e) { return true; } }""",
            self.owner: """
                import net.minecraft.world.entity.LivingEntity;
                import net.minecraft.world.effect.MobEffectInstance;
                import net.minecraft.world.effect.MobEffects;
                public class Applications {
                    static void belt(LivingEntity entity, boolean admitted) {
                        if (admitted) entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 10, 1, false, false));
                    }
                    boolean strike(LivingEntity entity, boolean admitted) {
                        if (admitted) entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 60, 1));
                        return admitted;
                    }
                    void roar(LivingEntity[] entities, boolean tamed) {
                        for (LivingEntity entity : entities) {
                            if (tamed) entity.m_7292_(new MobEffectInstance(MobEffects.WEAKNESS, 200, 0, true, true));
                        }
                    }
                    void roarAgain(LivingEntity entity, boolean tamed) {
                        if (tamed) entity.addEffect(new MobEffectInstance(MobEffects.WEAKNESS, 200, 0, true, true));
                    }
                    void roarDifferent(LivingEntity entity, boolean tamed) {
                        if (tamed) entity.addEffect(new MobEffectInstance(MobEffects.WEAKNESS, 199, 0, true, true));
                    }
                    void unused(LivingEntity entity) {
                        new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 60, 1);
                    }
                    void computed(LivingEntity entity, int ticks) {
                        entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, ticks, 1));
                    }
                    void duplicate(LivingEntity entity) {
                        entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 60, 1));
                        entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 61, 1));
                    }
                    boolean returned(LivingEntity entity) {
                        return entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 60, 1));
                    }
                    void other(Other entity) {
                        entity.addEffect(new MobEffectInstance(MobEffects.MOVEMENT_SLOWDOWN, 60, 1));
                    }
                }""",
        })
        jar = self.root / "effects.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1.0"}')
            archive.write(self.root / (self.owner + ".class"), self.owner + ".class")
        return jar

    def binding(self, method, signature, effect="minecraft:slowness"):
        return dict(effect=effect, sources=[dict(owner=self.owner, method=[method, signature])])

    def test_direct_effects_compile_and_adopt_exact_actual_consumers(self):
        import port_effects

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy = dict(profiles={
            "belt_slowdown": self.binding("belt", f"({self.living}Z)V"),
            "wraith_slowdown": self.binding("strike", f"({self.living}Z)Z"),
            "large_kaiju_roar_weakness": self.binding("roar", f"([{self.living}Z)V", "minecraft:weakness"),
        })
        policy["profiles"]["large_kaiju_roar_weakness"]["sources"].append(
            self.binding("roarAgain", f"({self.living}Z)V", "minecraft:weakness")["sources"][0])
        selected = port_effects.released_effect_applications(jar, policy, expected=digest)
        values = [(r["id"], r["duration"], r["amplifier"], r["ambient"], r["show_particles"], r["show_icon"])
                  for r in selected.values()]
        self.assertEqual(values, [("minecraft:slowness", 10, 1, False, False, False),
                                  ("minecraft:weakness", 200, 0, True, True, True),
                                  ("minecraft:slowness", 60, 1, False, True, True)])
        generated = port_effects.effect_applications_module(selected)
        for line in (b'target.add_effect("minecraft:slowness", 10, 1, false, false);',
                     b'target.add_effect("minecraft:slowness", 60, 1, false, true);',
                     b'target.add_effect("minecraft:weakness", 200, 0, true, true);'):
            self.assertIn(line, generated)

        port = self.root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\n', encoding="utf-8")
        rules = port / "effect_applications-rules.json"
        rules.write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_effects.EFFECT_APPLICATIONS
        output.write_bytes(generated)
        entry = dict(port=str(port), jar=str(jar), sha256=digest)
        _, pending, lock = port_modules.prepare(port, entry, None, {"effect_applications"})
        self.assertEqual(lock["modules"]["effect_applications"]["sha256"],
                         hashlib.sha256(generated).hexdigest())
        for path, raw in pending.items():
            path.write_bytes(raw)
        self.assertEqual(port_native.main([str(jar), "--effect-applications", str(rules),
                                          "--port", str(port), "--check"]), 0)

    def test_direct_effects_refuse_unused_computed_duplicate_or_result_authority(self):
        import port_effects

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        for method, sig in (
            ("unused", f"({self.living})V"),
            ("computed", f"({self.living}I)V"),
            ("duplicate", f"({self.living})V"),
            ("returned", f"({self.living})Z"),
            ("other", "(Ltrial/Other;)V"),
        ):
            with self.subTest(method=method), self.assertRaises(ValueError):
                port_effects.released_effect_applications(jar, dict(profiles={
                    "invalid": self.binding(method, sig)}), expected=digest)
        row = self.binding("roarAgain", f"({self.living}Z)V", "minecraft:weakness")
        row["sources"].append(self.binding("roarDifferent", f"({self.living}Z)V", "minecraft:weakness")["sources"][0])
        with self.assertRaisesRegex(ValueError, "equivalent released effect applications differ"):
            port_effects.released_effect_applications(jar, dict(profiles={"shared": row}), expected=digest)
        wrong = dict(profiles={"invalid": self.binding("belt", f"({self.living}Z)V", "minecraft:weakness")})
        with self.assertRaisesRegex(ValueError, "unproved literal"):
            port_effects.released_effect_applications(jar, wrong, expected=digest)
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_effects.released_effect_applications(jar, wrong, expected="0" * 64)

        holder = "Lnet/minecraft/core/Holder;"
        cls = "net/minecraft/world/effect/MobEffectInstance"
        # Even with a nearby exact constructor/call, an alternative jump
        # into the operand chain is not a direct value-flow proof.
        linear = [("STATIC",), ("LOAD", "0"), ("NEW", cls), ("DUP",),
                  ("GETSTATIC", "net/minecraft/world/effect/MobEffects", "MOVEMENT_SLOWDOWN", holder),
                  ("INT", "10"), ("INT", "1"), ("INVOKESPECIAL", cls, "<init>", f"({holder}II)V"),
                  ("INVOKEVIRTUAL", "net/minecraft/world/entity/LivingEntity", "addEffect", f"({self.effect})Z"),
                  ("POP",), ("RETURN",)]
        self.assertEqual(port_effects.direct_effect_application(linear, "minecraft:slowness")["duration"], 10)
        diverted = [("STATIC",), ("LOAD", "0"), ("GOTO", "3"), *linear[2:]]
        with self.assertRaisesRegex(ValueError, "unproved literal"):
            port_effects.direct_effect_application(diverted, "minecraft:slowness")


class RegisteredEffectDefinitions(JavaFixture):
    legacy = "7107DE5E-7CE8-4030-940E-514C1F160892"
    sugar_legacy = "91AEAA56-376B-4498-935B-2F7F68020638"

    def make_jar(self):
        self.compile_fixture({
            "net/minecraft/core/Holder": "public interface Holder {}",
            "net/minecraft/resources/ResourceKey": "public class ResourceKey<T> {}",
            "net/minecraft/resources/ResourceLocation": """
                public class ResourceLocation {
                    public static ResourceLocation fromNamespaceAndPath(String ns, String path) {
                        return new ResourceLocation();
                    }
                }""",
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.world.effect.MobEffect;
                public class Registries {
                    public static final ResourceKey<MobEffect> MOB_EFFECT = null;
                    public static final ResourceKey<MobEffect> BLOCK = null;
                }""",
            "net/minecraft/world/entity/ai/attributes/Attribute": "public class Attribute {}",
            "net/minecraft/world/entity/ai/attributes/Attributes": """
                import net.minecraft.core.Holder;
                public class Attributes {
                    public static final Attribute f_22279_ = null;
                    public static final Holder MOVEMENT_SPEED = null;
                }""",
            "net/minecraft/world/entity/ai/attributes/AttributeModifier": """
                public class AttributeModifier {
                    public enum Operation { ADDITION, MULTIPLY_BASE, MULTIPLY_TOTAL,
                        ADD_VALUE, ADD_MULTIPLIED_BASE, ADD_MULTIPLIED_TOTAL }
                }""",
            "net/minecraft/world/effect/MobEffectCategory":
                "public enum MobEffectCategory { BENEFICIAL, HARMFUL, NEUTRAL }",
            "net/minecraft/world/effect/MobEffect": """
                import net.minecraft.core.Holder;
                import net.minecraft.resources.ResourceLocation;
                import net.minecraft.world.entity.ai.attributes.Attribute;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                public class MobEffect {
                    protected MobEffect(MobEffectCategory category, int color) {}
                    public MobEffect m_19472_(Attribute a, String id, double amount, Operation op) { return this; }
                    public MobEffect addAttributeModifier(Holder a, ResourceLocation id, double amount, Operation op) { return this; }
                }""",
            "net/minecraftforge/registries/IForgeRegistry": "public interface IForgeRegistry<T> {}",
            "net/minecraftforge/registries/ForgeRegistries": """
                import net.minecraft.world.effect.MobEffect;
                public class ForgeRegistries {
                    public static final IForgeRegistry<MobEffect> MOB_EFFECTS = null;
                }""",
            "net/minecraftforge/registries/RegistryObject": "public class RegistryObject<T> {}",
            "net/minecraftforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(IForgeRegistry<T> r, String ns) { return new DeferredRegister<>(); }
                    public <I extends T> RegistryObject<I> register(String id, Supplier<? extends I> factory) {
                        return new RegistryObject<>();
                    }
                }""",
            "net/neoforged/neoforge/registries/DeferredHolder": "public class DeferredHolder<R, T extends R> {}",
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                import net.minecraft.resources.ResourceKey;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(ResourceKey<T> r, String ns) { return new DeferredRegister<>(); }
                    public <I extends T> DeferredHolder<T, I> register(String path, Supplier<? extends I> factory) {
                        return new DeferredHolder<>();
                    }
                }""",
            "com/tterrag/registrate/util/nullness/NonNullSupplier": "public interface NonNullSupplier<T> { T get(); }",
            "com/tterrag/registrate/util/entry/RegistryEntry": "public class RegistryEntry<R, T extends R> {}",
            "com/tterrag/registrate/AbstractRegistrate": """
                import net.minecraft.resources.ResourceKey;
                import com.tterrag.registrate.util.entry.RegistryEntry;
                import com.tterrag.registrate.util.nullness.NonNullSupplier;
                public abstract class AbstractRegistrate<S extends AbstractRegistrate<S>> {
                    protected abstract S self();
                    public S object(String name) { return self(); }
                    public <R, T extends R> RegistryEntry<R, T> simple(ResourceKey<R> key, NonNullSupplier<T> factory) {
                        return new RegistryEntry<>();
                    }
                }""",
            "com/simibubi/create/foundation/data/CreateRegistrate": """
                import com.tterrag.registrate.AbstractRegistrate;
                public class CreateRegistrate extends AbstractRegistrate<CreateRegistrate> {
                    public static CreateRegistrate create(String ns) { return new CreateRegistrate(); }
                    protected CreateRegistrate self() { return this; }
                }""",
            "trial/Legacy": """
                import net.minecraft.world.effect.*;
                import net.minecraft.world.entity.ai.attributes.Attributes;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                public class Legacy extends MobEffect {
                    public Legacy() {
                        super(MobEffectCategory.HARMFUL, 0xfffbc5);
                        m_19472_(Attributes.f_22279_, "LEGACY_UUID", (double)-1f, Operation.MULTIPLY_BASE);
                    }
                }""".replace("LEGACY_UUID", self.legacy),
            "trial/Sugar": """
                import net.minecraft.world.effect.*;
                import net.minecraft.world.entity.ai.attributes.Attributes;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                public class Sugar extends MobEffect {
                    public Sugar() {
                        super(MobEffectCategory.BENEFICIAL, 0xffa4eb);
                        m_19472_(Attributes.f_22279_, "SUGAR_UUID", 0.7f, Operation.MULTIPLY_TOTAL);
                    }
                }""".replace("SUGAR_UUID", self.sugar_legacy),
            "trial/OverrideLegacy": """
                import net.minecraft.world.effect.*;
                import net.minecraft.world.entity.ai.attributes.Attribute;
                import net.minecraft.world.entity.ai.attributes.Attributes;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                public class OverrideLegacy extends MobEffect {
                    public OverrideLegacy() {
                        super(MobEffectCategory.HARMFUL, 0xfffbc5);
                        m_19472_(Attributes.f_22279_, "LEGACY_UUID", -1.0, Operation.MULTIPLY_BASE);
                    }
                    public MobEffect m_19472_(Attribute a, String id, double amount, Operation op) { return this; }
                }""".replace("LEGACY_UUID", self.legacy),
            "trial/Computed": """
                import net.minecraft.world.effect.*;
                public class Computed extends MobEffect {
                    public Computed() { super(MobEffectCategory.HARMFUL, color()); }
                    static int color() { return 0xfffbc5; }
                }""",
            "trial/Plain": """
                import net.minecraft.world.effect.*;
                public class Plain extends MobEffect {
                    public Plain() { super(MobEffectCategory.NEUTRAL, 0x53556c); }
                }""",
            "trial/Forwarded": """
                import net.minecraft.world.effect.*;
                public class Forwarded extends MobEffect {
                    public Forwarded(MobEffectCategory category, int color) { super(category, color); }
                }""",
            "trial/BadForwarded": """
                import net.minecraft.world.effect.*;
                public class BadForwarded extends MobEffect {
                    public BadForwarded(MobEffectCategory category, int color) { super(category, color + 1); }
                }""",
            "trial/Root": """
                import net.minecraft.resources.ResourceLocation;
                import com.simibubi.create.foundation.data.CreateRegistrate;
                public class Root {
                    public static final CreateRegistrate REGISTRATE = CreateRegistrate.create("trial");
                    public static ResourceLocation asResource(String path) {
                        return ResourceLocation.fromNamespaceAndPath("trial", path);
                    }
                }""",
            "trial/BadRoot": """
                import net.minecraft.resources.ResourceLocation;
                public class BadRoot {
                    public static ResourceLocation asResource(String path) {
                        return ResourceLocation.fromNamespaceAndPath("other", path);
                    }
                }""",
            "trial/ForgeOwner": """
                import net.minecraft.world.effect.MobEffect;
                import net.minecraftforge.registries.*;
                public class ForgeOwner {
                    public static final DeferredRegister<MobEffect> EFFECTS = DeferredRegister.create(ForgeRegistries.MOB_EFFECTS, "trial");
                    public static final RegistryObject<MobEffect> STUNNED = EFFECTS.register("stunned", () -> new Legacy());
                    public static final RegistryObject<MobEffect> PLAIN = EFFECTS.register("plain", Plain::new);
                    public static final RegistryObject<MobEffect> SUGAR = EFFECTS.register("sugar_rush", () -> new Sugar());
                    public static final RegistryObject<MobEffect> COMPUTED = EFFECTS.register("computed", () -> new Computed());
                    public static final RegistryObject<MobEffect> OVERRIDE = EFFECTS.register("override", () -> new OverrideLegacy());
                    public static RegistryObject<MobEffect> MUTABLE = EFFECTS.register("mutable", Plain::new);
                    public static DeferredRegister<MobEffect> MUTABLE_EFFECTS = DeferredRegister.create(ForgeRegistries.MOB_EFFECTS, "trial");
                    public static final RegistryObject<MobEffect> MUTABLE_REG = MUTABLE_EFFECTS.register("mutable_reg", Plain::new);
                }""",
            "trial/NeoOwner": """
                import net.minecraft.world.effect.MobEffect;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.world.entity.ai.attributes.Attributes;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                import net.neoforged.neoforge.registries.*;
                public class NeoOwner {
                    public static final DeferredRegister<MobEffect> EFFECTS = DeferredRegister.create(Registries.MOB_EFFECT, "trial");
                    public static final DeferredHolder<MobEffect, MobEffect> SHOCKING = EFFECTS.register("shocking", () -> new Plain()
                        .addAttributeModifier(Attributes.MOVEMENT_SPEED, Root.asResource("shocking"), (double)-100f, Operation.ADD_MULTIPLIED_TOTAL));
                    public static final DeferredHolder<MobEffect, MobEffect> BAD = EFFECTS.register("bad", () -> new Plain()
                        .addAttributeModifier(Attributes.MOVEMENT_SPEED, BadRoot.asResource("bad"), (double)-100f, Operation.ADD_MULTIPLIED_TOTAL));
                }""",
            "trial/RegistrateOwner": """
                import net.minecraft.world.effect.*;
                import net.minecraft.core.registries.Registries;
                import com.tterrag.registrate.util.entry.RegistryEntry;
                public class RegistrateOwner {
                    public static final RegistryEntry<MobEffect, Forwarded> RADIATION = Root.REGISTRATE.object("radiation_poisoning")
                        .simple(Registries.MOB_EFFECT, () -> new Forwarded(MobEffectCategory.HARMFUL, 0x48f542));
                    public static final RegistryEntry<MobEffect, BadForwarded> BAD = Root.REGISTRATE.object("bad")
                        .simple(Registries.MOB_EFFECT, () -> new BadForwarded(MobEffectCategory.HARMFUL, 0x48f542));
                    public static final RegistryEntry<MobEffect, Forwarded> BLOCK = Root.REGISTRATE.object("block")
                        .simple(Registries.BLOCK, () -> new Forwarded(MobEffectCategory.HARMFUL, 0x48f542));
                }""",
        })
        jar = self.root / "effect-definitions.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1.0"}')
            for name in ("Legacy", "Sugar", "Computed", "OverrideLegacy", "Plain", "Forwarded", "BadForwarded",
                         "Root", "BadRoot", "ForgeOwner", "NeoOwner", "RegistrateOwner"):
                member = "trial/" + name + ".class"
                archive.write(self.root / member, member)
        return jar

    def binding(self, dialect, owner, field, cls, modifiers=None, *, helper=None):
        owner = "trial/" + owner
        source = dict(dialect=dialect, holder=[owner, field], class_=cls)
        source["class"] = "trial/" + source.pop("class_")
        source["registry"] = ["trial/Root", "REGISTRATE"] if dialect == "registrate" else [owner, "EFFECTS"]
        source["modifier_ids"] = modifiers or {}
        if helper:
            source["resource_owner"] = "trial/" + helper
        return source

    def test_registered_effects_exact_three_loader_factories_and_native_modifier_values(self):
        import port_effects

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy = dict(namespace="trial", effects={
            "stunned": self.binding("forge", "ForgeOwner", "STUNNED", "Legacy",
                                     {self.legacy: "trial:stunned"}),
            "plain": self.binding("forge", "ForgeOwner", "PLAIN", "Plain"),
            "sugar_rush": self.binding("forge", "ForgeOwner", "SUGAR", "Sugar",
                                       {self.sugar_legacy: "trial:sugar_rush"}),
            "shocking": self.binding("neoforge", "NeoOwner", "SHOCKING", "Plain",
                                      {"trial:shocking": "trial:shocking"}, helper="Root"),
            "radiation_poisoning": self.binding("registrate", "RegistrateOwner", "RADIATION", "Forwarded"),
        })
        selected = port_effects.released_effect_definitions(jar, policy, expected=digest)
        self.assertEqual([(row["id"], row["category"], row["color"]) for row in selected.values()],
                         [("trial:plain", "Neutral", 0x53556c), ("trial:radiation_poisoning", "Harmful", 0x48f542),
                          ("trial:shocking", "Neutral", 0x53556c), ("trial:stunned", "Harmful", 0xfffbc5),
                          ("trial:sugar_rush", "Beneficial", 0xffa4eb)])
        self.assertEqual(selected["stunned"]["modifiers"], [
            dict(source_id=self.legacy, id="trial:stunned", attribute="minecraft:movement_speed",
                 amount=-1.0, operation="AddMultipliedBase")])
        self.assertEqual(selected["shocking"]["modifiers"], [
            dict(source_id="trial:shocking", id="trial:shocking", attribute="minecraft:movement_speed",
                 amount=-100.0, operation="AddMultipliedTotal")])
        self.assertEqual(selected["sugar_rush"]["modifiers"], [
            dict(source_id=self.sugar_legacy, id="trial:sugar_rush", attribute="minecraft:movement_speed",
                 amount=0.699999988079071, operation="AddMultipliedTotal")])
        self.assertEqual(selected["radiation_poisoning"]["modifiers"], [])
        generated = port_effects.effect_definitions_module(selected)
        self.assertIn(b'pub(crate) const STUNNED_ID: &str = "trial:stunned";', generated)
        self.assertIn(b"pub(crate) const RADIATION_POISONING_COLOR: u32 = 0x48f542;", generated)
        self.assertIn(b"amount: -100.0,", generated)
        self.assertIn(
            b'        &[EffectModifier {\n'
            b'            attribute: "minecraft:movement_speed",\n'
            b'            id: "trial:shocking",\n'
            b'            amount: -100.0,\n'
            b'            operation: EffectModifierOperation::AddMultipliedTotal,\n'
            b'        }],\n', generated)
        multi = dict(selected["shocking"], modifiers=[
            *selected["shocking"]["modifiers"], *selected["stunned"]["modifiers"]])
        generated_multi = port_effects.effect_definitions_module({"shocking": multi})
        self.assertIn(b"        &[\n            EffectModifier {\n", generated_multi)
        self.assertEqual(generated_multi.count(b"            EffectModifier {\n"), 2)
        self.assertIn(b"            },\n        ],\n", generated_multi)
        self.assertIn(b"amount: 0.699999988079071,", generated)
        self.assertIn(b"operation: EffectModifierOperation::AddMultipliedBase,", generated)
        # A caller still supplies the actual effect callback and native registry.
        self.assertIn(b"tick: CustomEffectTick,", generated)
        self.assertIn(b"effects.register_custom_effect(", generated)

        port = self.root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\n', encoding="utf-8")
        rules = port / "effect_definitions-rules.json"
        rules.write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_effects.EFFECT_DEFINITIONS
        output.write_bytes(generated)
        entry = dict(port=str(port), jar=str(jar), sha256=digest)
        _, pending, lock = port_modules.prepare(port, entry, None, {"effect_definitions"})
        self.assertEqual(lock["modules"]["effect_definitions"]["sha256"], hashlib.sha256(generated).hexdigest())
        for path, raw in pending.items():
            path.write_bytes(raw)
        self.assertEqual(port_native.main([str(jar), "--effect-definitions", str(rules),
                                          "--port", str(port), "--check"]), 0)

    def test_registered_effects_refuse_unbound_or_computed_constructors_and_modifiers(self):
        import port_effects

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        for name, row in (
            ("wrong_path", self.binding("forge", "ForgeOwner", "PLAIN", "Plain")),
            ("stunned", self.binding("forge", "ForgeOwner", "STUNNED", "Plain")),
            ("stunned", self.binding("forge", "ForgeOwner", "STUNNED", "Legacy")),
            ("computed", self.binding("forge", "ForgeOwner", "COMPUTED", "Computed")),
            ("override", self.binding("forge", "ForgeOwner", "OVERRIDE", "OverrideLegacy",
                                       {self.legacy: "trial:override"})),
            ("mutable", self.binding("forge", "ForgeOwner", "MUTABLE", "Plain")),
            ("mutable_reg", dict(self.binding("forge", "ForgeOwner", "MUTABLE_REG", "Plain"),
                                 registry=["trial/ForgeOwner", "MUTABLE_EFFECTS"])),
            ("bad", self.binding("registrate", "RegistrateOwner", "BAD", "BadForwarded")),
            ("block", self.binding("registrate", "RegistrateOwner", "BLOCK", "Forwarded")),
            ("bad", self.binding("neoforge", "NeoOwner", "BAD", "Plain",
                                  {"trial:bad": "trial:bad"}, helper="BadRoot")),
            ("shocking", self.binding("neoforge", "NeoOwner", "SHOCKING", "Plain",
                                       {"trial:shocking": "trial:wrong"}, helper="Root")),
        ):
            with self.subTest(name=name, row=row), self.assertRaises(ValueError):
                port_effects.released_effect_definitions(jar, dict(namespace="trial", effects={name: row}), expected=digest)
        valid = dict(effects={"plain": self.binding("forge", "ForgeOwner", "PLAIN", "Plain")})
        with self.assertRaisesRegex(ValueError, "registrar identity"):
            port_effects.released_effect_definitions(jar, dict(valid, namespace="other"), expected=digest)
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_effects.released_effect_definitions(jar, dict(valid, namespace="trial"), expected="0" * 64)



class ReleasedTagBindings(JavaFixture):
    def make_jar(self):
        self.compile_fixture({
            "net/minecraft/resources/ResourceKey": "public class ResourceKey<T> {}",
            "net/minecraft/resources/ResourceLocation": """
                public class ResourceLocation {
                    public ResourceLocation(String ns, String path) {}
                    public static ResourceLocation fromNamespaceAndPath(String ns, String path) {
                        return new ResourceLocation(ns, path);
                    }
                }""",
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                public class Registries {
                    public static final ResourceKey<Object> BLOCK = null, FLUID = null,
                        ITEM = null, ENTITY_TYPE = null, f_256913_ = null;
                }""",
            "net/minecraft/tags/TagKey": """
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.resources.ResourceLocation;
                public class TagKey<T> {
                    public static <T> TagKey<T> create(ResourceKey<T> registry, ResourceLocation id) {
                        return new TagKey<>();
                    }
                    public static <T> TagKey<T> m_203882_(ResourceKey<T> registry, ResourceLocation id) {
                        return new TagKey<>();
                    }
                }""",
            "trial/LegacyTags": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.resources.ResourceLocation;
                import net.minecraft.tags.TagKey;
                public class LegacyTags {
                    public static final TagKey<Object> FOOD = item("sea_food"),
                        CREATURES = entity("sea_creatures"), COMPUTED = dynamic("a");
                    public static TagKey<Object> MUTABLE = item("mutable");
                    private static TagKey<Object> item(String name) {
                        return TagKey.m_203882_(Registries.f_256913_, new ResourceLocation("trial", name));
                    }
                    private static TagKey<Object> entity(String name) {
                        return TagKey.create(Registries.ENTITY_TYPE,
                            ResourceLocation.fromNamespaceAndPath("trial", name));
                    }
                    private static TagKey<Object> dynamic(String name) {
                        return item(name + "b");
                    }
                }""",
            "trial/Namespace": """
                import net.minecraft.resources.ResourceLocation;
                public enum Namespace {
                    MOD("trial"), COMMON("c");
                    public final String id;
                    Namespace(String id) { this.id = id; }
                    public ResourceLocation id(String path) {
                        return ResourceLocation.fromNamespaceAndPath(id, path);
                    }
                    public ResourceLocation id(Enum<?> entry, String path) {
                        return this.id(path != null ? path : entry.name().toLowerCase());
                    }
                }""",
            "trial/BlockTags": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.tags.TagKey;
                public enum BlockTags {
                    HOT(Namespace.MOD, "catalysts/hot"),
                    DEFAULT(Namespace.MOD, null), OTHER(Namespace.COMMON, "hot");
                    public final TagKey<Object> tag;
                    BlockTags(Namespace namespace, String path) {
                        this.tag = TagKey.create(Registries.BLOCK, namespace.id(this, path));
                    }
                }""",
            "trial/FluidTags": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.tags.TagKey;
                public enum FluidTags {
                    HOT(Namespace.MOD, "catalysts/fluid_hot");
                    public final TagKey<Object> tag;
                    FluidTags(Namespace namespace, String path) {
                        this.tag = TagKey.create(Registries.FLUID, namespace.id(this, path));
                    }
                }""",
            "trial/ItemTags": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.resources.ResourceLocation;
                import net.minecraft.tags.TagKey;
                public enum ItemTags {
                    HAZMAT("hazmat_suit");
                    public final TagKey<Object> tag;
                    ItemTags(String path) {
                        this.tag = TagKey.create(Registries.ITEM,
                            ResourceLocation.fromNamespaceAndPath("trial", path));
                    }
                }""",
            "trial/BadNamespace": """
                import net.minecraft.resources.ResourceLocation;
                public enum BadNamespace {
                    MOD("trial");
                    public final String id;
                    BadNamespace(String id) { this.id = id; }
                    public ResourceLocation id(String path) {
                        return ResourceLocation.fromNamespaceAndPath(id, path);
                    }
                    public ResourceLocation id(Enum<?> entry, String path) {
                        return this.id(path == null ? path : entry.name().toLowerCase());
                    }
                }""",
            "trial/BadBlocks": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.tags.TagKey;
                public enum BadBlocks {
                    HOT(BadNamespace.MOD, "catalysts/hot");
                    public final TagKey<Object> tag;
                    BadBlocks(BadNamespace namespace, String path) {
                        this.tag = TagKey.create(Registries.BLOCK, namespace.id(this, path));
                    }
                }""",
        })
        jar = self.root / "tag-bindings.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1.0"}')
            for path in sorted((self.root / "trial").glob("*.class")):
                archive.write(path, "trial/" + path.name)
        return jar

    @staticmethod
    def row(kind, owner, member, registry, **extra):
        return dict(kind=kind, owner="trial/" + owner, member=member, registry=registry, **extra)

    def test_exact_registry_and_literal_bindings_for_three_declaration_forms(self):
        import port_tags

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy = dict(namespace="trial", bindings={
            "FOOD": [self.row("static_helper", "LegacyTags", "FOOD", "item")],
            "CREATURES": [self.row("static_helper", "LegacyTags", "CREATURES", "entity_type")],
            "HEAT": [self.row("enum_namespace_path", "BlockTags", "HOT", "block",
                              field="tag", namespace_owner="trial/Namespace"),
                     self.row("enum_namespace_path", "FluidTags", "HOT", "fluid",
                              field="tag", namespace_owner="trial/Namespace")],
            "HAZMAT": [self.row("enum_literal", "ItemTags", "HAZMAT", "item", field="tag")],
        })
        selected = port_tags.released_tag_bindings(jar, policy, expected=digest)
        self.assertEqual(selected, {"FOOD": [("item", "trial:sea_food")],
            "CREATURES": [("entity_type", "trial:sea_creatures")],
            "HEAT": [("block", "trial:catalysts/hot"), ("fluid", "trial:catalysts/fluid_hot")],
            "HAZMAT": [("item", "trial:hazmat_suit")]})
        generated = port_tags.tag_bindings_module(selected)
        self.assertIn(b'pub(crate) const FOOD: (&str, &str) = ("item", "trial:sea_food");', generated)
        self.assertIn(b'pub(crate) const HEAT: [(&str, &str); 2] = [', generated)
        self.assertIn(b'("fluid", "trial:catalysts/fluid_hot"),', generated)

        port = self.root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\n', encoding="utf-8")
        rules = port / "tag_bindings-rules.json"
        rules.write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_tags.BINDINGS_MODULE
        output.write_bytes(generated)
        entry = dict(port=str(port), jar=str(jar), sha256=digest)
        _, pending, lock = port_modules.prepare(port, entry, None, {"tag_bindings"})
        self.assertEqual(lock["modules"]["tag_bindings"]["sha256"], hashlib.sha256(generated).hexdigest())
        for path, raw in pending.items():
            path.write_bytes(raw)
        self.assertEqual(port_native.main([str(jar), "--tag-bindings", str(rules),
                                          "--port", str(port), "--check"]), 0)

    def test_refuse_wrong_registry_default_path_mutation_and_wrong_literal_branch(self):
        import port_tags

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        for row in (
            self.row("static_helper", "LegacyTags", "FOOD", "block"),
            self.row("static_helper", "LegacyTags", "MUTABLE", "item"),
            self.row("static_helper", "LegacyTags", "COMPUTED", "item"),
            self.row("enum_namespace_path", "BlockTags", "DEFAULT", "block",
                     field="tag", namespace_owner="trial/Namespace"),
            self.row("enum_namespace_path", "BlockTags", "OTHER", "block",
                     field="tag", namespace_owner="trial/Namespace"),
            self.row("enum_namespace_path", "BadBlocks", "HOT", "block",
                     field="tag", namespace_owner="trial/BadNamespace"),
            self.row("enum_literal", "ItemTags", "HAZMAT", "block", field="tag"),
        ):
            with self.subTest(row=row), self.assertRaises(ValueError):
                port_tags.released_tag_bindings(jar, dict(namespace="trial", bindings={"BAD": [row]}),
                                                 expected=digest)
        valid = dict(namespace="trial", bindings={
            "FOOD": [self.row("static_helper", "LegacyTags", "FOOD", "item")]})
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_tags.released_tag_bindings(jar, valid, expected="0" * 64)



class ReleasedDamageKeys(JavaFixture):
    def fixture(self):
        common = """
            import net.minecraft.core.registries.Registries;
            import net.minecraft.resources.ResourceKey;
            import net.minecraft.resources.ResourceLocation;
        """
        self.compile_fixture({
            "net/minecraft/resources/ResourceLocation": """
                public class ResourceLocation {
                    public ResourceLocation(String namespace, String path) {}
                    public static ResourceLocation fromNamespaceAndPath(String namespace, String path) {
                        throw new AssertionError();
                    }
                }""",
            "net/minecraft/resources/ResourceKey": """
                public class ResourceKey {
                    public static ResourceKey create(ResourceKey registry, ResourceLocation id) { throw new AssertionError(); }
                    public static ResourceKey m_135785_(ResourceKey registry, ResourceLocation id) { throw new AssertionError(); }
                }""",
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                public class Registries {
                    public static final ResourceKey DAMAGE_TYPE = null, f_268580_ = null, ITEM = null;
                }""",
            "legacy/Keys": common + """
                public class Keys {
                    public static final ResourceKey ACID = ResourceKey.m_135785_(Registries.f_268580_,
                        new ResourceLocation("legacy", "acid"));
                    public static final ResourceKey ARROW = ResourceKey.m_135785_(Registries.f_268580_,
                        new ResourceLocation("legacy", "dark_arrow"));
                    public static final ResourceKey DUPLICATE = ResourceKey.m_135785_(Registries.f_268580_,
                        new ResourceLocation("legacy", "acid"));
                    public static final ResourceKey WRONG = ResourceKey.m_135785_(Registries.ITEM,
                        new ResourceLocation("legacy", "acid"));
                    public static ResourceKey MUTABLE = ResourceKey.m_135785_(Registries.f_268580_,
                        new ResourceLocation("legacy", "acid"));
                }""",
            "modern/Names": common + """
                public class Names {
                    public static ResourceLocation id(String path) {
                        return ResourceLocation.fromNamespaceAndPath("modern", path);
                    }
                    public static ResourceLocation computed(String path) {
                        return ResourceLocation.fromNamespaceAndPath("modern", path + "_changed");
                    }
                    public static ResourceLocation foreign(String path) {
                        return ResourceLocation.fromNamespaceAndPath("other", path);
                    }
                }""",
            "modern/Keys": common + """
                public class Keys {
                    private static ResourceKey key(String path) {
                        return ResourceKey.create(Registries.DAMAGE_TYPE, Names.id(path));
                    }
                    private static ResourceKey computed(String path) {
                        return ResourceKey.create(Registries.DAMAGE_TYPE, Names.computed(path));
                    }
                    private static ResourceKey foreign(String path) {
                        return ResourceKey.create(Registries.DAMAGE_TYPE, Names.foreign(path));
                    }
                    public static final ResourceKey DRILL = key("mechanical_drill");
                    public static final ResourceKey RUN = key("run_over");
                    public static final ResourceKey MISSING = key("missing");
                    public static final ResourceKey COMPUTED = computed("mechanical_drill");
                    public static final ResourceKey FOREIGN = foreign("mechanical_drill");
                }""",
            "addon/Names": common + """
                public class Names {
                    public static ResourceLocation asResource(String path) {
                        return ResourceLocation.fromNamespaceAndPath("addon", path);
                    }
                }""",
            "addon/Keys": common + """
                public class Keys {
                    private static ResourceKey key(String path) {
                        return ResourceKey.create(Registries.DAMAGE_TYPE, Names.asResource(path));
                    }
                    public static final ResourceKey BARBED_WIRE_KEY = key("barbed_wire");
                    public static final ResourceKey TESLA_COIL_KEY = key("tesla_coil");
                }""",
        })

    def jar(self, namespace, names, *, shadow=False, malformed=False):
        jar = self.root / (namespace + ("-shadow" if shadow else "-bad" if malformed else "") + ".jar")
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("META-INF/mods.toml" if namespace == "legacy" else "META-INF/neoforge.mods.toml",
                             f'[[mods]]\nmodId="{namespace}"\n')
            for name in ("Keys",) if namespace == "legacy" else ("Keys", "Names"):
                owner = f"{namespace}/{name}.class"
                archive.write(self.root / owner, owner)
            for name in names:
                # The original dark-arrow and dagger keys have distinct
                # registry identities despite the same death message metadata.
                body = {"message_id": "shared_message", "exhaustion": 0.1, "scaling": "never"}
                if malformed:
                    body.pop("scaling")
                archive.writestr(f"data/{namespace}/damage_type/{name}.json", json.dumps(body))
            if shadow:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.write(self.root / f"{namespace}/Names.class",
                              f"META-INF/versions/25/{namespace}/Names.class")
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def policy(self, namespace, bindings):
        return dict(namespace=namespace, owner=f"{namespace}/Keys", bindings=bindings)

    def test_actual_legacy_and_two_own_namespace_helper_damage_registries_and_adoption(self):
        import port_tags

        self.fixture()
        cases = [
            ("legacy", {"ACID": "ACID", "ARROW": "ARROW"}, {"ACID": "acid", "ARROW": "dark_arrow"}),
            ("modern", {"DRILL": "DRILL", "RUN_OVER": "RUN"}, {"DRILL": "mechanical_drill", "RUN_OVER": "run_over"}),
            ("addon", {"BARBED_WIRE": "BARBED_WIRE_KEY", "TESLA_COIL": "TESLA_COIL_KEY"},
             {"BARBED_WIRE": "barbed_wire", "TESLA_COIL": "tesla_coil"}),
        ]
        for namespace, bindings, paths in cases:
            with self.subTest(namespace=namespace):
                jar, pin = self.jar(namespace, paths.values())
                rule = self.policy(namespace, bindings)
                expected = {key: f"{namespace}:{name}" for key, name in paths.items()}
                self.assertEqual(port_tags.released_damage_keys(jar, rule, pin), expected)
                raw = port_tags.damage_keys_module(expected)
                for key, value in expected.items():
                    self.assertIn(f'pub(crate) const {key}: &str = "{value}";'.encode(), raw)
                port = self.root / ("native-" + namespace)
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(
                    f'[package]\nname = "{namespace}"\nversion = "0.1.0"\n', encoding="utf-8")
                (port / "damage_keys-rules.json").write_text(json.dumps(rule), encoding="utf-8")
                output = port / port_tags.DAMAGE_KEYS_MODULE
                row = port_modules.initial_modules(port, jar, ["damage_keys"], expected=pin, write=True)
                self.assertFalse(row["receipt_written"])
                self.assertEqual(output.read_bytes(), raw)
                self.assertFalse((port / "module-lock.json").exists())
                port_modules.refresh([dict(port=str(port), jar=str(jar))],
                                     adopt=("damage_keys",), write=True, explicit=True)
                self.assertEqual(port_modules.read_lock(port)["modules"]["damage_keys"]["path"],
                                 port_tags.DAMAGE_KEYS_MODULE)

    def test_actual_damage_registry_rejects_wrong_type_mutable_computed_duplicate_and_missing_definition(self):
        import port_tags

        self.fixture()
        legacy, pin = self.jar("legacy", ["acid", "dark_arrow"])
        for fields in ({"WRONG": "WRONG"}, {"MUTABLE": "MUTABLE"}, {"A": "ACID", "B": "DUPLICATE"}):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                port_tags.released_damage_keys(legacy, self.policy("legacy", fields), pin)
        modern, modern_pin = self.jar("modern", ["mechanical_drill", "run_over"])
        for member in ("COMPUTED", "FOREIGN", "MISSING"):
            with self.subTest(member=member), self.assertRaises(ValueError):
                port_tags.released_damage_keys(modern, self.policy("modern", {"TEST": member}), modern_pin)
        with self.assertRaisesRegex(ValueError, "release or declared namespace changed"):
            port_tags.released_damage_keys(modern, self.policy("modern", {"DRILL": "DRILL"}), "0" * 64)
        shadow, shadow_pin = self.jar("modern", ["mechanical_drill"], shadow=True)
        with self.assertRaisesRegex(ValueError, "version-specific"):
            port_tags.released_damage_keys(shadow, self.policy("modern", {"DRILL": "DRILL"}), shadow_pin)
        bad, bad_pin = self.jar("modern", ["mechanical_drill"], malformed=True)
        with self.assertRaisesRegex(ValueError, "missing or invalid released damage type"):
            port_tags.released_damage_keys(bad, self.policy("modern", {"DRILL": "DRILL"}), bad_pin)


class ReleasedWorldTickGates(JavaFixture):
    def make_jar(self):
        self.compile_fixture({
            "net/minecraft/world/level/Level": """
                public class Level {
                    public long getGameTime() { return 0; }
                    public long getDayTime() { return 0; }
                    public long m_46467_() { return 0; }
                }""",
            "net/minecraft/world/entity/Entity": """
                import net.minecraft.world.level.Level;
                public class Entity {
                    public Level level() { return null; }
                    public Level m_9236_() { return null; }
                }""",
            "net/minecraft/world/entity/LivingEntity": "public class LivingEntity extends Entity {}",
            "net/minecraft/world/level/block/entity/BlockEntity": """
                import net.minecraft.world.level.Level;
                public class BlockEntity { protected Level level; }""",
            "net/neoforged/neoforge/event/entity/living/LivingBreatheEvent": """
                import net.minecraft.world.entity.LivingEntity;
                public class LivingBreatheEvent { public LivingEntity getEntity() { return null; } }""",
            "trial/Actor": """
                import net.minecraft.world.entity.LivingEntity;
                public class Actor extends LivingEntity {}""",
            "trial/Tea": """
                import net.minecraft.world.level.Level;
                public class Tea {
                    private int pulses;
                    public void tick(Level level) {
                        if (level.getGameTime() % 5 != 0) return;
                        pulses++;
                    }
                }""",
            "trial/Street": """
                import net.minecraft.world.level.block.entity.BlockEntity;
                public class Street extends BlockEntity {
                    private int syncs;
                    protected void tick() {
                        if (level == null) return;
                        if (level.getGameTime() % 20 == 0) syncs++;
                    }
                }""",
            "trial/React": """
                public class React {
                    private Actor actor;
                    public React(Actor actor) { this.actor = actor; }
                    public boolean m_8036_() {
                        long phase = actor.m_9236_().m_46467_() % 20;
                        if (phase != 0 && Math.random() != 0) return false;
                        return true;
                    }
                }""",
            "trial/Dive": """
                import net.minecraft.world.entity.LivingEntity;
                import net.minecraft.world.level.Level;
                import net.neoforged.neoforge.event.entity.living.LivingBreatheEvent;
                public class Dive {
                    private static int payments;
                    public static void breathe(LivingBreatheEvent event) {
                        LivingEntity entity = event.getEntity();
                        Level level = entity.level();
                        if (entity == null) return;
                        if (level.getGameTime() % 20 == 0) payments++;
                    }
                }""",
            "trial/Bad": """
                import net.minecraft.world.level.Level;
                public class Bad {
                    public boolean day(Level level) { return level.getDayTime() % 5 == 0; }
                    public boolean computed(Level level, int period) { return level.getGameTime() % period == 0; }
                    public boolean offset(Level level) { return (level.getGameTime() + 1) % 5 == 0; }
                    public boolean nonzero(Level level) { return level.getGameTime() % 5 == 2; }
                    public boolean duplicate(Level level) {
                        return level.getGameTime() % 5 == 0 || level.getGameTime() % 7 == 0;
                    }
                    public boolean replaced(Level level) {
                        level = new Level();
                        return level.getGameTime() % 5 == 0;
                    }
                }""",
            "trial/ReboundActor": """
                public class ReboundActor {
                    private Actor actor;
                    public ReboundActor(Actor actor) { actor = new Actor(); this.actor = actor; }
                    public boolean check() {
                        long phase = actor.m_9236_().m_46467_() % 20;
                        return phase == 0;
                    }
                }""",
            "trial/ChangedActor": """
                public class ChangedActor {
                    private Actor actor;
                    public ChangedActor(Actor actor) { this.actor = actor; }
                    public void change(Actor actor) { this.actor = actor; }
                    public boolean check() {
                        long phase = actor.m_9236_().m_46467_() % 20;
                        return phase == 0;
                    }
                }""",
        })
        jar = self.root / "world-tick-gates.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            for path in sorted((self.root / "trial").glob("*.class")):
                archive.write(path, "trial/" + path.name)
        return jar

    @staticmethod
    def profile(owner, name, desc, receiver, *, form="direct_zero", clock="i64", aliases=()):
        row = dict(owner="trial/" + owner, method=[name, desc], receiver=receiver,
                   form=form, rust_clock=clock)
        if aliases:
            row["aliases"] = list(aliases)
        return row

    def test_real_four_sites_from_three_periodic_receiver_families_and_adoption(self):
        import port_hooks

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy = dict(profiles={
            "tea": self.profile("Tea", "tick", "(Lnet/minecraft/world/level/Level;)V",
                                {"kind": "argument", "parameter": 0}),
            "street_sync": self.profile("Street", "tick", "()V", {"kind": "this_level"}, clock="u64"),
            "react": self.profile("React", "canUse", "()Z",
                {"kind": "entity_field", "class": "trial/Actor", "field": "actor"},
                form="stored_zero", aliases=("m_8036_",)),
            "air": self.profile("Dive", "breathe", "(Lnet/neoforged/neoforge/event/entity/living/LivingBreatheEvent;)V",
                                {"kind": "living_event"}),
        })
        selected = port_hooks.released_world_tick_gates(jar, policy, expected=digest)
        self.assertEqual(selected, {"tea": dict(period=5, rust_clock="i64"),
                                    "street_sync": dict(period=20, rust_clock="u64"),
                                    "react": dict(period=20, rust_clock="i64"),
                                    "air": dict(period=20, rust_clock="i64")})
        generated = port_hooks.world_tick_gates_module(selected)
        self.assertIn(b"pub(crate) const fn tea_due(game_time: i64) -> bool {", generated)
        self.assertIn(b"game_time.rem_euclid(5) == 0", generated)
        self.assertIn(b"pub(crate) const fn street_sync_due(game_time: u64) -> bool {", generated)
        self.assertIn(b"game_time.is_multiple_of(20)", generated)

        port = self.root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\n', encoding="utf-8")
        rules = port / "world_tick_gates-rules.json"
        rules.write_text(json.dumps(policy), encoding="utf-8")
        output = port / port_hooks.WORLD_TICK_GATES
        output.write_bytes(generated)
        entry = dict(port=str(port), jar=str(jar), sha256=digest)
        _, pending, lock = port_modules.prepare(port, entry, None, {"world_tick_gates"})
        self.assertEqual(lock["modules"]["world_tick_gates"]["sha256"], hashlib.sha256(generated).hexdigest())
        for path, raw in pending.items():
            path.write_bytes(raw)
        self.assertEqual(port_native.main([str(jar), "--world-tick-gates", str(rules),
                                          "--port", str(port), "--check"]), 0)

    def test_clock_identity_literal_zero_guard_and_actor_source_are_required(self):
        import port_hooks

        jar = self.make_jar()
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        receiver = {"kind": "argument", "parameter": 0}
        invalid = [self.profile("Bad", name, "(Lnet/minecraft/world/level/Level;)Z", receiver)
                   for name in ("day", "offset", "nonzero", "duplicate", "replaced")]
        invalid.append(self.profile("Bad", "computed", "(Lnet/minecraft/world/level/Level;I)Z", receiver))
        for owner in ("ChangedActor", "ReboundActor"):
            invalid.append(self.profile(owner, "check", "()Z",
                {"kind": "entity_field", "class": "trial/Actor", "field": "actor"}, form="stored_zero"))
        invalid.append(self.profile("Tea", "tick", "(Lnet/minecraft/world/level/Level;)V",
            {"kind": "argument", "parameter": 1}))
        for row in invalid:
            with self.subTest(row=row), self.assertRaises(ValueError):
                port_hooks.released_world_tick_gates(jar, dict(profiles={"bad": row}), expected=digest)
        good = self.profile("Tea", "tick", "(Lnet/minecraft/world/level/Level;)V", receiver)
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_hooks.released_world_tick_gates(jar, dict(profiles={"good": good}), expected="0" * 64)

    def test_direct_literal_gate_must_be_reachable_from_method_entry(self):
        import port_hooks

        row = self.profile("Tea", "tick", "(Lnet/minecraft/world/level/Level;)V",
                           {"kind": "argument", "parameter": 0})
        # Synthetic normalized method: entry bypasses the complete otherwise
        # well-formed literal gate. No control enters its operand interior.
        methods = {(row["owner"], *row["method"]): [
            ("INSTANCE",), ("GOTO", "9"), ("LOAD", "1"),
            ("INVOKEVIRTUAL", port_hooks.WORLD_LEVEL, "getGameTime", "()J"),
            ("LONG", "5"), ("LREM",), ("LONG", "0"), ("LCMP",), ("IFNE", "9"),
            ("RETURN",), ("RETURN",)]}
        with self.assertRaisesRegex(ValueError, "expected one direct world-clock"):
            port_hooks.world_tick_divisor(methods, row)


class PersistedModules(JavaFixture):
    owner = "trial/Machine"
    signature = "(Lnet/minecraft/nbt/CompoundTag;)V"

    def fixture_jar(self, label, key="Height"):
        self.compile_fixture({
            "net/minecraft/world/level/storage/ValueInput": """
                public interface ValueInput { java.util.Optional<Long> getLong(String key); }""",
            "net/minecraft/world/level/storage/ValueOutput": """
                public interface ValueOutput { void putLong(String key, long value); }""",
            "net/minecraft/nbt/CompoundTag": """
                public class CompoundTag {
                    public boolean getBoolean(String key) { throw new AssertionError(); }
                    public void putBoolean(String key, boolean value) { throw new AssertionError(); }
                    public int getInt(String key) { throw new AssertionError(); }
                    public void putInt(String key, int value) { throw new AssertionError(); }
                    public long getLong(String key) { throw new AssertionError(); }
                    public void putLong(String key, long value) { throw new AssertionError(); }
                }""",
            self.owner: """
                import net.minecraft.nbt.CompoundTag;
                public class Machine {
                    boolean window;
                    int height;
                    long seed;
                    CompoundTag other;
                    boolean controller() { return window; }
                    boolean secondary() { return height > 0; }
                    void receive(long value) { seed = value; }
                    static void optional(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.receive(value));
                    }
                    static void adjusted(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.receive(value + 1));
                    }
                    static void store(net.minecraft.world.level.storage.ValueOutput tag, long value) {
                        tag.putLong("Stored", value);
                    }
                    enum Mode { EXECUTE, SIMULATE }
                    void offer(long value, Mode mode) { if (mode == Mode.EXECUTE) seed = value; }
                    static void probe(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.offer(value, Mode.SIMULATE));
                    }
                    void clobberScalar(CompoundTag tag) { setHeight(tag.getInt("Measure")); setHeight(0); }
                    void overwriteScalar(CompoundTag tag) { tag.putInt("Measure", height); tag.putLong("Other", seed); }
                    void setHeight(int value) { height = value; }
                    void readScalar(CompoundTag tag) { setHeight(tag.getInt("Measure")); }
                    void wrongScalarTag(CompoundTag tag) { setHeight(other.getInt("Measure")); }
                    void discardScalar(CompoundTag tag) { tag.getInt("Measure"); }
                    void writeScalar(CompoundTag tag) { tag.putInt("Measure", height); }
                    void readAfterDouble(long unused, double ignored, CompoundTag tag) {
                        setHeight(tag.getInt("Measure"));
                    }
                    void writeAfterDouble(long unused, double ignored, CompoundTag tag) {
                        tag.putInt("Measure", height);
                    }
                    void changedScalar(CompoundTag tag) { tag.putInt("Stored", height); }
                    void branchScalar(CompoundTag tag) { if (window) tag.putInt("Measure", height); }
                    void computedScalar(CompoundTag tag) { tag.putInt("Measure", height + 1); }
                    void duplicateScalar(CompoundTag tag) { tag.putInt("Measure", height); tag.putInt("Other", height); }
                    void loadView(CompoundTag nbt) {
                        height = nbt.getInt("HEIGHT_KEY");
                        seed = nbt.getLong("Seed");
                        window = nbt.getBoolean("Window");
                    }
                    void saveView(CompoundTag nbt) {
                        nbt.putInt("HEIGHT_KEY", height);
                        nbt.putLong("Seed", seed);
                        nbt.putBoolean("Window", window);
                    }
                    void load(CompoundTag nbt) {
                        if (controller()) {
                            window = nbt.getBoolean("Window");
                            height = nbt.getInt("HEIGHT_KEY");
                        }
                        seed = nbt.getLong("Seed");
                    }
                    private void ownRead(CompoundTag nbt) { seed = nbt.getLong("Seed"); }
                    void forwarding(CompoundTag nbt) { ownRead(nbt); }
                    void replaceTag(CompoundTag nbt) { ownRead(other); }
                    void branchOver(CompoundTag nbt) { if (controller()) return; ownRead(nbt); }
                    void publicRead(CompoundTag nbt) { seed = nbt.getLong("Seed"); }
                    void overridable(CompoundTag nbt) { publicRead(nbt); }
                    void save(CompoundTag nbt) {
                        if (controller()) {
                            nbt.putBoolean("Window", window);
                            nbt.putInt("HEIGHT_KEY", height);
                        }
                        nbt.putLong("Seed", seed);
                    }
                    void inverted(CompoundTag nbt) {
                        if (!controller()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void nested(CompoundTag nbt) {
                        if (controller() && secondary()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void wrongReceiver(CompoundTag nbt) {
                        if (controller()) other.putInt("HEIGHT_KEY", height);
                    }
                    void wrongType(CompoundTag nbt) {
                        if (controller()) nbt.putLong("HEIGHT_KEY", height);
                    }
                    void duplicate(CompoundTag nbt) {
                        if (controller()) {
                            nbt.putInt("HEIGHT_KEY", height);
                            nbt.putInt("HEIGHT_KEY", 0);
                        }
                    }
                    void replacedArgument(CompoundTag nbt) {
                        nbt = other;
                        if (controller()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void wrongKey(CompoundTag nbt) {
                        if (controller()) nbt.putInt("Depth", height);
                    }
                }""".replace("HEIGHT_KEY", key),
        })
        jar = self.root / f"{label}.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"testmod"}')
            z.writestr(self.owner + ".class", (self.root / (self.owner + ".class")).read_bytes())
        return jar

    def contract(self, write="save", field="height", **kwargs):
        rules = dict(name=field, missing="required", **kwargs)
        selected = dict(owner=self.owner, read=["load", self.signature], write=[write, self.signature],
                        map="HashMap", fields={field: rules}, guard="controller")
        if field == "seed":
            selected.pop("guard")
            rules["missing"] = "zero"
        return selected

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def test_paired_scalar_load_and_save_use_one_typed_original_tag(self):
        jar = self.fixture_jar("scalar")
        profile = dict(owner=self.owner, read=["readScalar", self.signature], write=["writeScalar", self.signature],
                       scalar_codec="I", map="HashMap", fields={"measure": {"name": "charge", "missing": "zero"}})
        def source(rule):
            chosen = port_blocks.select_saved_fields(jar, rule, expected=self.sha(jar))
            return port_blocks.saved_module(chosen, rule)
        module = source(profile)
        self.assertIn(b'nbt.get("Measure")', module)
        self.assertIn(b'nbt.insert("Measure".into(), Value::Int(self.charge))', module)
        wide = "(JDLnet/minecraft/nbt/CompoundTag;)V"
        self.assertEqual(source(dict(profile, read=["readAfterDouble", wide],
                                     write=["writeAfterDouble", wide])), module)
        for side, name in (("read", "wrongScalarTag"), ("read", "discardScalar"), ("write", "changedScalar"),
                           ("write", "branchScalar"), ("write", "computedScalar"), ("write", "duplicateScalar"),
                           ("write", "overwriteScalar"), ("read", "clobberScalar")):
            with self.subTest(side=side, name=name), self.assertRaises(ValueError):
                source(dict(profile, **{side: [name, self.signature]}))
        with self.assertRaises(ValueError):
            source(dict(profile, scalar_codec="J"))

    def test_direct_value_defaults_keep_released_literal_and_native_policy_separate(self):
        owner = "trial/ValueMachine"
        peer_owner = "trial/PeerValueMachine"
        root = "net/minecraft/world/level/storage/"
        read = f"(L{root}ValueInput;)V"
        write = f"(L{root}ValueOutput;)V"
        self.compile_fixture({
            root + "ValueInput": """
                public interface ValueInput {
                    boolean getBooleanOr(String key, boolean defaultValue);
                    int getIntOr(String key, int defaultValue);
                    ValueInput childOrEmpty(String key);
                }""",
            root + "ValueOutput": """
                public interface ValueOutput {
                    void putBoolean(String key, boolean value);
                    void putInt(String key, int value);
                    ValueOutput child(String key);
                }""",
            peer_owner: """
                public class PeerValueMachine {
                    void opaque() {
                        try { throw new IllegalStateException(); }
                        catch (IllegalStateException ignored) {}
                    }
                }""",
            owner: """
                import net.minecraft.world.level.storage.*;
                public class ValueMachine {
                    static final int DEFAULT_COLOR = 0x6F8598;
                    boolean visible, locked;
                    int color, limit;
                    ValueInput alternate;
                    void load(ValueInput in) {
                        visible = in.getBooleanOr("show", true);
                        locked = in.getBooleanOr("locked", false);
                        color = in.getIntOr("color", DEFAULT_COLOR);
                    }
                    void save(ValueOutput out) {
                        if (!visible) out.putBoolean("show", visible);
                        out.putBoolean("locked", locked);
                        out.putInt("color", color);
                    }
                    void wrongDefault(ValueInput in) { visible = in.getBooleanOr("show", locked); }
                    void otherInput(ValueInput in) { visible = alternate.getBooleanOr("show", true); }
                    void reversed(ValueInput in) { visible = !in.getBooleanOr("show", true); }
                    void premature(ValueInput in) {
                        if (locked) return;
                        visible = in.getBooleanOr("show", true);
                    }
                    void repeated(ValueInput in) {
                        visible = in.getBooleanOr("show", true);
                        visible = false;
                    }
                    void reassign(ValueInput in) {
                        in = alternate;
                        visible = in.getBooleanOr("show", true);
                    }
                    void wrongGuard(ValueOutput out) { if (visible) out.putBoolean("show", visible); }
                    void otherGuard(ValueOutput out) { if (locked) out.putBoolean("show", visible); }
                    void nestedGuard(ValueOutput out) {
                        if (locked && !visible) out.putBoolean("show", visible);
                    }
                    void wrongKey(ValueOutput out) { out.putBoolean("other", visible); }
                    void repeatedWrite(ValueOutput out) {
                        out.putBoolean("show", visible);
                        out.putBoolean("other", visible);
                    }
                    void transformed(ValueOutput out) { out.putBoolean("show", !visible); }
                    void always(ValueOutput out) { out.putBoolean("show", visible); }
                    void changedField(ValueOutput out) {
                        out.putBoolean("show", visible);
                        visible = false;
                    }
                    void deadDefault(ValueInput in) { color = in.getIntOr("color", color + 1); }
                    void readChild(ValueInput in) {
                        ValueInput child = in.childOrEmpty("operation");
                        limit = child.getIntOr("limit", 0);
                    }
                    void writeChild(ValueOutput out) {
                        ValueOutput child = out.child("operation");
                        child.putInt("limit", limit);
                    }
                    void wrongParent(ValueInput in) {
                        ValueInput child = in.childOrEmpty("other");
                        limit = child.getIntOr("limit", 0);
                    }
                    void wrongWriterParent(ValueOutput out) {
                        ValueOutput child = out.child("other");
                        child.putInt("limit", limit);
                    }
                    void rebindChild(ValueInput in) {
                        ValueInput child = in.childOrEmpty("operation");
                        child = in.childOrEmpty("other");
                        limit = child.getIntOr("limit", 0);
                    }
                    void rebindWriter(ValueOutput out) {
                        ValueOutput child = out.child("operation");
                        child = out.child("other");
                        child.putInt("limit", limit);
                    }
                    void conditionalChild(ValueInput in) {
                        if (visible) return;
                        ValueInput child = in.childOrEmpty("operation");
                        limit = child.getIntOr("limit", 0);
                    }
                    void conditionalWriter(ValueOutput out) {
                        if (visible) return;
                        ValueOutput child = out.child("operation");
                        child.putInt("limit", limit);
                    }
                    void copyChild(ValueInput in) {
                        ValueInput child = in.childOrEmpty("operation");
                        ValueInput alias = child;
                        limit = alias.getIntOr("limit", 0);
                    }
                    void nestedChild(ValueInput in) {
                        ValueInput child = in.childOrEmpty("operation");
                        ValueInput nested = child.childOrEmpty("another");
                        limit = nested.getIntOr("limit", 0);
                    }
                    void wrongChildKey(ValueOutput out) {
                        ValueOutput child = out.child("operation");
                        child.putInt("other", limit);
                    }
                    void parentStore(ValueOutput out) {
                        ValueOutput child = out.child("operation");
                        out.putInt("limit", limit);
                    }
                    void otherReceiverChild(ValueInput in) {
                        ValueInput child = alternate.childOrEmpty("operation");
                        limit = child.getIntOr("limit", 0);
                    }
                }""",
        })
        jar = self.root / "value-defaults.jar"
        peer_path = self.root / (peer_owner + ".class")
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"testmod"}')
            archive.writestr(owner + ".class", (self.root / (owner + ".class")).read_bytes())
            archive.writestr(peer_owner + ".class", peer_path.read_bytes())
        digest = self.sha(jar)
        peer_digest = self.sha(peer_path)
        visible = dict(name="visible", native_read="default", native_write="omit_default", boolean="nonzero")
        locked = dict(name="locked", native_read="reject", native_write="explicit", boolean="nonzero")
        color = dict(name="color", native_read="none", native_write="explicit", expected_default=7308696)
        policy = dict(owner=owner, read=["load", read], write=["save", write], map="HashMap",
                      value_defaults=True, fields=dict(visible=visible, locked=locked, color=color))

        def select(rule):
            return port_blocks.select_saved_fields(jar, rule, expected=digest)

        with port_factory_receivers.reuse_class_tables():
            selected = select(policy)
            self.assertEqual(selected, {
                "visible": dict(key="show", kind="Z", default=True, released_write="nondefault",
                                native_read="default", native_write="omit_default", boolean="nonzero"),
                "locked": dict(key="locked", kind="Z", default=False, released_write="always",
                               native_read="reject", native_write="explicit", boolean="nonzero"),
                "color": dict(key="color", kind="I", default=7308696, released_write="always",
                              native_read="none", native_write="explicit"),
            })
            generated = port_blocks.saved_module(selected, policy)
            self.assertIn(b'pub(crate) const VISIBLE_KEY: &str = "show";', generated)
            self.assertIn(b'pub(crate) const VISIBLE_DEFAULT: bool = true;', generated)
            self.assertIn(b'Some(Value::Byte(value)) => *value != 0,\n        _ => VISIBLE_DEFAULT,', generated)
            self.assertIn(b'if value == VISIBLE_DEFAULT {\n        nbt.remove(VISIBLE_KEY);', generated)
            self.assertIn(b'None => Some(LOCKED_DEFAULT),\n        _ => None,', generated)
            self.assertIn(b'Some(Value::Byte(value)) => Some(*value != 0),', generated)
            self.assertIn(b'nbt.insert(LOCKED_KEY.into(), Value::Byte(i8::from(value)));', generated)
            self.assertIn(b'pub(crate) const COLOR_DEFAULT: i32 = 7308696;', generated)
            self.assertIn(b'nbt.insert(COLOR_KEY.into(), Value::Int(value));', generated)
            self.assertNotIn(b'fn read_color(', generated)

            # Explicit native writing is also valid for a Java omit-default pair.
            explicit = dict(policy, fields={"visible": dict(visible, native_write="explicit")})
            self.assertIn(b'nbt.insert(VISIBLE_KEY.into(), Value::Byte(i8::from(value)));',
                          port_blocks.saved_module(select(explicit), explicit))
            typed_int = dict(policy, map="BTreeMap",
                             fields={"color": dict(color, native_read="default")})
            profile = dict(explicit, profiles={"color": typed_int})
            merged = port_blocks.saved_module(select(profile), profile)
            self.assertIn(b'pub(crate) mod color {', merged)
            self.assertIn(b'Some(Value::Int(value)) => *value,', merged)
            self.assertIn(b'_ => COLOR_DEFAULT,', merged)
            self.assertTrue(merged.startswith(port_blocks.saved_module(select(explicit), explicit)))

            # Direct load/writes fail closed on receiver, branch, key, field,
            # computed default, repeated write, and native conversion changes.
            only = dict(policy, fields={"visible": visible})
            invalid = [dict(only, read=[method, read]) for method in (
                "wrongDefault", "otherInput", "reversed", "premature", "repeated", "reassign")]
            invalid += [dict(only, write=[method, write]) for method in (
                "wrongGuard", "otherGuard", "nestedGuard", "wrongKey", "repeatedWrite",
                "transformed", "always", "changedField")]
            invalid += [dict(policy, fields={"color": color}, read=["deadDefault", read]),
                        dict(policy, fields={"locked": dict(locked, native_write="omit_default")}),
                        dict(only, fields={"visible": {k: v for k, v in visible.items() if k != "boolean"}}),
                        dict(policy, fields={"color": dict(color, boolean="nonzero")}),
                        dict(policy, fields={"color": dict(color, expected_default=7308695)}),
                        dict(only, fields={"visible": dict(visible, expected_default=1)}),
                        dict(only, fields={"visible": dict(visible, native_read="coerce")}),
                        dict(only, value_defaults=False), dict(only, map="serde"),
                        dict(only, read=["load", self.signature])]
            for rule in invalid:
                with self.subTest(rule=rule), self.assertRaises(ValueError):
                    select(rule)
            # Required native state stays required even when the released
            # Java codec defaults it. The selected original parent alias must
            # dominate the same literal child on both methods.
            required_color = dict(policy, fields={"color": dict(color, native_read="required",
                                                                 expected_key="color")})
            required_source = port_blocks.saved_module(select(required_color), required_color)
            self.assertIn(b'Some(Value::Int(value)) => Some(*value),\n        _ => None,', required_source)
            self.assertNotIn(b'None => Some(COLOR_DEFAULT)', required_source)
            rule = dict(owner=owner, read=["readChild", read], write=["writeChild", write],
                        map="HashMap", value_defaults=True, child="operation",
                        peer_class={"owner": peer_owner, "sha256": peer_digest},
                        fields={"limit": dict(name="limit", native_read="required", native_write="explicit",
                                              expected_key="limit", expected_default=0)})
            child = select(rule)
            self.assertEqual(child, {"limit": dict(key="limit", kind="I", default=0,
                                                   released_write="always", native_read="required",
                                                   native_write="explicit", child="operation")})
            source = port_blocks.saved_module(child, rule)
            self.assertIn(b'pub(crate) const CHILD_KEY: &str = "operation";', source)
            self.assertIn(b'pub(crate) const LIMIT_DEFAULT: i32 = 0;', source)
            self.assertIn(b'Some(Value::Int(value)) => Some(*value),\n        _ => None,', source)
            self.assertIn(b'nbt.insert(LIMIT_KEY.into(), Value::Int(value));', source)
            for direction, names, signature in (
                    ("read", ("wrongParent", "rebindChild", "conditionalChild", "copyChild",
                              "nestedChild", "otherReceiverChild"), read),
                    ("write", ("wrongWriterParent", "rebindWriter", "conditionalWriter",
                               "wrongChildKey", "parentStore"), write)):
                for method in names:
                    with self.subTest(direction=direction, method=method), self.assertRaises(ValueError):
                        select(dict(rule, **{direction: [method, signature]}))
            with self.assertRaises(ValueError):
                select(dict(rule, child="other"))
            with self.assertRaises(ValueError):
                select(dict(rule, fields={"limit": dict(rule["fields"]["limit"], expected_key="other")}))
            with self.assertRaisesRegex(ValueError, "release changed"):
                port_blocks.select_saved_fields(jar, policy, expected="0" * 64)
            # The opaque peer's exact raw class is required custody, not a
            # second generated field proof. Missing, changed or active JVM
            # alternatives must not inherit an earlier verified selection.
            for peer in ({"owner": peer_owner, "sha256": "0" * 64},
                         {"owner": "trial/AbsentPeer", "sha256": peer_digest}):
                with self.subTest(peer=peer), self.assertRaisesRegex(ValueError, "peer class"):
                    select(dict(rule, peer_class=peer))
            with zipfile.ZipFile(jar, "a") as archive:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.writestr("META-INF/versions/21/" + peer_owner + ".class", peer_path.read_bytes())
            with self.assertRaisesRegex(ValueError, "peer class"):
                port_blocks.select_saved_fields(jar, rule, expected=self.sha(jar))

    def test_required_saved_field_owner_refuses_active_class_shadow(self):
        jar = self.fixture_jar("shadow")
        profile = self.contract()
        with port_factory_receivers.reuse_class_tables():
            original = port_blocks.select_saved_fields(jar, profile, expected=self.sha(jar))
            self.assertEqual(original["height"]["key"], "Height")
            with zipfile.ZipFile(jar, "a") as archive:
                name = self.owner + ".class"
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.writestr("META-INF/versions/21/" + name, archive.read(name))
            # The newly pinned outer digest is legitimate, but even a previous
            # parsed method table cannot authorize an effective class shadow.
            with self.assertRaisesRegex(ValueError, "version-specific"):
                port_blocks.select_saved_fields(jar, profile, expected=self.sha(jar))

    def test_bounded_method_batches_keep_distinct_release_groups_and_empty_fences(self):
        def registry(jar):
            reader = port_items.Registrations()
            reader.markers = (b"",)
            with zipfile.ZipFile(jar) as archive:
                name = self.owner + ".class"
                reader("class", name, archive.read(name))
            return reader

        first = registry(self.fixture_jar("batch-first", "Height"))
        second = registry(self.fixture_jar("batch-second", "Height2"))
        empty = port_items.Registrations()
        groups = [first, empty, second]
        expected = list(port_items.method_groups(groups, "--tables"))
        key = self.owner, "load", self.signature
        self.assertIn(("STRING", "Height"), expected[0][key])
        self.assertEqual(expected[1], {})
        self.assertIn(("STRING", "Height2"), expected[2][key])
        # The same real class/internal method names in different releases
        # must not merge when a bounded input forces two JVM calls.
        limit = max(len(first.classes), len(second.classes)) + 8
        with (patch.object(port_items, "MAX_METHOD_BATCH_BYTES", limit),
              patch.object(port_items, "read_classes", wraps=port_items.read_classes) as read):
            self.assertEqual(list(port_items.method_groups(iter(groups), "--tables")), expected)
            self.assertEqual(read.call_count, 2)
            self.assertTrue(all(len(call.args[1]) + 4 <= limit for call in read.call_args_list))
        with patch.object(port_items, "MAX_METHOD_BATCH_BYTES", len(first.classes) + 3):
            with self.assertRaisesRegex(ValueError, "input limit"):
                list(port_items.method_groups([first], "--tables"))

        # A partial or extra inter-release boundary is not a legitimate
        # empty group. Reject before publishing the first table from a batch.
        row = self.owner + "\tload\t" + self.signature + "\tRETURN"
        for lines in ([row], [row, "=", "="]):
            with (patch.object(port_items, "read_classes", return_value=lines),
                  self.assertRaisesRegex(ValueError, "release boundaries")):
                next(port_items.method_groups([first, second], "--tables"))
        with patch.object(port_items, "read_classes", return_value=["=", row, row]):
            with self.assertRaisesRegex(ValueError, "duplicate method"):
                next(port_items.method_groups([first, second], "--tables"))

    def test_exact_class_table_reuse_preserves_mode_identity_and_mutation_boundary(self):
        jar = self.fixture_jar("repeat-reader")
        nested = self.owner + "$Mode"
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / (nested + ".class"), nested + ".class")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature

        def require(mode, owners=None):
            with zipfile.ZipFile(jar) as archive:
                index = port_factory_receivers.ClassIndex(archive, release.hashes, {mode: "<type>"})
                index.require(owners if owners is not None else [self.owner])
                return index.tables[mode]

        with patch.object(port_factory_receivers, "method_groups",
                          wraps=port_factory_receivers.method_groups) as reads:
            with port_factory_receivers.reuse_class_tables():
                require("--tables", [nested])
                self.assertEqual(reads.call_count, 1)
                first = require("--tables", [nested, self.owner])
                # The second alphabetic owner was a hit and the first a miss.
                # The actual output still matches the all-fresh owner order.
                self.assertEqual(list(dict.fromkeys(key[0] for key in first)), [self.owner, nested])
                body = first[method].copy()
                self.assertEqual(reads.call_count, 2)
                first[method].append(("INVENTED",))
                first.clear()
                second = require("--tables")
                self.assertEqual(second[method], body)
                self.assertEqual(reads.call_count, 2)
                typed = require("--typed-tables")
                self.assertIn(method, typed)
                self.assertEqual(reads.call_count, 3)
            self.assertEqual(require("--tables")[method], body)
            self.assertEqual(reads.call_count, 4)

    def test_registrate_lazy_dialects_share_verified_class_table_without_collapsing_modes(self):
        from port_registrate import release_methods

        jar = self.fixture_jar("registrate-reader")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature
        absent = self.owner, "absentMethod", "()V"
        with patch.object(port_factory_receivers, "method_groups",
                          wraps=port_factory_receivers.method_groups) as reads:
            with port_factory_receivers.reuse_class_tables(), zipfile.ZipFile(jar) as archive:
                direct = port_factory_receivers.ClassIndex(archive, release.hashes, {"--tables": "<type>"})
                direct.require([self.owner])
                expected = direct.tables["--tables"][method].copy()
                self.assertEqual(reads.call_count, 1)
                lazy = release_methods(release, archive)
                self.assertEqual(lazy.get(method), expected)
                self.assertEqual(reads.call_count, 1)
                lazy[method].append(("INVENTED",))
                again = release_methods(release, archive)
                self.assertEqual(again.get(method), expected)
                self.assertEqual(reads.call_count, 1)
                typed = release_methods(release, archive, lambda _: "--typed-tables")
                self.assertIsNotNone(typed.get(method))
                self.assertEqual(reads.call_count, 2)
                direct_typed = port_factory_receivers.ClassIndex(archive, release.hashes,
                                                                {"--typed-tables": "<type>"})
                direct_typed.require([self.owner])
                self.assertEqual(reads.call_count, 2)
                compact = release_methods(release, archive, None)
                self.assertEqual(compact.get(absent, "fallback"), "fallback")
                self.assertEqual(reads.call_count, 3)
                compact_again = release_methods(release, archive, None)
                self.assertEqual(compact_again.get(absent, "fallback"), "fallback")
                self.assertEqual(reads.call_count, 3)
                with self.assertRaisesRegex(ValueError, "missing release-local"):
                    lazy.get(("trial/Missing", "method", "()V"))
                self.assertEqual(reads.call_count, 3)

    def test_registrate_lazy_reader_cannot_reuse_a_shadowed_owner(self):
        from port_registrate import release_methods

        jar = self.fixture_jar("registrate-shadow")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature
        with port_factory_receivers.reuse_class_tables():
            with zipfile.ZipFile(jar) as archive:
                self.assertIsNotNone(release_methods(release, archive).get(method))
            with zipfile.ZipFile(jar, "a") as archive:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.write(self.root / (self.owner + ".class"),
                              "META-INF/versions/25/" + self.owner + ".class")
            updated = Release(jar, normalize=False)
            with zipfile.ZipFile(jar) as archive, self.assertRaisesRegex(ValueError, "version-specific"):
                release_methods(updated, archive).get(method)

    def test_optional_input_requires_an_unmodified_boxed_value(self):
        jar = self.fixture_jar("optional")
        read = "(Ltrial/Machine;Lnet/minecraft/world/level/storage/ValueInput;)V"
        write = "(Lnet/minecraft/world/level/storage/ValueOutput;J)V"
        rule = dict(owner=self.owner, read=["optional", read], write=["store", write], scalar_codec="J", map="HashMap",
                    fields={"measure": {"name": "charge", "missing": "required"}})
        selected = port_blocks.select_saved_fields(jar, rule, expected=self.sha(jar))
        self.assertEqual((selected["charge"]["key"], selected["charge"]["kind"]), ("Stored", "J"))
        with self.assertRaisesRegex(ValueError, "callback"):
            port_blocks.select_saved_fields(jar, dict(rule, read=["adjusted", read]), expected=self.sha(jar))
        with self.assertRaisesRegex(ValueError, "execution action"):
            port_blocks.select_saved_fields(jar, dict(rule, read=["probe", read],
                scalar_action=["trial/Machine$Mode", "EXECUTE"]), expected=self.sha(jar))

    def test_optional_scalar_reader_preserves_absent_and_malformed_boundaries(self):
        jar = self.fixture_jar("optional-presence")
        digest = self.sha(jar)
        read = "(Ltrial/Machine;Lnet/minecraft/world/level/storage/ValueInput;)V"
        write = "(Lnet/minecraft/world/level/storage/ValueOutput;J)V"
        field = {"name": "charge", "missing": "required", "expose_key": True}
        rule = dict(owner=self.owner, read=["optional", read], write=["store", write], scalar_codec="J",
                    map="HashMap", fields={"measure": field})
        base = port_blocks.saved_module(port_blocks.select_saved_fields(jar, rule, expected=digest), rule)
        optional = dict(rule, fields={"measure": dict(field, optional_read=True)})
        chosen = port_blocks.select_saved_fields(jar, optional, expected=digest)
        self.assertTrue(chosen["charge"]["optional_read"])
        body = port_blocks.saved_module(chosen, optional)
        extra = (
            '\n'
            '    pub(crate) fn read_optional(nbt: &HashMap<String, Value>) -> Option<Option<Self>> {\n'
            '        if nbt.contains_key(CHARGE_KEY) {\n'
            '            Self::read(nbt).map(Some)\n'
            '        } else {\n'
            '            Some(None)\n'
            '        }\n'
            '    }\n'
        ).encode()
        self.assertEqual(body.count(extra), 1)
        self.assertEqual(body.replace(extra, b""), base)
        invalid = [
            dict(optional, fields={"measure": dict(field, missing="zero", optional_read=True)}),
            dict(optional, fields={"measure": dict(field, optional_read="true")}),
            self.contract(optional_read=True),
        ]
        for policy in invalid:
            with self.subTest(policy=policy), self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, policy, expected=digest)
        compound = dict(optional, scalar_codec="I", read=["readScalar", self.signature],
                        write=["writeScalar", self.signature])
        with self.assertRaisesRegex(ValueError, "released optional input"):
            port_blocks.select_saved_fields(jar, compound, expected=digest)

    def test_named_profiles_preserve_base_codec_and_reject_nested_policy(self):
        jar = self.fixture_jar("profile")
        base = self.contract()
        options = dict(base, profiles={"cloud": self.contract(field="seed", expose_key=True)})
        digest = self.sha(jar)
        original = port_blocks.saved_module(port_blocks.select_saved_fields(jar, base, expected=digest), base)
        selected = port_blocks.select_saved_fields(jar, options, expected=digest)
        combined = port_blocks.saved_module(selected, options)
        self.assertTrue(combined.startswith(original))
        self.assertIn(b'pub(crate) mod cloud {', combined)
        self.assertIn(b'pub(crate) const SEED_KEY: &str = "Seed";', combined)
        self.assertIn(b'pub(crate) seed: i64', combined)
        for profiles in ({"match": base}, {"nested": options}):
            with self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, dict(base, profiles=profiles), expected=digest)

    def test_serde_record_profile_and_exact_existing_emitter(self):
        import sys

        jar = self.fixture_jar("serde")
        digest = self.sha(jar)
        base = self.contract()
        serde = dict(owner=self.owner, read=["loadView", self.signature], write=["saveView", self.signature],
                     map="serde", fields={"height": {"name": "strength", "missing": "zero"},
                                          "seed": {"name": "timer", "missing": "zero"}})
        original = port_blocks.saved_module(port_blocks.select_saved_fields(jar, base, expected=digest), base)
        policy = dict(base, profiles={"lever": serde})
        generated = port_blocks.saved_module(port_blocks.select_saved_fields(jar, policy, expected=digest), policy)
        self.assertTrue(generated.startswith(original))
        self.assertEqual(generated[len(original):], (
            '\n'
            'pub(crate) mod lever {\n'
            '    use serde::{Deserialize, Serialize};\n'
            '\n'
            '    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]\n'
            '    #[serde(default)]\n'
            '    pub(crate) struct SavedFields {\n'
            '        #[serde(rename = "Height")]\n'
            '        pub(crate) strength: i32,\n'
            '        #[serde(rename = "Seed")]\n'
            '        pub(crate) timer: i64,\n'
            '    }\n'
            '}\n'
        ).encode())
        for replacement in ({"missing": "required"}, {"access": "take"}, {"setter": True}, {"expose_key": True}):
            fields = {**serde["fields"], "height": {**serde["fields"]["height"], **replacement}}
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, dict(serde, fields=fields), expected=digest)
        with self.assertRaisesRegex(ValueError, "direct unguarded"):
            port_blocks.select_saved_fields(jar, dict(serde, guard="controller"), expected=digest)
        with self.assertRaisesRegex(ValueError, "signed integer wire types"):
            port_blocks.select_saved_fields(jar, dict(serde, fields={"window": {"name": "window", "missing": "zero"}}),
                                            expected=digest)

        rule = self.root / "saved-rules.json"
        rule.write_text(json.dumps(policy), encoding="utf-8")
        script = str(Path(port_blocks.__file__).resolve())
        args = [sys.executable, "-B", script, str(jar), "--saved-fields", str(rule)]
        result = subprocess.run([*args, "--source-sha256", digest], capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, generated)
        for invalid in (args, [*args, "--source-sha256", "0" * 64]):
            result = subprocess.run(invalid, capture_output=True)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertFalse(result.stdout)
        output = self.root / "saved.rs"
        output.write_bytes(generated)
        result = subprocess.run([*args, "--source-sha256", digest, "--check", str(output)], capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        output.write_bytes(generated + b"\n")
        result = subprocess.run([*args, "--source-sha256", digest, "--check", str(output)], capture_output=True)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertFalse(result.stdout)

    def test_machine_only_module_adopts_real_compiled_saved_fields_without_surveying_unowned_rules(self):
        import port_goals
        import port_plan

        jar = self.fixture_jar("demand")
        port = self.root / "demand-port"
        policy = self.contract()
        selected = port_blocks.select_saved_fields(jar, policy, expected=self.sha(jar))
        rust = port_blocks.saved_module(selected, policy)
        output = port / port_blocks.SAVED_FIELDS
        output.parent.mkdir(parents=True)
        output.write_bytes(rust)
        (port / "Cargo.toml").write_text('[package]\nname="testmod"\n')
        (port / "persisted-rules.json").write_text(json.dumps(policy))
        # Bad unadopted material must still be visible to the complete --plan
        # survey but cannot make an unrelated persisted module adoption fail.
        (port / "goal-rules.json").write_text("{bad")
        entry = dict(port=str(port), jar=str(jar), sha256=self.sha(jar))
        with patch.object(port_goals, "batch", side_effect=AssertionError("unowned behavior survey")):
            result = port_modules.refresh([entry], adopt={"persisted"}, explicit=True, write=True)
            self.assertEqual(result[0]["modules"], ["persisted"])
            self.assertEqual(port_modules.read_lock(port)["modules"]["persisted"]["sha256"], self.sha(output))
            self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])
        rows = list(port_plan.generated(entry, entry))
        self.assertEqual(next(row["status"] for row in rows if row.get("family") == "goal"), "review")
        self.assertEqual(output.read_bytes(), rust)

    def test_paired_typed_field_adoption_and_release_key_migration_guard(self):
        jar = self.fixture_jar("original")
        policy = self.contract(setter=True)
        policy["fields"]["window"] = {"name": "window", "missing": "zero"}
        selection = port_blocks.select_saved_fields(jar, policy, expected=self.sha(jar))
        self.assertEqual([(name, row["key"], row["kind"]) for name, row in selection.items()],
                         [("height", "Height", "I"), ("window", "Window", "Z")])
        rust = port_blocks.saved_module(selection, policy)
        self.assertIn(b"return None", rust)
        self.assertIn(b'nbt.get("Window"), Some(Value::Byte(1))', rust)
        self.assertIn(b'fn set_height(nbt: &mut HashMap<String, Value>, value: i32)', rust)
        port = self.root / "mods/testmod"
        output = port / port_blocks.SAVED_FIELDS
        output.parent.mkdir(parents=True)
        output.write_bytes(rust)
        (port / "Cargo.toml").write_text('[package]\nname="testmod"\n')
        (port / "persisted-rules.json").write_text(json.dumps(policy))
        original = dict(jar=str(jar), sha256=self.sha(jar), port=str(port))
        _, pending, lock = port_modules.prepare(port, original, None, {"persisted"})
        self.assertEqual(lock["modules"]["persisted"]["sha256"], self.sha(output))
        for path, raw in pending.items():
            path.write_bytes(raw)
        renamed = self.fixture_jar("renamed", "Height2")
        with self.assertRaisesRegex(ValueError, "review changed saved-field keys or types"):
            port_modules.prepare(port, dict(original, jar=str(renamed), sha256=self.sha(renamed)),
                                 original, set())
        self.assertEqual(output.read_bytes(), rust)

    def test_opaque_recipes_do_not_generate_fields_from_name_only(self):
        jar = self.fixture_jar("control")
        for reader in ("inverted", "nested", "wrongReceiver", "wrongType",
                       "duplicate", "replacedArgument", "wrongKey"):
            with self.subTest(reader=reader), self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, self.contract(reader), expected=self.sha(jar))
        guardless = self.contract()
        guardless.pop("guard")
        with self.assertRaisesRegex(ValueError, "scope"):
            port_blocks.select_saved_fields(jar, guardless, expected=self.sha(jar))
        unguarded = self.contract(field="seed", access="take")
        selection = port_blocks.select_saved_fields(jar, unguarded, expected=self.sha(jar))
        self.assertIn(b'Some(Value::Long(value)) => value', port_blocks.saved_module(selection, unguarded))
        self.assertIn(b'nbt.remove("Seed")', port_blocks.saved_module(selection, unguarded))
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_blocks.select_saved_fields(jar, unguarded, expected="0" * 64)

    def test_loaded_private_reader_requires_same_tag_and_unconditional_tail_call(self):
        jar = self.fixture_jar("delegation")
        seed = self.contract(field="seed")
        seed["read"] = ["forwarding", self.signature]
        seed["read_via"] = "ownRead"
        digest = self.sha(jar)
        self.assertEqual(port_blocks.select_saved_fields(jar, seed, expected=digest)["seed"]["key"], "Seed")
        for caller, target in (("replaceTag", "ownRead"), ("branchOver", "ownRead"), ("overridable", "publicRead")):
            with self.subTest(caller=caller), self.assertRaisesRegex(ValueError, "unproved private"):
                port_blocks.select_saved_fields(jar, dict(seed, read=[caller, self.signature],
                                                         read_via=target), expected=digest)


class ReleasedFullOutlineMaterial(unittest.TestCase):
    def test_fresh_constructor_needs_actual_plain_block_and_no_offset_mutator(self):
        block = port_blocks.BLOCK
        settings = port_blocks.SETTINGS
        props = f"L{settings};"
        code = [
            ("NEW", block), ("DUP",), ("INVOKESTATIC", settings, "of", f"(){props}"),
            ("GETSTATIC", port_blocks.COLOR, "METAL", f"L{port_blocks.COLOR};"),
            ("INVOKEVIRTUAL", settings, "mapColor", f"(L{port_blocks.COLOR};){props}"),
            ("FLOAT", "5.0"), ("FLOAT", "15.0"),
            ("INVOKEVIRTUAL", settings, "strength", f"(FF){props}"),
            ("INVOKESPECIAL", block, "<init>", f"({props})V"), ("ARETURN",),
        ]
        self.assertTrue(port_blocks._outline_plain_factory(code))
        for mutator in ("dynamicShape", "noOcclusion", "offsetType"):
            with self.subTest(mutator=mutator):
                self.assertFalse(port_blocks._outline_plain_factory(
                    code[:-2] + [("INVOKEVIRTUAL", settings, mutator, f"(){props}")] + code[-2:]))
        self.assertFalse(port_blocks._outline_plain_factory(
            [("NEW", port_blocks.BASE + "SlabBlock"), *code[1:]]))

    def test_registrate_cube_needs_real_child_and_unchanged_vanilla_donor(self):
        import port_registrate as reg

        props = f"L{port_blocks.SETTINGS};"
        builder = f"L{reg.BLOCK_BUILDER};"
        supplier = f"L{reg.API}/util/nullness/NonNullSupplier;"
        fn = f"L{reg.API}/util/nullness/NonNullFunction;"
        owner = "trial/AllBlocks"
        donor = (owner, "donor", f"()L{port_blocks.BLOCK};")
        methods = {
            donor: [("STATIC",), ("GETSTATIC", port_blocks.BASE + "Blocks", "IRON_BLOCK",
                                  f"L{port_blocks.BLOCK};"), ("ARETURN",)],
        }
        factory = ("LAMBDA", "apply", f"(){fn}", "CONSTRUCTOR", port_blocks.BLOCK, "<init>", f"({props})V")
        initial = [("LAMBDA", "get", f"(){supplier}", "STATIC", *donor),
                   ("INVOKEVIRTUAL", reg.BLOCK_BUILDER, "initialProperties", f"({supplier}){builder}")]
        item = ("INVOKEVIRTUAL", reg.BLOCK_BUILDER, "simpleItem", f"(){builder}")
        with patch.object(port_blocks, "templates", return_value=({"IRON_BLOCK": {}}, {})):
            self.assertTrue(port_blocks._outline_registrate_chain(
                methods, factory, initial + [item, reg.BLOCK_REGISTER]))
            self.assertFalse(port_blocks._outline_registrate_chain(
                methods, factory, initial + [reg.BLOCK_REGISTER]))
            self.assertFalse(port_blocks._outline_registrate_chain(
                methods, factory, initial + [item, item, reg.BLOCK_REGISTER]))
            replacement = ("INVOKEVIRTUAL", reg.BLOCK_BUILDER, "onRegister", f"(){builder}")
            self.assertFalse(port_blocks._outline_registrate_chain(
                methods, factory, initial + [replacement, item, reg.BLOCK_REGISTER]))
            methods[donor][1] = ("GETSTATIC", port_blocks.BASE + "Blocks", "OAK_SLAB", f"L{port_blocks.BLOCK};")
            self.assertFalse(port_blocks._outline_registrate_chain(
                methods, factory, initial + [item, reg.BLOCK_REGISTER]))
        methods[donor][1] = ("GETSTATIC", port_blocks.BASE + "Blocks", "IRON_BLOCK", f"L{port_blocks.BLOCK};")
        with patch.object(port_blocks, "templates", return_value=({}, {})):
            self.assertFalse(port_blocks._outline_registrate_chain(
                methods, factory, initial + [item, reg.BLOCK_REGISTER]))

    def test_native_donor_templates_require_actual_full_outline_and_collision(self):
        blocks, _ = port_blocks.templates()
        self.assertIn("IRON_BLOCK", blocks)
        self.assertIn("RAW_GOLD_BLOCK", blocks)
        self.assertNotIn("OAK_SLAB", blocks)
        self.assertNotIn("SPAWNER", blocks)

    def test_native_donors_resolve_block_defaults_and_state_overrides(self):
        blocks, sounds = port_blocks.templates(materials_only=True)
        self.assertTrue(blocks["IRON_BLOCK"]["tool"])
        self.assertFalse(blocks["OAK_PLANKS"]["tool"])
        self.assertEqual(sounds["WOOD"], "minecraft:oak_planks")
        self.assertNotIn("minecraft:water", sounds.values())
        self.assertNotIn("DECORATED_POT", blocks)

    def test_module_lock_cannot_name_another_ports_outline_resource(self):
        with tempfile.TemporaryDirectory() as directory:
            port = Path(directory) / "trial"
            port.mkdir()
            rules = port / "full_outline_materials-rules.json"
            rules.write_text(json.dumps(dict(namespace="trial_mod")), encoding="utf-8")
            name = "full_outline_materials"
            raw = b"# Released source SHA-256: a\ntrial_mod:stone\n"
            path = "resources/assets/trial_mod/moddedmc/full_outline_materials.txt"
            self.assertEqual(port_modules.output_path(port, name), path)
            self.assertEqual(port_modules.describe(port, name, raw)["path"], path)
            data = dict(format=1, package="trial", mods=["trial_mod"], sha256="a" * 64,
                        modules={name: {"path": path}})
            lock = port / port_modules.LOCK
            lock.write_text(json.dumps(data), encoding="utf-8")
            self.assertEqual(port_modules.read_lock(port), data)
            data["modules"][name]["path"] = path.replace("/trial_mod/", "/other/")
            lock.write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "invalid full_outline_materials path"):
                port_modules.read_lock(port)
            data["modules"][name]["path"] = path
            data["mods"] = ["other_mod"]
            lock.write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "not owned by the locked release"):
                port_modules.read_lock(port)
            rules.write_text(json.dumps(dict(namespace="../other")), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "invalid native outline"):
                port_modules.output_path(port, name)
            import port_plan
            entry = dict(port=str(port), jar=str(port / "unselected.jar"), sha256="a" * 64)
            self.assertEqual(list(port_plan.generated(entry, entry, families={"persisted"})), [])
            report = list(port_plan.generated(entry, entry))
            problem = next(row for row in report if row.get("family") == name)
            self.assertEqual(problem["status"], "review")
            self.assertIn("invalid native outline", problem["reason"])
