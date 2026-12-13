"""Verify how pack checks associate release jars with trusted native packages."""

import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_probe
import port_tags


class PackProbeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.port = self.root / "combined"
        self.port.mkdir()
        (self.port / "Cargo.toml").write_text('[package]\nname = "native-pair"\n', encoding="utf-8")
        (self.root / "native-pair.mmc").write_bytes(b"pack")
        self.trial = self.root / "trial"
        self.trial.mkdir()

    def reference(self, name, mod=None, fabric=False):
        path = self.root / f"{name}.jar"
        with zipfile.ZipFile(path, "w") as jar:
            if mod and fabric:
                jar.writestr("fabric.mod.json", json.dumps({"id": mod}))
            elif mod:
                jar.writestr("META-INF/neoforge.mods.toml", f'[[mods]]\nmodId = "{mod}"\n')
            jar.writestr(f"data/{name}/tags/items/rods.json", '{"values":["minecraft:stick"]}')
        return dict(port=str(self.port), jar=str(path))

    def test_two_java_mods_share_one_package_and_an_explicit_dependency(self):
        records = [self.reference("one", "mod_one"), self.reference("two", "mod_two", fabric=True)]
        reports, queries = port_tags.prepare(records, self.trial, self.root, [])
        self.assertEqual(len(queries), 2)
        self.assertEqual([r["jar"] for r in reports], [r["jar"] for r in records])
        self.assertNotEqual(reports[0]["sha256"], reports[1]["sha256"])
        self.assertEqual({r["package_sha256"] for r in reports}, {hashlib.sha256(b"pack").hexdigest()})
        (self.root / "library.mmc").write_bytes(b"dep")
        (self.root / "unrelated.mmc").write_bytes(b"ignored")
        digest = port_probe.stage_package("library", self.trial, self.root, port_tags.PROBE)
        self.assertEqual(digest, hashlib.sha256(b"dep").hexdigest())
        self.assertEqual(sorted(p.name for p in (self.trial / "mods").iterdir()), ["library.mmc", "native-pair.mmc"])
        text = port_probe.scenario("tags", reports, len(queries), ["library"])
        self.assertEqual(text.count("loaded native-pair"), 1)
        self.assertIn("loaded library", text)
        for invalid in ("native-pair", "../unrelated", "bad.name", "con", port_tags.PROBE):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_probe.stage_package(invalid, self.trial, self.root, port_tags.PROBE)

    def test_ambiguous_or_duplicate_references_fail_before_boot(self):
        first = self.reference("one", "example")
        clash = self.reference("second", "other")
        clash["port"] = str(self.root / "native-pair")
        for i, (second, reason) in enumerate([
                (first, "duplicate release"), (self.reference("v2", "example", True), "multiple releases"),
                (self.reference("unknown"), "mod metadata"), (clash, "duplicate package")]):
            directory = self.trial / str(i)
            directory.mkdir()
            with self.subTest(second=second), self.assertRaisesRegex(ValueError, reason):
                port_tags.prepare([first, second], directory, self.root, [])
