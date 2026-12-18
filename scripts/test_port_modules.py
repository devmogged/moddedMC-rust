"""Exercise adoption and release changes in real handwritten fixture ports."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_batch
import port_blocks
import port_item_maps
import port_modules
import port_native
import port_recipes
import port_spawns
from port_jar import Release
from port_test_fixture import JavaFixture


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

    def test_unified_machine_codecs_are_pinned_and_legacy_output_is_stable(self):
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
                self.assertTrue(rendered.startswith(old_rust))
                # Only named release codecs adopt the shared runtime dependency.
                self.assertNotIn(b"moddedmc_processing_results", old_rust)
                self.assertNotIn(b"moddedmc_processing_ingredients", old_rust)
                self.assertEqual(rendered.count(b"moddedmc_processing_ingredients::RecipeInput::compile("), 1)
                self.assertEqual(rendered.count(b"moddedmc_processing_results::item_template("), 1)
                self.assertIn(b"moddedmc_processing_results::predicate_component,", rendered)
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


class PersistedModules(JavaFixture):
    owner = "trial/Machine"
    signature = "(Lnet/minecraft/nbt/CompoundTag;)V"

    def fixture_jar(self, label, key="Height"):
        self.compile_fixture({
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

    def test_inventory_geometry_rejects_wrong_constructor_inputs_and_control(self):
        owner = "testmod/Machine"
        subclass = owner + "$Container"
        handler = "net/neoforged/neoforge/items/ItemStackHandler"
        container = "net/minecraft/world/SimpleContainer"
        fixed_list = "net/minecraft/core/NonNullList"
        stack = "net/minecraft/world/item/ItemStack"
        inner_desc = f"(L{owner};I)V"
        outer = (owner, "<init>", "()V")
        inner = (subclass, "<init>", inner_desc)
        input_ops = [
            ("LOAD", "0"), ("NEW", handler), ("DUP",), ("INT", "9"),
            ("INVOKESPECIAL", handler, "<init>", "(I)V"), ("PUTFIELD", owner, "input", f"L{handler};"),
        ]
        forwarded = [
            ("LOAD", "0"), ("NEW", subclass), ("DUP",), ("LOAD", "0"), ("INT", "3"),
            ("INVOKESPECIAL", subclass, "<init>", inner_desc), ("PUTFIELD", owner, "fuel", f"L{container};"),
        ]
        fill = [
            ("LOAD", "0"), ("INT", "5"), ("GETSTATIC", stack, "f_41583_", f"L{stack};"),
            ("INVOKESTATIC", fixed_list, "m_122780_", f"(ILjava/lang/Object;)L{fixed_list};"),
            ("PUTFIELD", owner, "items", f"L{fixed_list};"),
        ]
        delegate = [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"),
            ("INVOKESPECIAL", container, "<init>", "(I)V"), ("RETURN",),
        ]
        rules = {
            "Input": dict(owner=owner, field="input", kind="item_handler"),
            "Fuel": dict(owner=owner, field="fuel", kind="forwarded_container", delegate=subclass),
            "Items": dict(owner=owner, field="items", kind="fixed_empty_list"),
        }

        def extract(a=input_ops, b=forwarded, c=fill, d=delegate):
            prefix = [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V")]
            return port_blocks.inventory_geometry(
                {owner: {outer: prefix + a + b + c + [("RETURN",)]}, subclass: {inner: d}}, rules)

        self.assertEqual(extract(), {"Input": 9, "Fuel": 3, "Items": 5})
        mutations = [
            dict(a=input_ops * 2),
            dict(a=input_ops[:3] + [("INT", "128")] + input_ops[4:]),
            dict(b=forwarded[:3] + [("LOAD", "1")] + forwarded[4:]),
            dict(c=fill[:2] + [("GETSTATIC", stack, "OTHER", f"L{stack};")] + fill[3:]),
            dict(d=delegate[:2] + [("INT", "3")] + delegate[3:]),
            dict(a=[("GOTO", "4")] + input_ops),
        ]
        for mutation in mutations:
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                extract(**mutation)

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
