"""Offline tests for port_jar.py. Only synthetic archives belong in the repository."""

import io
import json
import os
import stat
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import port_crafting
import port_jar
import port_recipes
from port_conditions import enabled

RECIPE = "data/demo/recipe/widget.json"
SHAPED = {"type": "minecraft:crafting_shaped", "pattern": [" S", "S "],
          "key": {"S": "minecraft:stick"}, "result": {"id": "demo:widget", "count": 3}}


class ImportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.crate = self.root / "demo"

    def jar(self, files, name="new.jar"):
        path = self.root / name
        with zipfile.ZipFile(path, "w") as z:
            for key, value in files.items():
                z.writestr(key, json.dumps(value) if isinstance(value, dict) else value)
        return str(path)

    def invoke(self, *args, status=0):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = port_jar.main(["--json", *map(str, args)])
        self.assertEqual(code, status, err.getvalue() + out.getvalue())
        return json.loads(out.getvalue()) if out.getvalue() else err.getvalue()

    def init(self, path):
        self.invoke(path, "--port", self.crate, "--select", "demo/recipe/*", "--write", "--init")
        return self.crate / "resources" / RECIPE


    def test_local_data_keeps_regular_resources_and_canonical_alias_checks(self):
        self.assertEqual(port_jar.local_data(self.crate), {})
        data = self.crate / "resources/data"
        recipe = data / "demo/recipes/widget.json"
        tag = data / "demo/tags/items/foods/green.json"
        for path in (recipe, tag):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("{}", encoding="utf-8")
        (data / "notes.txt").write_text("not a resource", encoding="utf-8")
        self.assertEqual(port_jar.local_data(self.crate), {
            "demo/recipe/widget.json": recipe,
            "demo/tags/item/foods/green.json": tag,
        })
        duplicate = data / "demo/recipe/widget.json"
        duplicate.parent.mkdir()
        duplicate.write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate data alias"):
            port_jar.local_data(self.crate)

    def test_tag_examples_use_only_guarded_local_tag_roots_and_keep_choices(self):
        data = self.crate / "resources/data"
        stock = self.root / "engine/pumpkin/assets/datapack/data"
        files = {
            stock / "demo/tags/item/foods/green.json": {"values": ["minecraft:coal"]},
            stock / "demo/tags/item/stock_only.json": {"values": ["minecraft:paper"]},
            data / "demo/tags/items/foods/green.json": {
                "values": [{"id": "other:optional", "required": False},
                           "minecraft:apple", "minecraft:carrot"]},
            data / "demo/tags/item/local_only.json": {"values": ["minecraft:stick"]},
            data / "demo/tags/fluids/river.json": {
                "values": ["minecraft:flowing_water", "minecraft:water"]},
            data / "demo/recipes/unrelated.json": SHAPED,
        }
        for path, value in files.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(value), encoding="utf-8")
        fake_script = self.root / "scripts/port_crafting.py"
        scan_dir = os.scandir
        with patch.object(port_crafting, "__file__", str(fake_script)):
            with patch.object(port_jar.os, "scandir", wraps=scan_dir) as scan:
                self.assertEqual(port_crafting.tag_examples(self.crate, alternatives=True), {
                    "demo:foods/green": ["minecraft:apple", "minecraft:carrot"],
                    "demo:stock_only": ["minecraft:paper"],
                    "demo:local_only": ["minecraft:stick"],
                })
            scanned = {Path(call.args[0]).resolve() for call in scan.call_args_list}
            self.assertNotIn(data / "demo/recipes", scanned)
            self.assertNotIn(data / "demo/tags/fluids", scanned)
            self.assertEqual(port_crafting.tag_examples(self.crate)["demo:foods/green"],
                             "minecraft:apple")
            self.assertEqual(port_crafting.tag_examples(self.crate, "fluid", alternatives=True),
                             {"demo:river": ["minecraft:water", "minecraft:flowing_water"]})

            # Do not silently overwrite the same canonical tag via two folder aliases.
            duplicate = data / "demo/tags/item/foods/green.json"
            duplicate.parent.mkdir()
            duplicate.write_text('{"values":["minecraft:stone"]}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "duplicate data alias"):
                port_crafting.tag_examples(self.crate)

    def test_tag_examples_refuse_linked_local_roots_ancestors_and_json_before_read(self):
        outside = self.root / "synthetic-outside"
        outside.mkdir()
        external = outside / "synthetic.json"
        external.write_text('{"values":["minecraft:stone"]}', encoding="utf-8")
        fake_script = self.root / "scripts/port_crafting.py"
        scan_dir = os.scandir
        for relative, is_directory in [
            ("", True), ("linked_namespace", True), ("demo/tags", True),
            ("demo/tags/items", True), ("demo/tags/item/linked_subtree", True),
            ("demo/tags/item/linked.json", False),
        ]:
            with self.subTest(relative=relative):
                port = self.root / ("case-" + relative.replace("/", "_"))
                target = port / "resources/data" / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                try:
                    target.symlink_to(outside if is_directory else external,
                                      target_is_directory=is_directory)
                except (OSError, NotImplementedError) as error:
                    self.skipTest(f"symlinks unavailable: {error}")
                with (patch.object(port_crafting, "__file__", str(fake_script)),
                      patch.object(port_jar.os, "scandir", wraps=scan_dir) as scan,
                      patch.object(Path, "read_text", side_effect=AssertionError("linked tag read")) as read):
                    with self.assertRaisesRegex(ValueError, "linked or indirect"):
                        port_crafting.tag_examples(port)
                    read.assert_not_called()
                scanned = [Path(call.args[0]).resolve() for call in scan.call_args_list]
                self.assertFalse(any(path.is_relative_to(outside) for path in scanned), scanned)

    def test_local_data_refuses_links_before_enumerating_their_targets(self):
        outside = self.root / "sibling"
        outside.mkdir()
        (outside / "synthetic.json").write_text("{}", encoding="utf-8")
        resource_dir = self.crate / "resources"
        resource_dir.mkdir(parents=True)
        data = resource_dir / "data"

        def link(path, target, *, directory):
            try:
                path.symlink_to(target, target_is_directory=directory)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"symlinks unavailable: {error}")

        # A linked inventory root is rejected before even its first scandir.
        link(data, outside, directory=True)
        with patch.object(port_jar.os, "scandir", side_effect=AssertionError("linked root scan")) as scan:
            with self.assertRaisesRegex(ValueError, "linked or indirect"):
                port_jar.local_data(self.crate)
            scan.assert_not_called()
        data.unlink()
        resource_dir.rmdir()

        # A link in a parent component also makes the whole inventory indirect.
        (outside / "data").mkdir()
        link(resource_dir, outside, directory=True)
        with patch.object(port_jar.os, "scandir", side_effect=AssertionError("linked parent scan")) as scan:
            with self.assertRaisesRegex(ValueError, "linked or indirect"):
                port_jar.local_data(self.crate)
            scan.assert_not_called()
        resource_dir.unlink()
        resource_dir.mkdir()

        # Neither an unrelated child directory nor a cycle back to the root
        # is entered. The regular root is the only scanned directory.
        data.mkdir()
        scan_dir = os.scandir
        child = data / "linked"
        for target in (outside, data):
            with self.subTest(target=target.name):
                link(child, target, directory=True)
                try:
                    with patch.object(port_jar.os, "scandir", wraps=scan_dir) as scan:
                        with self.assertRaisesRegex(ValueError, "linked or indirect"):
                            port_jar.local_data(self.crate)
                        scan.assert_called_once_with(str(data))
                finally:
                    child.unlink()

        # A linked JSON file is not returned as a local resource either.
        child = data / "linked.json"
        link(child, outside / "synthetic.json", directory=False)
        try:
            with patch.object(port_jar.os, "scandir", wraps=scan_dir) as scan:
                with self.assertRaisesRegex(ValueError, "linked or indirect"):
                    port_jar.local_data(self.crate)
                scan.assert_called_once_with(str(data))
        finally:
            child.unlink()

    @unittest.skipUnless(hasattr(os, "mkfifo"), "requires a local synthetic FIFO")
    def test_local_data_refuses_nonregular_json_without_opening_it(self):
        data = self.crate / "resources/data"
        data.mkdir(parents=True)
        fifo = data / "not-a-file.json"
        os.mkfifo(fifo)
        try:
            with self.assertRaisesRegex(ValueError, "not a regular data file"):
                port_jar.local_data(self.crate)
        finally:
            fifo.unlink()

    def test_local_data_entry_reparse_metadata_is_checked_without_following(self):
        # Synthetic Windows junction/reparse metadata. No test needs to create
        # a real junction or inspect a non-test filesystem target.
        entry = Mock()
        entry.is_symlink.return_value = False
        entry.stat.return_value = SimpleNamespace(st_file_attributes=stat.FILE_ATTRIBUTE_REPARSE_POINT)
        self.assertTrue(port_jar.linked_data_entry(entry, windows=True))
        entry.stat.assert_called_once_with(follow_symlinks=False)
        entry.stat.reset_mock()
        entry.stat.return_value = SimpleNamespace(st_file_attributes=0)
        self.assertFalse(port_jar.linked_data_entry(entry, windows=True))
        entry.stat.assert_called_once_with(follow_symlinks=False)
        entry.stat.reset_mock()
        self.assertFalse(port_jar.linked_data_entry(entry, windows=False))
        entry.stat.assert_not_called()
        entry.is_symlink.return_value = True
        self.assertTrue(port_jar.linked_data_entry(entry, windows=True))
        entry.stat.assert_not_called()

    def test_member_receipt_reuses_complete_archive_without_decoded_data_or_shared_mutation(self):
        files = {
            "fabric.mod.json": '{"id":"demo"}',
            "data/demo/recipes/widget.json": dict(SHAPED, result={"item": "demo:widget"}),
            RECIPE: SHAPED,
            "data/demo/worldgen/biome/broken.json": '{"bad":',
            "assets/demo/models/block/widget.json": '{"parent":"minecraft:block/block"}',
            "demo/Owner.class": b"class witness",
        }
        source = self.jar(files)
        cold = port_jar.Release(source, normalize=False)
        expected = list(cold.hashes.items())

        def image(receipt):
            self.assertFalse(hasattr(receipt, "data"))
            return list(receipt.hashes.items())

        self.assertEqual(image(port_jar.Release.members(source)), expected)
        with port_jar.reuse_release_metadata():
            # A real recipe/plan reader starts with the normalized variant.
            # Its verified raw tier can answer a later selected-owner query
            # before an unnormalized decoded snapshot has even been made.
            port_jar.Release(source)
            cache = port_jar._RELEASE_REUSE.get()
            raw_key = (cold.sha256,)
            variant_key = (cold.sha256, None, False, False)
            self.assertIn(raw_key, cache)
            self.assertNotIn(variant_key, cache)
            with (patch.object(port_jar, "deepcopy", side_effect=AssertionError("decoded clone")),
                  patch.object(port_jar, "_restore_raw_release", side_effect=AssertionError("data replay")),
                  patch.object(zipfile.ZipFile, "read", side_effect=AssertionError("member inflation")),
                  patch.object(port_jar.hashlib, "file_digest", wraps=port_jar.hashlib.file_digest) as digest):
                selected = port_jar.Release.members(source)
                self.assertEqual(selected.source_path, Path(source))
                self.assertEqual(selected.sha256, cold.sha256)
                self.assertEqual(image(selected), expected)
                selected.hashes.clear()
                again = port_jar.Release.members(source)
                self.assertEqual(image(again), expected)
                self.assertEqual(digest.call_count, 2)
            self.assertNotIn(variant_key, cache)
            full = port_jar.Release(source, normalize=False)
            self.assertEqual(list(full.hashes.items()), expected)
            self.assertEqual(full.data, cold.data)
            self.assertEqual(full.issues, cold.issues)
            self.assertIn(variant_key, cache)
            # The retained exact variant alone is also complete authority.
            cache.pop(raw_key)
            with (patch.object(port_jar, "deepcopy", side_effect=AssertionError("decoded clone")),
                  patch.object(port_jar, "_restore_raw_release", side_effect=AssertionError("data replay")),
                  patch.object(zipfile.ZipFile, "read", side_effect=AssertionError("member inflation"))):
                self.assertEqual(image(port_jar.Release.members(source)), expected)
            # A changed source path cannot borrow either old receipt.
            changed = self.jar({**files, "demo/Owner.class": b"new class witness"})
            fresh = port_jar.Release.members(changed)
            self.assertNotEqual(fresh.sha256, cold.sha256)
            self.assertNotEqual(fresh.hashes["class", "demo/Owner.class"],
                                cold.hashes["class", "demo/Owner.class"])
            self.assertEqual(image(fresh), list(port_jar.Release(changed, normalize=False).hashes.items()))

    def test_imports_legacy_and_modern_random_loot_without_widening_choices(self):
        legacy = {"pools": [{"entries": [
            {"type": "minecraft:item", "name": "minecraft:leather_boots",
             "functions": [{"function": "minecraft:enchant_randomly",
                            "enchantments": ["minecraft:depth_strider"]}]},
            {"type": "minecraft:item", "name": "minecraft:book",
             "functions": [{"function": "minecraft:enchant_randomly", "enchantments": []}]},
        ]}]}
        modern_functions = [
            {"function": "minecraft:set_damage", "damage": {"min": 0.15, "max": 0.8}},
            {"function": "minecraft:enchant_randomly", "options": "#minecraft:on_random_loot"},
        ]
        modern = {"pools": [{"entries": [{"type": "minecraft:item", "name": "demo:knife",
                                         "functions": modern_functions}]}]}
        implicit = {"pools": [{"entries": [{"type": "minecraft:item", "name": "minecraft:book",
                                           "functions": [{"function": "minecraft:enchant_randomly"}]}]}]}
        source = self.jar({"data/demo/loot_tables/barter.json": legacy,
                           "data/demo/loot_table/chest.json": modern,
                           "data/demo/loot_table/monster_box.json": implicit})
        release = port_jar.Release(source)
        table, _ = release.data["demo/loot_table/barter.json"]
        first, second = table["pools"][0]["entries"]
        self.assertEqual(first["functions"], [{"function": "minecraft:enchant_randomly",
                                             "options": ["minecraft:depth_strider"],
                                             "only_compatible": False}])
        self.assertEqual(second["functions"], [{"function": "minecraft:enchant_randomly"}])
        self.assertEqual(release.data["demo/loot_table/chest.json"][0], modern)
        self.assertEqual(release.data["demo/loot_table/monster_box.json"][0], implicit)
        legacy["pools"][0]["entries"][0]["functions"][0]["options"] = "minecraft:unbreaking"
        conflict = self.jar({"data/demo/loot_tables/barter.json": legacy}, "conflict.jar")
        self.assertIn("demo/loot_table/barter.json", port_jar.Release(conflict).issues)

    def test_reviewed_data_map_update_keeps_tag_priority_and_protects_local_changes(self):
        name = "demo/data_maps/item/prices.json"
        values = {"demo:fruit": {"cost": {"buy": 3}}, "#other:food": {"cost": {"buy": 1.5}}}
        old = self.jar({RECIPE: SHAPED, "data/" + name: dict(values=values)}, "old.jar")
        self.init(old)
        args = ["--port", self.crate, "--select", "demo/data_maps/*", "--write"]
        row, = self.invoke(old, *args, status=1)["data"]
        self.assertEqual(row["status"], "review data_maps")
        policy = {name: {"cost": {"buy": "nonnegative_float", "limit": "nonnegative_int"}}}
        (self.crate / "data-map-rules.json").write_text(json.dumps(policy))
        args = ["--port", self.crate, "--reviewed-maps", "--write"]
        self.invoke(old, *args)
        path = self.crate / "resources/data" / name
        reversed_values = dict(reversed(list(values.items())))
        new = self.jar({"data/" + name: dict(values=reversed_values),
                        "data/demo/data_maps/item/unreviewed.json": dict(values={"demo:fruit": 8})})
        row, = self.invoke(new, *args, "--against", old)["data"]
        self.assertEqual(row["status"], "update")
        self.assertEqual(list(json.loads(path.read_bytes())["values"]), list(reversed_values))
        self.assertFalse(path.with_name("unreviewed.json").exists())
        self.invoke(new, "--port", self.crate, "--reviewed-maps", "--check")
        edit = dict(replace=True, values=values, remove=["demo:fruit"])
        path.write_text(json.dumps(edit))
        row, = self.invoke(old, *args, "--against", new, status=1)["data"]
        self.assertEqual(row["status"], "local edit")
        self.assertEqual(json.loads(path.read_bytes()), edit)

    def test_data_map_schema_is_per_file_and_refuses_unhandled_values_before_writing(self):
        self.init(self.jar({RECIPE: SHAPED}))
        name = "demo/data_maps/item/prices.json"
        other = "demo/data_maps/item/limits.json"
        rules = self.crate / "data-map-rules.json"
        args = ["--port", self.crate, "--select", "demo/data_maps/*", "--write"]
        rules.write_text(json.dumps({name: {"count": "nonnegative_int"}, other: "positive_float"}))
        for bad in ({"count": True}, {"count": -1}, {"count": 2**31}, {"count": 1.5},
                    {"future_field": 1}, {"neoforge:conditions": []}, 1):
            with self.subTest(bad=bad):
                jar = self.jar({"data/" + name: dict(values={"demo:x": bad}),
                                "data/" + other: dict(replace=True, values={"#demo:y": 3})})
                rows = self.invoke(jar, *args, status=1)["data"]
                self.assertEqual({r["path"]: r["status"] for r in rows},
                                 {other: "add", name: "review data map value for demo:x"})
                self.assertFalse((self.crate / "resources/data" / other).exists())
        for bad in (dict(remove=["a:"]), dict(remove=[{}]), dict(replace=1), dict(conditions=[]),
                    dict(values={"demo:x": 0}), dict(values={"demo:x": 1e-50})):
            jar = self.jar({"data/" + other: bad})
            self.invoke(jar, *args, status=1)
        rules.write_text(json.dumps({name: {"count": "unknown"}}))
        self.assertIn("unknown map value schema", self.invoke(jar, *args, status=2))
        rules.write_text(json.dumps({"demo/data_maps/item/*.json": "positive_int"}))
        self.assertIn("invalid data path", self.invoke(jar, *args, status=2))

    def test_reviewed_map_variants_keep_conditions_and_validate_inactive_payloads(self):
        self.init(self.jar({RECIPE: SHAPED}))
        name = "demo/data_maps/item/fuels.json"
        record = {"$required": ["amount"], "amount": "positive_int", "hot": "bool", "out": "single_item"}
        rules = self.crate / "data-map-rules.json"
        rules.write_text(json.dumps({name: {"$fabric_conditions": ["positive_int", record]}}))
        args = ["--port", self.crate, "--reviewed-maps", "--write"]
        def jar(x):
            return self.jar({"data/" + name: {"values": {"demo:one": 2, "demo:two": x}}})

        condition = {"condition": "fabric:all_mods_loaded", "values": ["other"]}
        payload = {"amount": 10, "hot": True, "out": {"id": "minecraft:bucket", "Count": 1}}
        wrapped = {"fabric:load_conditions": [condition], "replace": False, "value": payload}
        for bad in ({"hot": True}, dict(payload, hot=1), dict(payload, out={"id": "#demo:tag", "Count": 1}),
                    dict(payload, out={"id": "demo:x", "Count": 2}), dict(wrapped, value=0),
                    dict(wrapped, replace=True), dict(wrapped, extra=True),
                    dict(wrapped, **{"fabric:load_conditions": [{"condition": "fabric:not", "value": condition}]})):
            with self.subTest(bad=bad):
                self.assertIn("review data map value", self.invoke(jar(bad), *args, status=1)["data"][0]["status"])
        self.invoke(jar(wrapped), *args)
        saved = json.loads((self.crate / "resources/data" / name).read_text())
        self.assertEqual(saved["values"]["demo:two"], wrapped)
        record["$required"] = ["unknown"]
        rules.write_text(json.dumps({name: record}))
        self.assertIn("required fields", self.invoke(jar(wrapped), *args, status=2))

    def test_compatibility_selects_only_required_missing_tags_with_proven_current_members(self):
        files = {"fabric.mod.json": {"id": "demo"}}
        paths = ["item/crops/rice", "block/crops/rice", "item/crops/oat"]
        tag = {"values": ["demo:rice"]}
        for path in paths:
            files["data/c/tags/" + path + ".json"] = tag
        current = self.jar(files)
        self.invoke(current, "--port", self.crate, "--select", "c/tags/*", "--init", "--write")
        old = self.jar({p.replace("c/tags/item/", "forge/tags/items/").replace("c/tags/block/", "forge/tags/blocks/"): v
                        for p, v in files.items()}, "forge.jar")
        original = "forge/tags/item/crops/rice.json"
        native = self.crate / "resources/data"
        report = self.root / "results.json"
        request = dict(path="kitchen/tags/item/cook.json", registry="item", required=True,
                       member="#forge:crops/rice", status="unknown member")
        provider = dict(package="demo", sha256=port_jar.Release(current).sha256, package_sha256="a" * 64,
                        checks=[dict(path="c/tags/item/crops/rice.json", required=True,
                                     member="demo:rice", status="present")])
        consumer = dict(package="kitchen", checks=[request, dict(request, required=False, member="#forge:crops/oat")])
        args = [old, "--port", self.crate, "--compat-tags", current, report, "--select", "forge/tags/*"]
        report.write_text(json.dumps(dict(packages=[provider, consumer])))
        result = self.invoke(*args, "--write")
        self.assertEqual(result["data"], [dict(path=original, status="add")])
        self.assertEqual(result["compat_tags"]["tags"][0]["consumers"], [request["path"]])
        self.assertEqual(json.loads((native / original).read_bytes()), tag)
        self.assertEqual(list((native / "forge").rglob("*.json")), [native / original])
        self.invoke(*args, "--check")
        (native / original).write_text('{"values":["demo:other"]}')
        self.invoke(*args, "--write", status=1)
        self.assertEqual(json.loads((native / original).read_bytes())["values"], ["demo:other"])
        provider["checks"].clear()
        report.write_text(json.dumps(dict(packages=[provider, consumer])))
        self.assertIn("unverified", self.invoke(*args, "--check", status=1)["data"][0]["status"])
        files["data/c/tags/item/crops/rice.json"] = dict(values=["demo:other"])
        self.jar(files)
        self.assertIn("current release", self.invoke(*args, "--write", status=2))
        provider["sha256"] = port_jar.Release(current).sha256
        report.write_text(json.dumps(dict(packages=[provider, consumer])))
        self.assertIn("identical direct", self.invoke(*args, "--write", status=1)["data"][0]["status"])
        self.jar({"fabric.mod.json": {"id": "different"}})
        self.assertIn("same single mod", self.invoke(*args, "--write", status=2))

    def test_jar_delta_ignores_layout_and_json_whitespace_but_keeps_code_and_removals(self):
        prev = self.jar({RECIPE.replace("recipe/", "recipes/"): SHAPED, "a.class": b"old",
                         "lib/embedded.jar": b"zip"}, "prev.jar")
        release = self.jar({RECIPE: json.dumps(SHAPED, indent=4), "a.class": b"new",
                            "demo.mixins.json": {}})
        result = self.invoke(release, "--against", prev)
        self.assertEqual(result["data"], [])
        self.assertEqual([(e["kind"], e["change"]) for e in result["changes"]],
                         [("class", "changed"), ("mixin", "added"), ("nested", "removed")])

    def test_three_way_update_preserves_edits_and_never_deletes_retired_data(self):
        old = self.jar({RECIPE: SHAPED}, "old.jar")
        target = self.init(old)
        newer = self.jar({RECIPE: dict(SHAPED, group="new")})
        args = ["--port", self.crate, "--select", "*", "--against", old, "--write"]
        target.write_text(json.dumps(dict(SHAPED, group="manual")))
        self.invoke(newer, *args, status=1)
        self.assertEqual(json.loads(target.read_bytes())["group"], "manual")
        target.write_text(json.dumps(SHAPED, indent=2))
        self.invoke(newer, *args)
        self.assertEqual(json.loads(target.read_bytes())["group"], "new")
        self.invoke(newer, "--port", self.crate, "--check")
        self.invoke(self.jar({}), *args, status=1)
        self.assertTrue(target.exists())

    def test_player_accessories_round_trip_and_no_change_selection(self):
        slot = "data/demo/curios/entities/player.json"
        tag = "data/curios/tags/items/back.json"
        files = {slot: {"entities": ["player"], "slots": ["back"]},
                 tag: {"values": ["demo:bag", "demo:large_bag"]}}
        old = self.jar(files, "first.jar")
        args = ["--port", self.crate, "--select", "*/curios/entities/*", "--select", "curios/tags/item/*"]
        self.invoke(old, *args, "--write", "--init")
        scenario = self.root / "wear.txt"
        self.assertEqual(len(self.invoke(old, *args, "--wear", scenario)["accessories"]), 2)
        self.assertIn("clear crafter demo:large_bag 0", scenario.read_text())
        self.assertEqual(self.invoke(old, *args, "--against", old, "--check")["data"], [])
        self.invoke(old, *args, "--select", "typo/*", "--against", old, "--check", status=2)
        files[slot]["entities"] = ["minecraft:zombie"]
        files[tag]["values"] = ["demo:other"]
        self.invoke(self.jar(files), *args, "--against", old, "--write", status=1)
        path = self.crate / "resources/data/curios/tags/item/back.json"
        self.assertEqual(json.loads(path.read_bytes())["values"], ["demo:bag", "demo:large_bag"])

    def test_accessory_scenario_rejects_unknown_layouts_and_nonliteral_items(self):
        self.init(self.jar({RECIPE: SHAPED}))
        slot = "data/demo/curios/entities/player.json"
        files = {slot: {"entities": ["minecraft:player"], "slots": ["back", "head"]},
                 "data/curios/tags/item/back.json": {"values": ["demo:bag\nstop"]}}
        scenario = self.root / "wear.txt"
        for slots in (["back", "head"], ["back"]):
            files[slot]["slots"] = slots
            self.invoke(self.jar(files), "--port", self.crate, "--select", "*", "--wear", scenario, status=2)
            self.assertFalse(scenario.exists())

    def test_wear_uses_preset_order_additive_capacity_and_matched_companions(self):
        other = self.jar({
            "data/demo/curios/entities/player.json": {"entities": ["player"], "slots": ["back"]},
            "data/curios/tags/item/back.json": {"values": ["demo:bag"]},
        }, "bags.jar")
        self.invoke(other, "--port", self.crate, "--select", "*", "--init", "--write")
        files = {
            "data/second/curios/entities/player.json": {"entities": ["player"], "slots": ["charm", "head"]},
            "data/curios/tags/item/head.json": {"values": ["second:hat"]},
            "data/curios/tags/item/charm.json": {"values": ["second:a", "second:b", "second:c"]},
            "data/second/curios/slots/charm.json": {"operation": "ADD", "size": 1},
        }
        jar = self.jar(files)
        port = self.root / "second"
        scenario = self.root / "joint.txt"
        args = ["--port", port, "--select", "*", "--wear", scenario, "--wear-with", self.crate, other]
        self.invoke(jar, "--port", port, "--select", "*", "--init", "--write")
        report = self.invoke(jar, *args)
        self.assertEqual([(c["item"], c["index"]) for c in report["accessories"]],
                         [("second:hat", 0), ("demo:bag", 1), ("second:a", 2), ("second:b", 3), ("second:c", 2)])
        script = scenario.read_text()
        self.assertLess(script.index("stop\nstart"), script.index("bot inventory-click 3 shift-left"))
        self.assertEqual([int(line.split()[3][:-1]) for line in script.splitlines()
                          if line.endswith("attribute crafter minecraft:luck get")],
                         [0, 1, 2, 3, 4, 4, 3, 2, 1, 0, 1, 0])
        scenario.unlink()
        (self.crate / "resources/data/curios/tags/item/back.json").write_text('{"values": []}')
        self.assertIn("review demo", self.invoke(jar, *args, status=2))
        self.assertFalse(scenario.exists())

    def test_wear_keeps_the_cosmetic_copy_in_its_own_layer_across_restart(self):
        jar = self.jar({
            "data/demo/curios/entities/player.json": {"entities": ["player"], "slots": ["back", "charm"]},
            "data/curios/tags/item/back.json": {"values": ["demo:bag"]},
            "data/curios/tags/item/charm.json": {"values": ["demo:amulet"]},
            "data/demo/curios/slots/back.json": {"add_cosmetic": True},
            "data/demo/curios/slots/charm.json": {"operation": "ADD", "size": 7},
        })
        scenario = self.root / "wear.txt"
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write")
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--wear", scenario)
        self.assertEqual([(c["index"], c.get("cosmetic", False)) for c in report["accessories"]],
                         [(0, False), (0, True), (1, False)])
        before, after = scenario.read_text().split("stop\nstart")
        self.assertIn("menu 54", before)
        self.assertIn('demo:bag[minecraft:custom_data={cosmetic:1b,"curios:attribute_modifiers":', before)
        self.assertNotIn("demo:amulet[minecraft:custom_data={cosmetic:", before)
        self.assertEqual(before.count('slot:"back"'), 2)
        self.assertEqual(before.count("is 2$ && attribute"), 2)
        self.assertNotIn("is 3$ && attribute", before)
        self.assertEqual(after.count("is 0$ && attribute"), 2)
        self.assertIn("bot inventory-click 17 left", before)
        self.assertIn("bot inventory-click 17 left", after)
        self.assertIn('Inventory[{id:"demo:bag",components:{"minecraft:custom_data":{cosmetic:1b}}}]', after)

    def test_wear_refuses_ambiguous_tags_and_unsafe_slot_operations(self):
        self.init(self.jar({RECIPE: SHAPED}))
        files = {
            "data/demo/curios/entities/player.json": {"entities": ["player"], "slots": ["charm", "head"]},
            "data/curios/tags/item/head.json": {"values": ["demo:hat"]},
            "data/curios/tags/item/charm.json": {"values": ["demo:hat"]},
        }
        scenario = self.root / "joint.txt"
        args = ["--port", self.crate, "--select", "*", "--wear", scenario]
        self.assertIn("ambiguous", self.invoke(self.jar(files), *args, status=2))
        files["data/curios/tags/item/charm.json"] = {"values": ["demo:amulet"]}
        for definition in ({"operation": "remove", "size": 1}, {"operation": "ADD", "size": True},
                           {"add_cosmetic": "true"}, {"add_cosmetic": True, "size": 8},
                           {"operation": "ADD", "size": 2, "validators": ["demo:any"]}):
            files["data/demo/curios/slots/charm.json"] = definition
            self.invoke(self.jar(files), *args, status=2)
            self.invoke(self.jar(files), "--port", self.crate, "--select", "*", "--write", status=1)
            self.assertFalse(scenario.exists())
            self.assertFalse((self.crate / "resources/data/demo/curios/slots/charm.json").exists())

    def test_comment_only_entity_tag_alias_is_explicit_and_keeps_singular_bytes(self):
        path = "demo/tags/entity_type/dragons.json"
        current, legacy = "data/" + path, "data/" + path.replace("entity_type/", "entity_types/")
        tag = {"replace": False, "values": ["demo:bird", {"id": "#demo:eggs", "required": False}]}
        source = json.dumps(tag, indent=2)
        for reverse in (True, False):
            entries = [(current, source), (legacy, dict(tag, __comment="Legacy documentation"))]
            archive = self.jar(dict(reversed(entries) if reverse else entries))
            release = port_jar.Release(archive)
            self.assertIn(path, release.issues)
            release.resolve_entity_tag_comments(["demo/tags/entity_type/*"])
            self.assertIn(path, release.issues)
            release.resolve_entity_tag_comments([path])
            self.assertNotIn(path, release.issues)
            self.assertEqual(release.data[path][1], source.encode())
            self.assertEqual(release.hashes["data", path], port_jar.decode(source.encode(), path)[1])
        self.init(self.jar({RECIPE: SHAPED}, "seed.jar"))
        args = ["--port", self.crate, "--select", path, "--write"]
        row, = self.invoke(archive, *args, status=1)["data"]
        self.assertIn("conflicting", row["status"])
        self.assertFalse((self.crate / "resources" / current).exists())
        self.invoke(archive, *args, "--resolve-entity-tag-comments")
        self.assertEqual((self.crate / "resources" / current).read_bytes(), source.encode())
        self.invoke(archive, "--port", self.crate, "--select", path, "--resolve-entity-tag-comments", "--check")
        self.invoke(archive, "--select", "demo/tags/entity_type/*", "--resolve-entity-tag-comments", status=2)

    def test_entity_alias_review_does_not_change_cold_raw_or_warm_receipts(self):
        path = "demo/tags/entity_type/dragons.json"
        singular = "data/" + path
        plural = "data/" + path.replace("/entity_type/", "/entity_types/")
        tag = {"values": [{"id": "#demo:eggs", "required": False}]}
        original = json.dumps(tag, indent=2)
        for reverse in (False, True):
            members = [(singular, original), (plural, dict(tag, __comment="old spelling"))]
            archive = self.jar(dict(reversed(members) if reverse else members),
                               f"comment-cache-{int(reverse)}.jar")
            with port_jar.reuse_release_metadata():
                cold = port_jar.Release(archive)
                expected_receipt = cold.hashes["data", path]
                raw_replay = port_jar.Release(archive, inventory_progression=True)
                warm = port_jar.Release(archive)
                for release in (cold, raw_replay, warm):
                    self.assertIn(path, release.issues)
                    release.resolve_entity_tag_comments([path])
                    self.assertNotIn(path, release.issues)
                    self.assertEqual(release.data[path][1], original.encode())
                untouched = port_jar.Release(archive)
                self.assertIn(path, untouched.issues)
                self.assertEqual(untouched.hashes["data", path], expected_receipt)
                self.assertEqual(port_jar.Release.members(archive).hashes["data", path],
                                 expected_receipt)

    def test_changed_archive_cannot_supply_an_entity_alias_for_an_old_receipt(self):
        path = "demo/tags/entity_type/dragons.json"
        current = "data/" + path
        legacy = current.replace("/entity_type/", "/entity_types/")
        original = {"values": ["demo:bird"]}
        replaced = {"values": ["demo:fish"]}
        archive = self.jar({current: original, legacy: dict(original, __comment="first")})
        release = port_jar.Release(archive)
        receipt = release.hashes["data", path]
        self.jar({current: replaced, legacy: dict(replaced, __comment="new")})
        with self.assertRaisesRegex(ValueError, "release changed before entity tag review"):
            release.resolve_entity_tag_comments([path])
        self.assertIn(path, release.issues)
        self.assertEqual(release.hashes["data", path], receipt)

    def test_comment_alias_cannot_mask_changes_or_unsupported_data(self):
        path = "demo/tags/entity_type/prey.json"
        current, legacy = "data/" + path, "data/" + path.replace("entity_type/", "entity_types/")
        tag = {"replace": False, "values": ["demo:bird", "demo:fish"]}
        for change in (dict(values=list(reversed(tag["values"]))), dict(values=["demo:bird"]),
                       dict(values=[{"id": "demo:bird", "required": False}, "demo:fish"]),
                       dict(replace=True), dict(replace=0), dict(__comment={}),
                       dict(extra=1), dict(conditions=[]), dict(values=["invalid id"])):
            with self.subTest(change=change):
                archive = self.jar({current: tag, legacy: dict(tag, __comment="notes") | change})
                release = port_jar.Release(archive)
                release.resolve_entity_tag_comments([path])
                self.assertIn(path, release.issues)
        for registry in ("item", "block"):
            name = path.replace("entity_type", registry)
            self.assertFalse(port_jar.comment_only_entity_alias(name, tag, dict(tag, __comment="x")))
        for invalid in ({"values": [], "replace": True}, {"values": [], "extra": True},
                        {"values": ["bad id"]}, {"values": [], "conditions": []}):
            self.assertFalse(port_jar.comment_only_entity_alias(path, invalid, dict(invalid, __comment="x")))

    def test_extend_tags_preserves_local_members_and_stops_before_destructive_changes(self):
        path = "data/demo/tags/items/components.json"
        other = "data/demo/tags/items/added.json"
        initial = {"__comment": "Keep local additions", "values": ["stick", "demo:manual"]}
        self.invoke(self.jar({path: initial}), "--port", self.crate, "--select", "*", "--write", "--init")
        tag = self.crate / "resources/data/demo/tags/item/components.json"
        args = ["--port", self.crate, "--select", "demo/tags/item/*", "--extend-tags"]
        nested = {"id": "#demo:other", "required": False}
        old = self.jar({path: {"values": ["minecraft:stick", nested]}}, "old.jar")
        self.assertEqual(self.invoke(old, *args, "--write")["data"][0]["additions"], [nested])
        self.assertEqual(json.loads(tag.read_bytes())["values"], ["stick", "demo:manual", nested])
        self.invoke(old, *args, "--check")
        new = self.jar({path: {"__comment": "New release", "values": ["stick", nested, "demo:new"]}})
        self.invoke(new, *args, "--write", "--against", old)
        self.assertEqual(json.loads(tag.read_bytes())["__comment"], "Keep local additions")
        self.assertEqual(json.loads(tag.read_bytes())["values"], ["stick", "demo:manual", nested, "demo:new"])
        original = tag.read_bytes()
        for invalid in ({"values": ["stick"]}, {"values": ["stick", "#demo:other"]},
                        {"replace": True, "values": []}, {"values": ["demo:bad\nstop"]},
                        {"values": [{"id": "demo:x", "required": 0}]}):
            changed = self.jar({path: invalid, other: {"values": ["demo:other"]}})
            self.invoke(changed, *args, "--against", old, "--write", status=1)
            self.assertFalse((tag.parent / "added.json").exists())
            self.assertEqual(tag.read_bytes(), original)
        tag.write_text(json.dumps(initial))
        self.invoke(self.jar({path: {"values": ["stick", nested, "demo:new"]}}),
                    *args, "--against", old, "--write", status=1)
        self.assertEqual(json.loads(tag.read_bytes()), initial)
        self.invoke(self.jar({RECIPE: SHAPED}), "--port", self.crate, "--select", "*", "--extend-tags", status=2)

    def test_conditions_unknown_type_and_invalid_json_block_batch_but_not_selected_subset(self):
        jar = self.jar({
            RECIPE: SHAPED,
            "data/demo/recipe/other.json": dict(SHAPED, type="custom:recipe"),
            "data/demo/recipe/optional.json": dict(SHAPED, **{"neoforge:conditions": []}),
            "data/demo/worldgen/biome/a.json": '{"music":true,"music":false}',
            "assets/demo/texture.png": b"not licensed",
            "A.class": b"untrusted",
        })
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write", status=1)
        self.assertFalse(self.crate.exists())
        self.invoke(jar, "--port", self.crate, "--select", RECIPE[5:], "--init", "--write")
        self.assertEqual([p.relative_to(self.crate).as_posix()
                          for p in (self.crate / "resources").rglob("*") if p.is_file()],
                         ["resources/" + RECIPE])

    def test_alias_conflict_and_archive_bounds(self):
        jar = self.jar({RECIPE: SHAPED, "data/demo/recipes/widget.json": dict(SHAPED, group="x")})
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write", status=1)
        self.assertFalse(self.crate.exists())
        for key in ("data/demo/../x.json", "data/demo/recipe/con.json", "data/demo/recipe/x:foo.json"):
            with self.subTest(key=key):
                self.invoke(self.jar({key: SHAPED}), status=2)
        # On Windows, zipfile translates backslashes at write time.
        raw = Path(self.jar({"data/demo/recipe/a_b.json": SHAPED}))
        raw.write_bytes(raw.read_bytes().replace(b"a_b.json", b"a\\b.json"))
        self.invoke(raw, status=2)
        with patch.object(port_jar, "MAX_MEMBER", 5):
            self.invoke(self.jar({RECIPE: SHAPED}), status=2)

    def test_only_language_files_accept_repeated_keys(self):
        raw = b'{"_c": "a", "nested": {"k": 1, "k": 2}, "_c": "b", "same": "S", "same": "S"}'
        self.assertEqual(port_jar.lang(raw, "en_us.json"),
                         {"_c": port_jar.AMBIGUOUS, "nested": {"k": 2}, "same": "S"})
        with self.assertRaisesRegex(ValueError, "duplicate key"):
            port_jar.decode(raw, RECIPE)

    def test_legacy_recipe_holes_tags_and_output_are_checked_server_side(self):
        shaped = dict(SHAPED, key={"S": {"tag": "demo:rods"}}, result={"item": "demo:widget", "count": 3})
        tag = "data/demo/tags/items/rods.json"
        jar = self.jar({RECIPE: shaped, tag: {"values": ["minecraft:stick"]}})
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write")
        out = self.root / "scenario.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "demo/recipe/*", "--craft", out)
        self.assertEqual(report["crafts"][0]["inputs"], {"1": "minecraft:stick", "3": "minecraft:stick"})
        self.assertIn("bot inventory-click 4 left", out.read_text())
        self.assertIn("Found 3 matching item && clear crafter demo:widget 0", out.read_text())
        self.invoke(jar, "--port", self.crate, "--select", "*", "--craft", out, status=2)

    def test_survival_crafting_checks_input_debit_and_aggregates_returned_containers(self):
        value = {"type": "minecraft:crafting_shapeless",
                 "ingredients": ["minecraft:milk_bucket", "minecraft:milk_bucket", "demo:flour"],
                 "result": {"id": "demo:plate", "count": 4}}
        jar = self.jar({RECIPE: value})
        self.init(jar)
        case = self.root / "debit.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--craft", case, "--craft-debit",
                "--craft-remainder", "minecraft:milk_bucket=minecraft:bucket",
                "--craft-remainder", "demo:flour=none"]
        report = self.invoke(*args)
        row, = report["crafts"]
        self.assertEqual(row["inventory_after"], {"demo:plate": 4, "demo:flour": 0,
                                                  "minecraft:milk_bucket": 0, "minecraft:bucket": 2})
        self.assertEqual(row["crafting_remainders"]["minecraft:milk_bucket"],
                         {"item": "minecraft:bucket", "source": "reviewed"})
        before, after = case.read_text().split("bot inventory-close")
        self.assertNotIn("clear crafter minecraft:bucket 0", before)
        self.assertIn("Found 2 matching item && clear crafter minecraft:bucket 0", after)
        self.assertIn("No items were found.* && clear crafter demo:flour 0", after)
        self.assertIn("No items were found.* && clear crafter minecraft:milk_bucket 0", after)
        self.assertIn("Found 4 matching item && clear crafter demo:plate 0", after)
        self.assertIn("Found 1 matching item && clear crafter minecraft:barrier 0", after)
        self.assertIn("Found 7 matching item && clear crafter * 0", after)

    def test_native_crafting_menus_keep_holes_and_check_player_output(self):
        jar = self.jar({RECIPE: SHAPED})
        self.init(jar)
        for menu, first, second, result in (("sophisticated-storage", 11, 19, 14),
                                            ("sophisticated-backpacks", 1, 9, 13),
                                            ("storagenetwork", 29, 37, 41)):
            out = self.root / f"{menu}.txt"
            args = [jar, "--port", self.crate, "--select", "*", "--craft-at", menu]
            report = self.invoke(*args, "--craft", out)
            self.assertEqual(report["crafts"][0]["menu"], menu)
            script = out.read_text()
            self.assertIn(f"mods target/mods/{menu}.mmc target/mods/demo.mmc", script)
            self.assertNotIn("cmd setblock 4 152 3 minecraft:crafting_table", script)
            if menu == "sophisticated-backpacks":
                self.assertIn("slot 10 minecraft:crafting_table 1\nbot inventory-click 10 left", script)
            self.assertIn(f"bot inventory-click 55 left\nbot inventory-click {first} left", script)
            self.assertIn(f"bot inventory-click 57 left\nbot inventory-click {second} left", script)
            self.assertIn(f"slot {result} demo:widget 3\nbot inventory-click {result} left\n"
                          "bot expect inventory-within 10 cursor demo:widget 3\n"
                          f"bot expect inventory-within 10 slot {result} minecraft:air 0", script)
            self.assertIn("bot inventory-click 63 left\nbot expect inventory-within 10 slot 63 demo:widget 3", script)
            self.assertIn('Slot:18b,id:"demo:widget"', script)
            self.assertIn("Found 3 matching item && clear crafter demo:widget 0", script)
        for options in (("--craft", out, "--polymorph"), ("--stonecut", out),
                        ("--craft", out, "--retry-failed", out)):
            with self.assertRaises(SystemExit) as exc, redirect_stderr(io.StringIO()):
                port_jar.main(list(map(str, [*args, *options])))
            self.assertEqual(exc.exception.code, 2)

    def test_network_pattern_preserves_samples_and_checks_real_crafter_output(self):
        jar = self.jar({RECIPE: SHAPED})
        self.init(jar)
        out = self.root / "feeder.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--craft-at",
                             "storagenetwork-crafter", "--craft", out)
        self.assertEqual(report["crafts"][0]["menu"], "storagenetwork-crafter")
        script = out.read_text()
        self.assertIn("mods target/mods/storagenetwork.mmc target/mods/demo.mmc", script)
        self.assertIn("bot inventory-click 57 left\nbot inventory-click 9 left", script)
        self.assertIn("bot expect cursor minecraft:stick 1\nbot inventory-click 57 left", script)
        self.assertIn("slot 13 demo:widget 3\nbot inventory-click 41 left", script)
        self.assertNotIn("bot inventory-click 13 left", script)
        before, after = script.split("cmd setblock 4 152 5 minecraft:redstone_block")
        self.assertIn("unless data block 4 152 4 Items[{Slot:0b}]", before)
        self.assertIn('if data block 4 152 4 Items[{Slot:3b,id:"minecraft:stick",count:1}]', before)
        self.assertIn('if data entity crafter Inventory[{Slot:12b,id:"minecraft:stick",count:1}]', before)
        self.assertIn('if data block 4 153 4 Items[{Slot:0b,id:"demo:widget",count:3}]', after)
        self.assertIn("storagenetwork_filter.process.pending", after)

    def test_crafting_variants_share_repeated_slots_and_use_nested_loader_tags(self):
        self.init(self.jar({RECIPE: SHAPED}))
        loader = self.jar({
            "data/c/tags/item/rods.json": {"values": ["#c:wood", "demo:brass"]},
            "data/c/tags/item/wood.json": {"values": ["demo:oak", "demo:oak"]},
        }, "loader.jar")
        shaped = dict(SHAPED, type="sophisticatedcore:upgrade_next_tier", pattern=[" S", "SB"],
                      key={"S": {"tag": "c:rods"}, "B": ["demo:x", {"item": "demo:y"}]})
        jar = self.jar({RECIPE: shaped})
        args = [jar, "--port", self.crate, "--select", "*", "--ingredient-tags", loader]
        out = self.root / "craft.txt"
        report = self.invoke(*args, "--craft", out)
        self.assertEqual(report["ingredient_tags_sha256"], port_jar.Release(loader).sha256)
        cases = report["crafts"]
        self.assertEqual([case["inputs"] for case in cases], [
            {"1": "demo:brass", "3": "demo:brass", "4": "demo:x"},
            {"1": "demo:oak", "3": "demo:oak", "4": "demo:x"},
            {"1": "demo:brass", "3": "demo:brass", "4": "demo:y"},
        ])
        self.assertEqual(cases[1]["variation"], {"ingredient": "#c:rods", "choice": "demo:oak"})
        self.assertEqual(cases[1]["scope"], "base inputs and output only")
        self.assertEqual(cases[1]["serializer"], shaped["type"])
        self.assertEqual(out.read_text().count("Found 3 matching item && clear crafter demo:widget 0"), 3)
        override = self.invoke(*args, "--ingredient", "c:rods=demo:oak", "--craft", self.root / "oak.txt")
        self.assertEqual(override["crafts"][0]["inputs"], cases[1]["inputs"])

    def test_crafting_variants_skip_uncertain_recipes_only_on_request_and_avoid_recoloring_itself(self):
        self.init(self.jar({RECIPE: SHAPED}))
        loader = self.jar({
            "data/c/tags/item/colors.json": {"values": ["demo:black", "demo:white"]},
            "data/c/tags/item/uncertain.json": {"values": [{"id": "demo:a", "required": False}]},
            "data/c/tags/item/broken.json": b"{",
        }, "loader.jar")
        color = dict(type="refinedstorage:recoloring", color="black", ingredient="#c:colors", result="demo:black")
        jar = self.jar({
            RECIPE: color,
            "data/demo/recipe/bad.json": dict(SHAPED, key={"S": "#c:broken"}),
            "data/demo/recipe/optional.json": dict(SHAPED, key={"S": "#c:uncertain"}),
            "data/demo/recipe/conditional.json": dict(SHAPED, **{"neoforge:conditions": []}),
            "data/demo/recipe/custom.json": dict(SHAPED, key={"S": ["demo:item", {"type": "demo:predicate"}]}),
            "data/demo/recipe/same.json": dict(color, ingredient="demo:black"),
        })
        out = self.root / "craft.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--ingredient-tags", loader, "--craft", out]
        self.invoke(*args, status=2)
        self.assertFalse(out.exists())
        report = self.invoke(*args, "--partial")
        self.assertEqual([c["inputs"] for c in report["crafts"]], [{"0": "demo:white", "1": "minecraft:black_dye"}])
        self.assertEqual(len(report["skipped"]), 5)
        self.assertIn("loader conditions", [s["reason"] for s in report["skipped"]])

    def test_stonecutting_preserves_legacy_counts_and_groups_shared_inputs(self):
        old = {"type": "minecraft:stonecutting", "ingredient": {"item": "minecraft:granite"},
               "result": "demo:slab", "count": 2}
        new = dict(old, ingredient="minecraft:granite", result={"id": "demo:tile", "count": 2})
        jar = self.jar({RECIPE: old, "data/demo/recipes/tile.json": new})
        target = self.init(jar)
        self.assertEqual(json.loads(target.read_bytes())["result"], {"id": "demo:slab", "count": 2})
        self.assertNotIn("count", json.loads((target.parent / "tile.json").read_bytes()))
        self.invoke(jar, "--port", self.crate, "--check")
        out = self.root / "cuts.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--stonecut", out)
        self.assertEqual(len(report["cuts"]), 2)
        text = out.read_text()
        self.assertEqual(text.count("bot use "), 1)
        self.assertIn("inventory.0 with minecraft:granite 2", text)
        self.assertIn("bot stonecut demo:slab 2", text)
        self.assertIn('{Slot:10b,id:"demo:slab",count:2}', text)
        self.assertIn("slot 0 minecraft:air 0", text)

    def test_stonecutting_batches_fit_the_menu_and_skip_unsafe_outputs(self):
        cut = {"type": "minecraft:stonecutting", "ingredient": "#demo:stone"}
        entries = {f"data/demo/recipe/cut_{i}.json": dict(cut, result=f"demo:tile_{i}")
                   for i in range(28)}
        entries[RECIPE] = dict(cut, result="demo:tile\ncmd stop")
        entries["data/demo/recipe/complex.json"] = dict(cut, result={"id": "demo:tile", "components": {}})
        entries["data/demo/recipe/counts.json"] = dict(cut, result={"id": "demo:tile", "count": 1}, count=2)
        entries["data/demo/recipe/ids.json"] = dict(cut, result={"id": "demo:tile", "item": "demo:other"})
        entries["data/demo/recipe/boolean.json"] = dict(cut, result={"id": "demo:tile", "count": 1}, count=True)
        self.init(self.jar({RECIPE: SHAPED}))
        out = self.root / "cuts.txt"
        args = [self.jar(entries), "--port", self.crate, "--select", "*", "--stonecut", out,
                "--ingredient", "demo:stone=minecraft:stone"]
        self.invoke(*args, status=2)
        self.assertFalse(out.exists())
        report = self.invoke(*args, "--partial")
        self.assertEqual(len(report["skipped"]), 5)
        text = out.read_text()
        self.assertEqual(text.count("bot use "), 2)
        self.assertEqual(text.count("bot stonecut "), 28)
        self.assertNotIn("cmd stop", text)
        self.assertNotIn("Slot:36b", text)
        report = self.invoke(args[0], "--port", self.crate, "--select", "*/cut_*.json",
                             "--select", "*/counts.json", "--select", "*/ids.json", "--write", status=1)
        self.assertIn("ambiguous stonecutting counts", [row["status"] for row in report["data"]])
        self.assertFalse((self.crate / "resources/data/demo/recipe/cut_0.json").exists())

    def test_stonecutting_alias_is_audited_and_applies_only_to_scenario_inputs(self):
        cut = {"type": "minecraft:stonecutting", "ingredient": "demo:old", "result": "demo:old"}
        jar = self.jar({RECIPE: cut})
        path = self.init(jar)
        out = self.root / "alias.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--stonecut", out, "--item-alias"]
        self.invoke(*args, "demo:unused=demo:new", status=2)
        self.invoke(*args, "demo:old=demo:new\ncmd stop", status=2)
        [case] = self.invoke(*args, "demo:old=demo:new")["cuts"]
        self.assertEqual(case["original_input"], "demo:old")
        self.assertEqual(case["input"], "demo:new")
        self.assertEqual(case["output"], "demo:old")
        self.assertEqual(json.loads(path.read_bytes())["ingredient"], "demo:old")

    def test_cooking_checks_the_last_unfinished_tick_and_exact_recipe_or_drop(self):
        meal = {"type": "minecraft:smelting", "ingredient": {"item": "demo:raw"}, "result": "demo:meal"}
        jar = self.jar({RECIPE: meal,
                        "data/demo/recipes/batch/blast.json": dict(meal, type="minecraft:blasting"),
                        "data/demo/recipe/smoke.json": dict(meal, type="minecraft:smoking"),
                        "data/demo/recipe/fire.json": dict(meal, type="minecraft:campfire_cooking",
                                                           result={"id": "demo:meal", "count": 2}, cookingtime=12)})
        target = self.init(jar)
        self.assertEqual(json.loads(target.read_bytes())["result"], {"id": "demo:meal"})
        out = self.root / "kitchen.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--cook", out)
        self.assertEqual({row["station"]: row["ticks"] for row in report["cooks"]},
                         {"furnace": 200, "blast_furnace": 100, "smoker": 100, "campfire": 12})
        text = out.read_text()
        self.assertEqual(text.count("cmd tick sprint 99t"), 1)
        self.assertIn('RecipesUsed:{"demo:batch/blast":1}', text)
        self.assertIn('cooking_time_spent:199s,cooking_total_time:200s', text)
        self.assertIn('CookingTimes:[I;11,0,0,0],CookingTotalTimes:[I;12,0,0,0]', text)
        self.assertIn('nbt={Item:{id:"demo:meal",count:2}}', text)

    def test_cooking_batches_are_isolated_and_invalid_timers_block_writes(self):
        meal = {"type": "minecraft:smoking", "ingredient": "demo:raw", "result": "demo:meal", "cookingtime": 1}
        entries = {f"data/demo/recipe/food_{i}.json": meal for i in range(26)}
        for i, ticks in enumerate([True, 0, 1.5, 32768]):
            entries[f"data/demo/recipe/bad_{i}.json"] = dict(meal, cookingtime=ticks)
        jar = self.jar(entries)
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write", status=1)
        self.assertFalse(self.crate.exists())
        self.invoke(jar, "--port", self.crate, "--select", "*/food_*", "--init", "--write")
        out = self.root / "instant.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--cook", out, "--partial")
        self.assertEqual(len(report["skipped"]), 4)
        text = out.read_text()
        self.assertNotIn("sprint 0t", text)
        self.assertEqual(text.count("cmd tick sprint 1t"), 2)
        self.assertEqual(text.count("cmd setblock "), 26)
        self.assertEqual(text.count("cmd kill @e[type=minecraft:item,"), 2)

    def test_polymorph_targets_recipe_path_in_the_active_menu_not_the_output_item(self):
        jar = self.jar({"data/demo/recipes/parts/a.b.json": SHAPED})
        self.init(jar)
        out = self.root / "conflict.txt"
        self.invoke(jar, "--port", self.crate, "--select", "*", "--craft", out,
                    "--mod", "polymorph", "--polymorph")
        text = out.read_text()
        self.assertEqual(text.count("target/mods/polymorph.mmc"), 1)
        self.assertIn(r"\(demo:parts/a\.b\)$", text)
        transfer = text.index('bot menu-cmd polymorph transfer {menu} "demo:parts/a.b"')
        self.assertLess(text.index("bot inventory-click 4 left"), transfer)
        self.assertLess(transfer, text.index("bot inventory-click 0 left"))
        self.assertIn('Slot:18b,id:"demo:widget"', text)

    def test_polymorph_selects_each_cooking_station_before_the_first_tick(self):
        recipe = dict(ingredient="minecraft:clay_ball", result="minecraft:brick", cookingtime=10)
        jar = self.jar({f"data/demo/recipe/batch/{kind}.json": dict(recipe, type=f"minecraft:{kind}")
                        for kind in ("smelting", "smoking", "blasting", "campfire_cooking")})
        self.init(jar)
        out = self.root / "selected.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--cook", out, "--polymorph", "--partial")
        self.assertEqual([row["reason"] for row in report["skipped"]], ["campfires have no Polymorph menu"])
        text = out.read_text()
        self.assertEqual(text.count("bot use 4 152 3 north"), 3)
        self.assertEqual(text.count("cmd tick sprint 9t"), 3)
        for kind in ("smelting", "smoking", "blasting"):
            key = f"demo:batch/{kind}"
            transfer = text.index(f'bot menu-cmd polymorph transfer {{menu}} "{key}"')
            saved = text.index(f'"moddedmc:cooking_recipe":"{key}"')
            self.assertLess(transfer, saved)
            self.assertLess(saved, text.index("cmd tick sprint 9t", transfer))
            self.assertIn(f'RecipesUsed:{{"{key}":1}}', text)

    def test_polymorph_selects_smithing_after_all_inputs_and_before_consumption(self):
        jar = self.jar({RECIPE: dict(type="minecraft:smithing_transform", template="minecraft:paper",
                                     base="minecraft:copper_ingot", addition="minecraft:clay_ball",
                                     result={"id": "demo:widget"})})
        self.init(jar)
        out = self.root / "selected.txt"
        self.invoke(jar, "--port", self.crate, "--select", "*", "--smith", out, "--polymorph")
        text = out.read_text()
        transfer = text.index('bot menu-cmd polymorph transfer {menu} "demo:widget"')
        self.assertLess(text.index("bot inventory-click 2 left"), transfer)
        self.assertLess(transfer, text.index("bot inventory-click 3 left"))
        self.assertIn('Slot:18b,id:"demo:widget",count:1', text)

    def test_retry_identifies_the_failing_grid_even_for_identical_outputs(self):
        jar = self.jar({RECIPE: SHAPED, "data/demo/recipe/alternative.json":
                        dict(SHAPED, key={"S": "minecraft:bone"})})
        self.init(jar)
        initial = self.root / "initial.txt"
        common = [jar, "--port", self.crate, "--select", "*"]
        self.invoke(*common, "--craft", initial)
        log = self.root / "run.out"
        lines = []
        for step in initial.read_text().splitlines():
            if not step or step.startswith("#"):
                continue
            lines.append("> " + step)
            if "inventory.1 with minecraft:stick" in step:
                lines.append("  FAIL: result mismatch")
            if step.startswith("await 10 "):
                lines.append("  ok: [bot] did: inventory-close")
        lines.append("1 check(s) failed; log: run/scenario.log")
        out = self.root / "retry.txt"
        retry = [*common, "--craft", out, "--retry-failed", log, "--polymorph"]
        transcript = "\n".join(lines)
        for invalid in (transcript.split("> stop")[0], transcript.replace("minecraft:bone", "minecraft:dirt"),
                        transcript.replace("  ok: [bot]", "  FAIL: [bot]")):
            log.write_text(invalid, encoding="utf-8")
            self.invoke(*retry, status=2)
            self.assertFalse(out.exists())
        log.write_bytes(transcript.replace("\n", "\r\n").encode("utf-16"))
        report = self.invoke(*retry)
        self.assertEqual(report["previous_matches"], ["demo/recipe/alternative.json"])
        self.assertEqual([c["path"] for c in report["crafts"]], ["demo/recipe/widget.json"])
        self.assertNotIn("minecraft:bone", out.read_text())

    def test_item_renames_apply_to_ingredients_without_altering_tags_or_conditions(self):
        source = dict(SHAPED, key={"S": {"item": "minecraft:chain"}}, group="minecraft:chain")
        jar = self.jar({RECIPE: source})
        path = self.init(jar)
        converted = json.loads(path.read_bytes())
        self.assertEqual(converted["key"]["S"]["item"], "minecraft:iron_chain")
        self.assertEqual(converted["group"], "minecraft:chain")
        self.invoke(jar, "--port", self.crate, "--check")
        converted["key"]["S"] = {"tag": "minecraft:chain"}
        self.assertEqual(port_jar.target_recipe(converted), converted)
        source = dict(SHAPED, result={"id": "minecraft:chain", "components": {"label": "minecraft:chain"}})
        self.assertEqual(port_jar.target_recipe(source)["result"],
                         {"id": "minecraft:iron_chain", "components": {"label": "minecraft:chain"}})
        self.assertEqual(port_jar.target_recipe(dict(source, type="demo:custom")), dict(source, type="demo:custom"))

    def test_vanilla_shorthand_and_registry_renames_are_scoped_to_named_fields(self):
        source = dict(SHAPED, type="crafting_shaped", key={"S": ["#logs", {"tag": "chain"}, "grass"]},
                      result={"id": "chain"}, group="chain")
        members = {"values": ["chain", "#minecraft:grass", {"id": "minecraft:grass", "required": False}]}
        jar = self.jar({RECIPE: source, "data/demo/tags/blocks/gear.json": members,
                        "data/demo/tags/items/gear.json": members, "data/demo/tags/fluids/gear.json": members})
        data = port_jar.Release(jar).data
        converted = data["demo/recipe/widget.json"][0]
        self.assertEqual(converted["type"], "minecraft:crafting_shaped")
        self.assertEqual(converted["key"]["S"], ["#minecraft:logs", {"tag": "minecraft:chain"}, "minecraft:short_grass"])
        self.assertEqual(converted["result"], {"id": "minecraft:iron_chain"})
        self.assertEqual(converted["group"], "chain")
        for kind in ("item", "block"):
            self.assertEqual(data[f"demo/tags/{kind}/gear.json"][0]["values"],
                             ["minecraft:iron_chain", "#minecraft:grass", {"id": "minecraft:short_grass", "required": False}])
        self.assertEqual(data["demo/tags/fluid/gear.json"][0], members)

    def test_conditioned_craft_uses_only_the_hosts_retained_recipes(self):
        jar = self.jar({RECIPE: SHAPED})
        self.init(jar)
        conditional = dict(SHAPED, **{"neoforge:conditions": [{"type": "custom:enabled"}]})
        jar = self.jar({RECIPE: conditional, "data/demo/recipe/other.json": conditional})
        filtered = self.root / "filtered"
        file = filtered / RECIPE
        file.parent.mkdir(parents=True)
        file.write_text(json.dumps(conditional))
        args = [jar, "--port", self.crate, "--select", "*", "--craft", self.root / "demo.txt"]
        self.invoke(*args, status=2)
        self.invoke(*args, "--filtered-pack", filtered, status=2)
        (filtered / ".filtered-v1").touch()
        report = self.invoke(*args, "--filtered-pack", filtered, "--partial")
        self.assertEqual([row["path"] for row in report["crafts"]], [RECIPE[5:]])
        self.assertEqual([row["path"] for row in report["skipped"]], ["demo/recipe/other.json"])

    def test_basin_translation_keeps_exact_fluids_and_generated_machine_results(self):
        amount = {"railways:amount": 10125, "railways:amount:unit": 81000}
        paint = {"fluid": "railways:paint", "nbt": {"Color": "royal_blue"}, **amount}
        dye = {"type": "create:mixing", "ingredients": [{"tag": "demo:panels"}, paint],
               "results": [{"item": "demo:blue"}]}
        press = {"type": "create:compacting", "ingredients": ["demo:blue", "demo:blue"],
                 "results": [{"item": {"id": "demo:panel"}}, dict(paint, nbt='{Color:"royal_blue"}')]}
        jar = self.jar({RECIPE: dye, "data/demo/recipes/press.json": press,
                        "data/demo/tags/items/panels.json": {"values": [{"id": "#c:other", "required": False},
                                                                       "demo:panel"]}})
        args = [jar, "--port", self.crate, "--select", "*", "--recipe-type", "create:mixing",
                "--recipe-type", "create:compacting"]
        self.invoke(*args, "--write", "--init")
        saved = json.loads((self.crate / "resources" / RECIPE).read_text())
        self.assertEqual(saved["ingredients"][1], {"type": "fluid_stack", "fluid": "railways:paint",
                                                   "components": {"Color": "royal_blue"}, "amount": 125})
        self.assertEqual(saved["results"], [{"id": "demo:blue"}])
        self.invoke(*args, "--check")
        script = self.root / "basin.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "demo/recipe/*", "--basin", script)
        first, second = report["basins"]
        self.assertEqual(first["items"], {"demo:blue": 2})
        self.assertEqual(first["liquids"], second["fluids"])
        self.assertEqual(second["items"], {"demo:panel": 1})
        text = script.read_text()
        self.assertIn("create:mechanical_press", text)
        self.assertIn("create:mechanical_mixer", text)
        self.assertIn("unless data block", text)
        self.assertNotIn("Output", "".join(line for line in text.splitlines() if "data merge" in line))

    def test_split_fluids_require_reviewed_units_and_refuse_rounding(self):
        recipe = {"type": "create:mixing", "ingredients": ["demo:panel"],
                  "fluid_ingredients": [{"type": "fluid_stack", "amount": 4050, "fluid": "minecraft:lava"}],
                  "results": [{"id": "demo:hot"}]}
        args = ["--port", self.crate, "--select", "*", "--recipe-type", "create:mixing", "--write", "--init"]
        jar = self.jar({RECIPE: recipe})
        self.invoke(jar, *args, status=1)
        self.assertFalse(self.crate.exists())
        self.invoke(jar, *args, "--basin-bucket", "81000")
        saved = json.loads((self.crate / "resources" / RECIPE).read_text())
        self.assertEqual(saved["ingredients"][1]["amount"], 50)
        recipe["fluid_ingredients"][0]["amount"] = 4051
        bad = self.jar({RECIPE: recipe}, "fraction.jar")
        result = self.invoke(bad, "--port", self.crate, "--against", jar, "--recipe-type", "create:mixing",
                             "--basin-bucket", "81000", "--select", "*", "--write", status=1)
        self.assertIn("exact", result["data"][0]["status"])
        self.assertEqual(json.loads((self.crate / "resources" / RECIPE).read_text()), saved)

    def test_reused_basin_positions_do_not_collect_drops_from_previous_batch(self):
        recipe = {"type": "create:mixing", "ingredients": ["demo:panel"], "results": [{"id": "demo:blue"}]}
        self.init(self.jar({RECIPE: SHAPED}))
        jar = self.jar({f"data/demo/recipe/{n}.json": recipe for n in range(26)})
        path = self.root / "basins.txt"
        self.invoke(jar, "--port", self.crate, "--select", "*", "--basin", path)
        cleared_drops = False
        basins = 0
        for line in path.read_text().splitlines():
            if line.startswith("cmd fill ") and line.endswith(" minecraft:air"):
                cleared_drops = False
            elif line.startswith("cmd kill @e[type=minecraft:item,"):
                cleared_drops = True
            elif line.endswith(" create:basin"):
                basins += 1
                self.assertTrue(cleared_drops)
        self.assertEqual(basins, 26)

    def test_basin_partial_reports_ambiguity_and_requires_consumption_on_missed_rolls(self):
        jar = self.jar({RECIPE: SHAPED})
        self.init(jar)
        base = {"type": "create:mixing", "ingredients": [{"type": "neoforge:tag", "tag": "c:milk", "amount": 250}],
                "results": [{"id": "demo:sweet"}]}
        variants = {"ok": base, "conditional": dict(base, conditions=[]),
                    "random": dict(base, results=[{"id": "demo:a", "chance": 0.4}]),
                    "mixed": dict(base, results=[{"id": "demo:a", "chance": 0.4}, {"id": "demo:b"}]),
                    "ambiguous": dict(base, results=[{"id": "demo:a", "item": "demo:b"}]),
                    "extra": dict(base, ingredients=[{"fluid": "railways:paint", "amount": 125,
                                                      "nbt": {"Color": "blue", "extra": True}}])}
        jar = self.jar({f"data/demo/recipe/{name}.json": data for name, data in variants.items()})
        path = self.root / "basin.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--basin", path, "--fluid", "c:milk=minecraft:milk"]
        self.invoke(*args, status=2)
        self.assertFalse(path.exists())
        report = self.invoke(*args, "--partial")
        self.assertEqual(len(report["skipped"]), 3)
        mixed, fixed, random_case = report["basins"]
        self.assertEqual(fixed["fluids"], [{"id": "minecraft:milk", "amount": 250}])
        script = path.read_text()
        self.assertEqual(script.count("cmd execute unless data block"), random_case["rolls"])
        self.assertEqual(script.count('{"OutputItems":{"Items":[{"id":"demo:b","count":1}]}} unless'),
                         mixed["rolls"])
        self.assertIn("if score #hit0_0 port_basin matches 1..", script)
        self.assertIn("if score #hit2_0 port_basin matches 1..", script)

    def test_fabric_transfer_units_and_conditional_bottling_on_real_recipe_paths(self):
        fill = {"type": "create:filling", "ingredients": [{"item": "minecraft:glass_bottle"},
                {"fluid": "demo:juice", "nbt": {}, "amount": 810}], "results": [{"item": "demo:bottle"}]}
        drain = {"type": "create:emptying", "ingredients": [{"item": "demo:bottle"}],
                 "results": [{"fluid": "demo:juice", "amount": 810}, {"item": "minecraft:glass_bottle"}]}
        basin = dict(fill, type="create:mixing")
        mod = {"fabric.mod.json": {"id": "demo"}}
        jar = self.jar({**mod, RECIPE: fill, "data/demo/recipe/drain.json": drain,
                        "data/demo/recipe/mix.json": basin})
        args = ["--port", self.crate, "--select", "*", "--write", "--init", "--recipe-type", "create:filling",
                "--recipe-type", "create:emptying", "--recipe-type", "create:mixing"]
        rows = self.invoke(jar, *args, status=1)["data"]
        self.assertTrue(all("--basin-bucket" in row["status"] for row in rows))
        self.assertFalse(self.crate.exists())
        self.invoke(jar, *args, "--basin-bucket", "81000")
        root = self.crate / "resources/data/demo/recipe"
        for name in ("widget", "mix"):
            fluid = json.loads((root / f"{name}.json").read_bytes())["ingredients"][1]
            self.assertEqual(fluid, {"type": "fluid_stack", "fluid": "demo:juice", "amount": 10})
        self.assertEqual(json.loads((root / "drain.json").read_bytes())["results"][0],
                         {"id": "demo:juice", "amount": 10})
        gated = dict(fill, **{"fabric:load_conditions": [{"condition": "fabric:all_mods_loaded",
                                                          "values": ["base"]}]})
        jar = self.jar({**mod, RECIPE: gated, "data/demo/recipe/drain.json": drain})
        path = self.root / "bottling.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--loaded-mods", "base",
                             "--basin-bucket", "81000", "--bottling", path)
        self.assertEqual([(c["input"], c["output"], c["amount"]) for c in report["transfers"]],
                         [("demo:bottle", "minecraft:glass_bottle", 10),
                          ("minecraft:glass_bottle", "demo:bottle", 10)])
        text = path.read_text()
        self.assertIn("Tank\\(demo:juice 10/1500 mB", text)
        self.assertIn('id:"demo:juice",amount:9', text)
        self.assertIn("unless data block 4 154 4 Tanks[0].TankContent.Fluid", text)
        self.assertNotIn("data merge block 4 152 4", text)

    def test_bottling_requires_exact_single_transfers_and_supports_tag_examples(self):
        self.init(self.jar({RECIPE: SHAPED}))
        stack = {"type": "neoforge:tag", "amount": 250, "tag": "c:syrup"}
        fill = {"type": "create:filling", "ingredients": ["demo:apple", stack], "results": [{"id": "demo:pie"}]}
        drain = {"type": "create:emptying", "ingredients": ["demo:bottle"],
                 "results": [{"id": "demo:cup"}, {"id": "demo:juice", "amount": 10}]}
        bad = [dict(fill, ingredients=["demo:apple", dict(stack, amount=1001)]),
               dict(fill, ingredients=["demo:apple", dict(stack, components={"color": 1})]),
               dict(fill, results=[{"id": "demo:pie", "chance": 0.5}]),
               dict(fill, results=[{"id": "demo:pie", "count": 2}]),
               dict(drain, results=[{"id": "demo:cup"}] * 2),
               dict(drain, results=[{"id": "demo:cup"}, {"id": "demo:juice", "amount": 1501}]),
               dict(drain, ingredients=["demo:cup"]), dict(drain, future=True)]
        jar = self.jar({f"data/demo/recipe/{i}.json": row for i, row in enumerate([fill, *bad])})
        out = self.root / "spouts.txt"
        args = ["--port", self.crate, "--select", "*", "--bottling", out]
        self.invoke(jar, *args, status=2)
        self.assertFalse(out.exists())
        report = self.invoke(jar, *args, "--fluid", "c:syrup=demo:syrup", "--partial")
        self.assertEqual(len(report["skipped"]), len(bad))
        self.assertEqual(report["transfers"][0]["fluid"], "demo:syrup")

    def test_default_crushing_duration_does_not_enable_a_stalled_millstone(self):
        self.init(self.jar({RECIPE: SHAPED}))
        recipe = {"type": "create:crushing", "ingredients": [{"item": "demo:ore"}],
                  "results": [{"item": "demo:dust"}]}
        cases = [recipe, dict(recipe, processingTime=0), dict(recipe, processing_time=-1),
                 dict(recipe, processingTime=None), dict(recipe, type="create:milling")]
        jar = self.jar({f"data/demo/recipe/{n}.json": row for n, row in enumerate(cases)})
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--partial",
                             "--grind", self.root / "crushing.txt")
        self.assertEqual([case["ticks"] for case in report["grinds"]], [0, 0])
        self.assertEqual(len(report["skipped"]), 3)

    def test_grinding_splits_random_rolls_and_checks_bonus_above_the_base_count(self):
        self.init(self.jar({RECIPE: SHAPED}))
        recipe = {"type": "create:crushing", "ingredient": "demo:rock", "processingTime": 350,
                  "results": [{"item": "demo:stone", "count": 2}, {"id": "demo:stone", "chance": 0.75},
                              {"item": {"id": "demo:rare"}, "chance": 0.05}]}
        jar = self.jar({RECIPE: recipe})
        out = self.root / "grind.txt"
        report = self.invoke(jar, "--port", self.crate, "--select", "*", "--grind", out)
        case, = report["grinds"]
        self.assertEqual(case["products"][0], {"id": "demo:stone", "min": 2, "max": 3})
        self.assertLessEqual(max(case["stacks"]) * 3, 64)
        self.assertLess(0.95 ** sum(case["stacks"]), 1e-10)
        script = out.read_text()
        self.assertEqual(script.count("cmd kill @e[type=minecraft:item,"), 2)
        self.assertIn('unless data block 2 153 4 Inventory.Items[{id:"demo:stone",count:42}]', script)
        self.assertIn("if score #hit0_1 port_hits matches 1..", script)
        with patch("port_processing.stack_limits", return_value={"demo:rock": 1}):
            recipe["results"].pop()
            jar = self.jar({RECIPE: recipe})
            report = self.invoke(jar, "--port", self.crate, "--select", "*", "--grind", self.root / "single.txt")
            self.assertEqual(set(report["grinds"][0]["stacks"]), {1})

    def test_grinding_rejects_unrepresentable_inputs_and_reports_unbounded_checks(self):
        self.init(self.jar({RECIPE: SHAPED}))
        valid = {"type": "create:milling", "ingredients": [{"tag": "demo:rocks"}],
                 "processing_time": 250, "results": [{"id": "demo:dust"}]}
        entries = {"ok": valid, "timer": dict(valid, processingTime=240),
                   "two": dict(valid, ingredient="demo:rock"), "zero": dict(valid, processing_time=0),
                   "mixed": dict(valid, results=[{"fluid": "minecraft:water", "amount": 90}]),
                   "duplicate": dict(valid, results=[{"id": "demo:dust", "chance": 0.5}] * 2),
                   "rare": dict(valid, results=[{"id": "demo:dust", "chance": 1e-50}]),
                   "invalid": dict(valid, results=[{"id": "demo:dust", "chance": True}])}
        jar = self.jar({f"data/demo/recipe/{name}.json": value for name, value in entries.items()})
        out = self.root / "grind.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--grind", out, "--ingredient", "demo:rocks=demo:ore"]
        self.invoke(*args, status=2)
        self.assertFalse(out.exists())
        report = self.invoke(*args, "--partial")
        self.assertEqual(len(report["skipped"]), len(entries) - 1)
        self.assertEqual(report["grinds"][0]["input"], "demo:ore")
        self.assertIn('OutputInventory.Items[{id:"demo:dust",count:1}]', out.read_text())

    def test_fan_uses_a_distinct_tag_example_and_checks_both_depot_locations(self):
        self.init(self.jar({RECIPE: SHAPED}))
        tag = self.crate / "resources/data/demo/tags/item/colors.json"
        tag.parent.mkdir(parents=True)
        tag.write_text(json.dumps({"values": ["demo:white", "demo:blue"]}))
        recipe = {"type": "create:splashing", "ingredient": "#demo:colors",
                  "results": [{"id": "demo:white"}, {"id": "demo:pebble", "chance": 0.25}]}
        jar = self.jar({RECIPE: recipe})
        out = self.root / "fan.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--fan", out]
        self.invoke(*args, "--ingredient", "demo:colors=demo:white", status=2)
        self.assertFalse(out.exists())
        report = self.invoke(*args)
        self.assertEqual(report["fans"][0]["input"], "demo:blue")
        script = out.read_text()
        self.assertIn('HeldItem:{Item:{id:"demo:pebble"}}', script)
        self.assertIn('OutputBuffer.Items[{id:"demo:pebble"}]', script)

    def test_conditional_trial_preserves_the_release_and_accounts_for_every_branch(self):
        condition = {"condition": "fabric:all_mods_loaded", "values": ["addon", "other"]}
        opposite = {"condition": "fabric:not", "value": condition}
        def gated(rule):
            return dict(SHAPED, **{"fabric:load_conditions": [rule]})

        jar = self.jar({RECIPE: gated(condition), "data/demo/recipe/fallback.json": gated(opposite)})
        self.assertFalse(enabled(gated(condition), {"addon"}))
        self.assertTrue(enabled(gated(condition), {"addon", "other"}))
        self.assertFalse(enabled(gated(opposite), {"addon", "other"}))
        for loader in ("forge", "neoforge"):
            rule = {"type": loader + ":mod_loaded", "modid": "addon"}
            key = loader + ":conditions"
            self.assertTrue(enabled({key: [rule]}, {"addon"}))
            with self.assertRaisesRegex(ValueError, "unsupported"):
                enabled({key: [rule, {"type": "unknown:custom"}]}, set())
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            enabled(dict(gated(condition), conditions=[]), set())
        output = self.root / "out"
        output.mkdir()
        with patch("port_recipes.new_workspace", return_value=output), redirect_stdout(io.StringIO()):
            port_recipes.main([jar, "--loaded-mods", "minecraft,addon"])
        data = next((output / "crates").iterdir()) / "resources/data/demo/recipe"
        self.assertFalse((data / "widget.json").exists())
        self.assertEqual(json.loads((data / "fallback.json").read_bytes()), SHAPED)
        self.assertEqual(json.loads((output / "summary.json").read_bytes())["inactive"], 1)
        self.assertIn("fabric:load_conditions", port_jar.Release(jar).data["demo/recipe/fallback.json"][0])
        self.invoke(jar, "--port", self.crate, "--select", "*", "--init", "--write", status=1)
        self.assertFalse(self.crate.exists())

    def test_isolated_recipe_trial_reports_dependency_matches_and_checks_packaged_odds(self):
        grinding = {"type": "create:milling", "ingredients": [{"tag": "demo:rocks"}],
                    "processing_time": 100, "results": [{"id": "demo:gem", "chance": 0.3}]}
        source = {"data/demo/recipes/grind.json": grinding, RECIPE: SHAPED, "Demo.class": b"opaque",
                  "data/demo/tags/items/rocks.json": {"values": ["minecraft:stone"]},
                  "data/demo/recipe/conditional.json": dict(SHAPED, conditions=[])}
        jar = self.jar(source)
        dep = self.jar({"mod.json": {"id": "create"}, "data/create/recipe/other.json": grinding}, "create.mmc")
        out = self.root / "trial"
        out.mkdir()
        with patch("port_recipes.new_workspace", return_value=out), redirect_stdout(io.StringIO()):
            port_recipes.main([jar, "--dependency", dep, "--partial"])
        script = (out / "recipes.txt").read_text()
        self.assertEqual(script.splitlines().count("start"), 1)
        self.assertIn("minecraft:crafting_table", script)
        self.assertIn("create:millstone", script)
        report = json.loads((out / "recipes.json").read_bytes())
        self.assertEqual(report["skipped"], [{"path": "demo/recipe/conditional.json", "reason": "loader conditions"}])
        self.assertEqual(report["identical_in_dependencies"],
                         {"demo/recipe/grind.json": ["create/create/recipe/other.json"]})
        self.assertEqual(report["review"][0]["path"], "Demo.class")
        data = next((out / "crates").iterdir()) / "resources/data"
        files = {f.relative_to(data).as_posix(): f.read_bytes() for f in data.rglob("*.json")}
        self.assertEqual(len(files), 3)
        archive = {"data/" + k: raw for k, raw in files.items()}
        port_recipes.compare_package(self.jar(archive, "fresh.mmc"), files)
        archive["data/demo/recipe/grind.json"] = dict(grinding, results=[{"id": "demo:gem", "chance": 0.9}])
        with self.assertRaisesRegex(ValueError, "changed for demo/recipe/grind.json"):
            port_recipes.compare_package(self.jar(archive, "changed.mmc"), files)

    def test_partial_batch_accounts_for_every_omission_and_rejects_command_injection(self):
        jar = self.jar({RECIPE: SHAPED})
        self.init(jar)
        shapeless = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:flint"],
                     "result": {"id": "demo:rock"}}
        jar = self.jar({RECIPE: shapeless, "data/demo/recipe/evil.json":
                        dict(shapeless, ingredients=["minecraft:stick\ncmd stop"])})
        out = self.root / "scenario.txt"
        args = [jar, "--port", self.crate, "--select", "*", "--craft", out]
        self.invoke(*args, status=2)
        self.assertFalse(out.exists())
        report = self.invoke(*args, "--partial")
        self.assertEqual(len(report["skipped"]), 1)
        self.assertNotIn("cmd stop", out.read_text())
        self.assertIn("demo:rock", out.read_text())


if __name__ == "__main__":
    unittest.main()
