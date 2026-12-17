"""Exercise adoption and release changes in real handwritten fixture ports."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_batch
import port_item_maps
import port_modules
import port_native
import port_recipes
import port_spawns
from port_jar import Release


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
