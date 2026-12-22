"""Exercise tag probe generation and decoding with synthetic archives."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_tags


class TagProbeTest(unittest.TestCase):
    def test_cross_port_queries_keep_each_sources_required_flag_and_skip_unsafe_entries(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            entries = []
            for name, member in [("first", "stick"), ("second", {"id": "minecraft:stick", "required": False})]:
                (root / f"{name}.mmc").write_bytes(b"fixture")
                jar = root / f"{name}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr("data/c/tags/items/rods.json",
                                     json.dumps({"__comment": "Recipe inputs", "values": [member]}))
                    archive.writestr("data/c/tags/items/invalid_comment.json",
                                     json.dumps({"__comment": {}, "values": ["demo:other"]}))
                    archive.writestr("data/c/tags/blocks/rods.json", json.dumps({"values": ["#demo:poles"]}))
                    archive.writestr("data/c/tags/items/malformed.json", json.dumps({"values": ["demo:bad\nstop"]}))
                    archive.writestr("data/c/tags/items/unsafe.json", json.dumps({"replace": True, "values": []}))
                entries.append({"port": f"mods/{name}", "jar": str(jar)})
            directory = root / "trial"
            directory.mkdir()
            reports, queries = port_tags.prepare(entries, directory, root, [])
            data = directory / "crates" / port_tags.PROBE / "src/tags.tsv"
            self.assertEqual(data.read_text(), "block\tc:rods\t#demo:poles\nitem\tc:rods\tminecraft:stick\n")
            self.assertEqual(len(reports[0]["review"]), 3)
            self.assertEqual(len(queries), 2)
            port_tags.apply_results("  ok: port_tags 0 TU\n", queries)
            first, second = reports
            self.assertEqual([c["status"] for c in first["checks"]], ["unknown tag", "unknown member"])
            self.assertEqual(second["checks"][1]["status"], "optional absent")
            port_tags.apply_results("  ok: port_tags 0 YN\n", queries)
            self.assertEqual(second["checks"][1]["status"], "missing membership")

    def test_entity_tags_require_explicit_scope_and_report_membership_not_registration(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "demo.mmc").write_bytes(b"fixture")
            jar = root / "demo.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("data/demo/tags/items/food.json", '{"values":["minecraft:cod"]}')
                archive.writestr("data/demo/tags/blocks/ore.json", '{"values":["minecraft:stone"]}')
                archive.writestr("data/demo/tags/entity_types/prey.json",
                                 '{"values":["minecraft:pig","demo:animal","#demo:fish"]}')
                archive.writestr("data/demo/tags/entity_type/unrelated.json", '{"values":["demo:other"]}')
                archive.writestr("data/demo/tags/entity_type/unsafe.json", '{"values":["demo:x\\nstop"]}')

            def stage(label, patterns):
                trial = root / label
                trial.mkdir()
                reports, queries = port_tags.prepare([{"port": "mods/demo", "jar": str(jar)}], trial,
                                                     root, patterns)
                path = trial / "crates" / port_tags.PROBE / "src/tags.tsv"
                return reports[0], queries, path.read_text()

            default = "block\tdemo:ore\tminecraft:stone\nitem\tdemo:food\tminecraft:cod\n"
            for label, patterns in (("default", []), ("all", ["*"]), ("broad", ["*/tags/*"])):
                report, queries, rows = stage(label, patterns)
                self.assertEqual(rows, default)
                self.assertFalse(report["review"])
                port_tags.apply_results("  ok: port_tags 0 YY\n", queries)
                self.assertEqual([c["status"] for c in report["checks"]], ["present", "present"])

            selected = "demo/tags/entity_type/prey.json"
            report, queries, rows = stage("entity", [selected])
            self.assertEqual(rows, "entity_type\tdemo:prey\tminecraft:pig\tdemo:animal\t#demo:fish\n")
            self.assertEqual([c["registry"] for c in report["checks"]], ["entity_type"] * 3)
            port_tags.apply_results("  ok: port_tags 0 YNT\n", queries)
            self.assertEqual([c["status"] for c in report["checks"]],
                             ["entity membership only", "missing membership", "unknown tag"])
            self.assertEqual([c["status"] in port_tags.ACCEPT for c in report["checks"]], [True, False, False])
            port_tags.apply_results("  ok: port_tags 0 YYU\n", queries)
            self.assertEqual(report["checks"][-1]["status"], "unknown nested tag")
            self.assertNotIn("unknown nested tag", port_tags.ACCEPT)
            report, _, rows = stage("mixed", ["*", selected])
            self.assertNotIn("demo:unrelated", rows)
            self.assertIn("demo:prey", rows)
            self.assertIn("demo:food", rows)
            report, _, rows = stage("wildcard", ["*/tags/entity_type/*"])
            self.assertEqual(len(report["review"]), 1)
            self.assertNotIn("stop", rows)

    def test_biome_probes_require_registry_scope_and_distinguish_absent_and_replaced(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "demo.mmc").write_bytes(b"fixture")
            jar = root / "demo.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("data/demo/tags/items/food.json", '{"values":["minecraft:cod"]}')
                archive.writestr("data/demo/tags/worldgen/structure/not_biome.json", '{"values":["a:b"]}')
                archive.writestr("data/demo/tags/worldgen/biome/has/animal.json",
                                 '{"values":["a:b","#c:jungle",{"id":"#ext:warm","required":false}]}')
                archive.writestr("data/demo/tags/worldgen/biome/override.json",
                                 '{"values":["b:c"],"replace":true}')

            def stage(label, patterns):
                directory = root / label
                directory.mkdir()
                reports, queries = port_tags.prepare([{"port": "mods/demo", "jar": str(jar)}],
                                                     directory, root, patterns)
                tsv = directory / "crates" / port_tags.PROBE / "src/tags.tsv"
                return reports[0], queries, tsv.read_text()

            for label, patterns in (("default", []), ("broad", ["*/tags/*"])):
                report, _, tsv = stage(label, patterns)
                self.assertEqual(tsv, "item\tdemo:food\tminecraft:cod\n")
                self.assertFalse(report["review"])
            with self.assertRaisesRegex(ValueError, "no release path matched"):
                stage("unscoped-worldgen", ["*/tags/worldgen/*"])
            report, queries, tsv = stage("biomes", ["*/tags/worldgen/biome/*"])
            self.assertEqual(tsv, "worldgen/biome\tdemo:has/animal\ta:b\t#c:jungle\t#ext:warm\n")
            self.assertEqual(report["review"][0]["reason"], "review tag replacement")
            for code, expected in (("TNU", ["unknown tag", "missing membership", "optional absent"]),
                                   ("YUU", ["biome membership only", "unknown nested tag", "optional absent"]),
                                   ("YYY", ["biome membership only"] * 3)):
                port_tags.apply_results(f"  ok: port_tags 0 {code}\n", queries)
                self.assertEqual([c["status"] for c in report["checks"]], expected)
                self.assertEqual(all(s in port_tags.ACCEPT for s in expected), code == "YYY")

    def test_exact_entity_probe_can_review_comment_alias_without_hiding_real_conflicts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "demo.mmc").write_bytes(b"fixture")
            jar = root / "demo.jar"
            path = "demo/tags/entity_type/friendly.json"
            conflict = "demo/tags/entity_type/conflict.json"
            with zipfile.ZipFile(jar, "w") as archive:
                for name in (path, conflict):
                    archive.writestr("data/" + name, '{"values":["demo:pig"]}')
                    old = {"values": ["demo:pig" if name == path else "demo:fish"], "__comment": "old"}
                    archive.writestr("data/" + name.replace("_type/", "_types/"), json.dumps(old))
                archive.writestr("data/demo/tags/entity_types/wild.json", '{"values":["demo:bird"]}')
            for label, patterns, expected in (("broad", ["*/tags/entity_type/*"], [conflict, path]),
                                               ("exact", ["*/tags/entity_type/*", path, conflict], [conflict])):
                trial = root / label
                trial.mkdir()
                reports, _ = port_tags.prepare([{"port": "mods/demo", "jar": str(jar)}], trial,
                                               root, patterns)
                self.assertEqual([item["path"] for item in reports[0]["review"]], expected)
                self.assertEqual(len(reports[0]["checks"]), 3 - len(expected))

    def test_optional_children_are_checked_for_every_registered_member(self):
        groups = [[{"required": True}, {"required": False}] for _ in range(5)]
        port_tags.apply_results("  ok: port_tags 0 PRENT\n", groups)
        self.assertEqual([group[1]["status"] for group in groups],
                         ["registered subset", "optional absent", "optional absent", "missing membership", "unknown tag"])
        self.assertFalse(any(group[0]["status"] in port_tags.ACCEPT for group in groups))

    def test_probe_requires_complete_numbered_responses(self):
        queries = [[{"required": True}] for _ in range(257)]
        first = "  ok: port_tags 0 " + "Y" * 256 + "\n"
        for bad in ("", first, "  ok: port_tags 1 Z\n", "  ok: port_tags 1 YY\n"):
            with self.assertRaises(ValueError):
                port_tags.apply_results(first + bad, queries)
        port_tags.apply_results(first + "  ok: port_tags 1 R\n", queries)
        self.assertEqual(queries[-1][0]["status"], "unregistered nested member")
