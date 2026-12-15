"""Safe updates around human-owned files in a persistent generated port."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_project
import port_suite
import port_sync


class SyncTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.projects = self.root / "projects"
        self.port = self.projects / "crates/generated-demo"

    def generate(self, version, *, against=None, source="demo", names=("a", "b")):
        directory = self.root / version
        directory.mkdir()
        jar = directory / "release.jar"
        with zipfile.ZipFile(jar, "w") as out:
            out.writestr("fabric.mod.json", json.dumps({"id": source}))
            for name in names:
                out.writestr(f"data/demo/recipe/{name}.json", json.dumps({
                    "type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stick"],
                    "result": {"id": "minecraft:paper", "count": int(version)}}))
        entry = dict(port=str(self.port) if against else "mods/demo", jar=str(jar))
        if against:
            entry["against"] = str(self.root / against / "release.jar")
        (_, pair), = port_suite.analyze([entry])
        report, _ = port_project.generate(directory, pair, [])
        return directory, report

    def test_refresh_protects_custom_entrypoints_and_is_idempotent(self):
        old = self.generate("1")
        draft = port_sync.sync(self.projects, *old, write=False)
        self.assertIn("src/lib.rs", draft["changes"])
        self.assertFalse(self.projects.exists())
        port_sync.sync(self.projects, *old, write=True)
        custom = self.port / "src/custom.rs"
        custom.write_bytes(b"pub const LIMIT: u8 = 9;\n")
        entrypoint = self.port / "src/lib.rs"
        entrypoint.write_bytes(b"mod custom;\n" + entrypoint.read_bytes())
        recipe = self.port / "resources/data/demo/recipe/a.json"
        recipe.write_bytes(recipe.read_bytes().replace(b"\n", b"\r\n"))
        new = self.generate("2", against="1")
        result = port_sync.sync(self.projects, *new, write=True)
        self.assertEqual(result["preserved"], ["src/lib.rs"])
        self.assertEqual(json.loads(recipe.read_bytes())["result"]["count"], 2)
        self.assertTrue(entrypoint.read_bytes().startswith(b"mod custom;"))
        self.assertEqual(custom.read_bytes(), b"pub const LIMIT: u8 = 9;\n")
        self.assertFalse(port_sync.sync(self.projects, *new, write=False)["changes"])

    def test_conflict_anywhere_blocks_every_write(self):
        port_sync.sync(self.projects, *self.generate("1"), write=True)
        changed = self.port / "resources/data/demo/recipe/b.json"
        changed.write_bytes(b"{}")
        before = {p: p.read_bytes() for p in self.port.rglob("*") if p.is_file()}
        for pair, message in [(self.generate("2", against="1"), "locally edited"),
                              (self.generate("3"), "recorded release"),
                              (self.generate("4", against="1", source="other"), "identity changed"),
                              (self.generate("5", against="1", names=["a"]), "retired file")]:
            with self.assertRaisesRegex(ValueError, message):
                port_sync.sync(self.projects, *pair, write=True)
        self.assertEqual({p: p.read_bytes() for p in self.port.rglob("*") if p.is_file()}, before)

    def test_generated_inputs_and_saved_registry_shapes_cannot_silently_change(self):
        directory, report = self.generate("1")
        files, lock = port_sync.snapshot(directory, report)
        self.assertIn("tests/release.txt", files)
        with self.assertRaisesRegex(ValueError, "removed item"):
            port_sync.compatible(dict(lock, items=["demo:old"]), lock, None)
        with self.assertRaisesRegex(ValueError, "block states"):
            port_sync.compatible(dict(lock, blocks={"demo:wall": "wall"}),
                                 dict(lock, blocks={"demo:wall": "cube"}), None)
        (directory / "gameplay.txt").write_bytes(b"stop\n")
        with self.assertRaisesRegex(ValueError, "gameplay checks changed"):
            port_sync.sync(self.projects, directory, report, write=True)
        self.assertFalse(self.projects.exists())
        (directory / "crates/generated-demo/src/lib.rs").write_bytes(b"other code")
        with self.assertRaisesRegex(ValueError, "source changed"):
            port_sync.sync(self.projects, directory, report, write=True)

    def test_missing_item_map_behavior_requires_review_even_when_the_item_still_exists(self):
        directory, report = self.generate("1")
        report["item_maps"] = {"compost": {"demo:seed": 0.3}}
        port_sync.sync(self.projects, directory, report, write=True)
        report["item_maps"] = {"item_fuels": {"demo:seed": 150}}
        with self.assertRaisesRegex(ValueError, "retired item map entry compost/demo:seed"):
            port_sync.sync(self.projects, directory, report, write=True)

    def test_dependency_rebuild_can_refresh_but_a_changed_effect_stops_writes(self):
        directory, report = self.generate("1")
        binding = dict(owner="base/Buffs", field="BUFF", id="base:warm", sha256="1" * 64)
        report["effect_providers"] = [binding]
        port_sync.sync(self.projects, directory, report, write=True)
        binding["sha256"] = "2" * 64
        self.assertEqual(port_sync.sync(self.projects, directory, report, write=True)["changes"], [port_sync.LOCK])
        binding["id"] = "base:other"
        with self.assertRaisesRegex(ValueError, "changed effect binding"):
            port_sync.sync(self.projects, directory, report, write=True)
        lock = json.loads((self.port / port_sync.LOCK).read_text())
        self.assertEqual(lock["effect_providers"][0]["id"], "base:warm")

    def test_preexisting_workspace_is_never_claimed(self):
        self.projects.mkdir()
        (self.projects / "Cargo.toml").write_bytes(b"unrelated")
        with self.assertRaisesRegex(ValueError, "empty projects directory"):
            port_sync.sync(self.projects, *self.generate("1"), write=True)
        self.assertEqual((self.projects / "Cargo.toml").read_bytes(), b"unrelated")
