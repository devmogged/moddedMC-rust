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
