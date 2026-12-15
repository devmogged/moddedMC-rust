"""Build a mob-only release and a separate recipe add-on in the same generated pack."""

import hashlib
import json
import zipfile

import port_checks
import port_creatures
import port_goals
import port_pack
import port_sync
from port_test_fixture import JavaFixture
from test_port_eggs import SOURCES_WITH_EGGS
from test_port_entities import SOURCES


class CreaturePackTest(JavaFixture):
    def test_standalone_pack_retains_verified_navigator_and_reviews_port_owned_goals(self):
        nav = port_goals.NAVIGATOR
        source = SOURCES["demo/Release"].replace("class Finch extends Mob {", """
            class Shore extends WaterBoundPathNavigation {
                Shore(Mob m, Level l) { super(m, l); }
            }
            class Finch extends Mob {
                protected void registerGoals() {}
                PathNavigation createNavigation(Level l) { return new Shore(this, l); }
        """)
        self.compile_fixture({
            **SOURCES,
            nav + "PathNavigation": "public class PathNavigation {}",
            nav + "WaterBoundPathNavigation": """public class WaterBoundPathNavigation extends PathNavigation {
                public WaterBoundPathNavigation(net.minecraft.world.entity.Mob m, net.minecraft.world.level.Level l) {}
            }""",
            "demo/Release": "import net.minecraft.world.entity.ai.navigation.*;\n" + source,
        })
        jar = self.root / "birds.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo"}')
            for entry in (self.root / "demo").glob("*.class"):
                archive.write(entry, "demo/" + entry.name)
        species = ["demo:songbird", "demo:rare"]
        flags = {"class": "demo/Finch", "carrier": "minecraft:parrot"}
        (self.root / "entity-rules.json").write_text(json.dumps(dict.fromkeys(species, flags)))
        (self.root / "goal-rules.json").write_text(json.dumps(dict.fromkeys(species, dict(flags, goals=[]))))
        navigator = dict(bind="demo/Shore", sha256=hashlib.sha256((self.root / "demo/Shore.class").read_bytes()).hexdigest(),
                         navigator="AmphibiousSwimmer", species=species)
        custom = dict(bind="demo/Extra", sha256="a" * 64, rust="crate::Extra", species=["demo:rare"],
                      descriptor="(Ldemo/Finch;)V", arguments=[], controls=["MOVE"])
        adapters = self.root / "goal-adapters.json"
        adapters.write_text(json.dumps([navigator, custom]))
        entries = [dict(jar=str(jar))]
        releases = port_pack.catalog(entries, None, [self.root])
        directory, reports, *_ = port_pack.generate(self.root, releases, [], {}, creative=True)
        crate = directory / "crates/generated-demo"
        self.assertEqual(json.loads((crate / adapters.name).read_bytes()), [dict(navigator, species=["demo:songbird"])])
        rust = (crate / "src/release_goals.rs").read_text()
        self.assertIn("MobNavigator::AmphibiousSwimmer", rust)
        self.assertNotIn("demo:rare", rust)
        self.assertIn(dict(kind="goal", path="demo:rare", reason="requires handwritten goal code"),
                      reports["generated-demo"]["review"])
        adapters.write_text(json.dumps([dict(navigator, sha256="b" * 64), custom]))
        with self.assertRaisesRegex(ValueError, "navigator"):
            port_pack.catalog(entries, None, [self.root])

    def test_separate_egg_policy_preserves_rarity_and_summons_the_other_species(self):
        self.compile_fixture(SOURCES_WITH_EGGS)
        jar = self.root / "birds.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo"}')
            for entry in (self.root / "demo").glob("*.class"):
                archive.write(entry, "demo/" + entry.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"item.demo.bird_egg":"Finch Egg"}')
            archive.writestr("assets/demo/models/item/bird_egg.json", '{"parent":"minecraft:item/template_spawn_egg"}')
        entries = [dict(jar=str(jar))]
        rule = {"class": "demo/Finch", "carrier": "minecraft:parrot"}
        policy = self.root / "entity-rules.json"
        policy.write_text(json.dumps({"demo:songbird": rule, "demo:rare": rule}))
        (self.root / "egg-rules.json").write_text('{"demo:songbird":"minecraft:parrot_spawn_egg"}')
        releases = port_pack.catalog(entries, None, [self.root])
        directory, reports, _, shared, _ = port_pack.generate(self.root, releases, [], {})
        report = reports["generated-demo"]
        self.assertEqual(set(shared["creatures"]), {"demo:songbird", "demo:rare"})
        crate = directory / "crates/generated-demo"
        self.assertIn("fastnbt", (crate / "Cargo.toml").read_text())
        self.assertIn("release_eggs::bind", (crate / "src/lib.rs").read_text())
        egg_module = (crate / "src/release_eggs.rs").read_text()
        self.assertIn('rarity: "epic"', egg_module)
        self.assertNotIn("set_fire_immune", egg_module)
        self.assertIn("set_fire_immune", (crate / "src/release_entities.rs").read_text())
        self.assertIn("demo:rare", (crate / "entity-rules.json").read_text())
        script = (directory / "gameplay.txt").read_text()
        self.assertIn("container.0 with demo:bird_egg", script)
        self.assertIn("cmd summon demo:rare ", script)
        self.assertNotIn("cmd summon demo:songbird ", script)
        report["gameplay_sha256"] = shared["gameplay_sha256"]
        _, lock = port_sync.snapshot(directory, report)
        self.assertEqual(lock["creatures"]["demo:songbird"]["egg_carrier"], "minecraft:parrot_spawn_egg")
        self.assertNotIn("egg", lock["creatures"]["demo:rare"])
        plan = port_checks.generated([dict(port=str(self.root), jar=str(jar))], [], [], "entities")
        case, = plan["cases"]
        self.assertEqual(case["spawns"]["demo:songbird"]["egg"]["id"], "demo:bird_egg")
        self.assertNotIn("egg", case["spawns"]["demo:rare"])
        policy.write_text(json.dumps({"demo:songbird": dict(rule, egg="demo:second")}))
        with self.assertRaisesRegex(ValueError, "registered for demo:rare"):
            port_pack.catalog(entries, None, [self.root])

    def test_mob_only_release_keeps_its_factory_and_checks_without_any_egg_class(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "mob.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo"}')
            for entry in (self.root / "demo").glob("*.class"):
                archive.write(entry, "demo/" + entry.name)
        policy = self.root / "entity-rules.json"
        rule = {"class": "demo/Finch", "carrier": "minecraft:parrot"}
        policy.write_text(json.dumps({"demo:songbird": rule}))
        releases = port_pack.catalog([dict(jar=str(jar))], None, [policy])
        directory, reports, _, shared, _ = port_pack.generate(self.root, releases, [], {}, creative=True)
        report = reports["generated-demo"]
        self.assertEqual(report["catalogs"], {})
        crate = directory / "crates/generated-demo"
        self.assertFalse((crate / "release-egg-colors.json").exists())
        self.assertIn("release_entities::register", (crate / "src/lib.rs").read_text())
        script = (directory / "gameplay.txt").read_text()
        self.assertIn("cmd summon demo:songbird ", script)
        self.assertIn('id:"minecraft:max_health",base:12.0d', script)
        self.assertIn("minecraft:in_fire", script)
        self.assertNotIn("dispenser", script)
        report["gameplay_sha256"] = shared["gameplay_sha256"]
        _, lock = port_sync.snapshot(directory, report)
        self.assertEqual(lock["creatures"]["demo:songbird"], dict(carrier="minecraft:parrot", factory="demo/Finch"))
        with self.assertRaisesRegex(ValueError, "creature binding"):
            port_sync.compatible(lock, dict(lock, creatures={}), None)

    def test_policy_binds_real_release_and_supplies_cross_mod_ingredient(self):
        self.compile_fixture(SOURCES_WITH_EGGS)
        jar = self.root / "birds.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo"}')
            for entry in (self.root / "demo").glob("*.class"):
                archive.write(entry, "demo/" + entry.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"item.demo.second":"Rare Egg"}')
            archive.writestr("assets/demo/models/item/second.json", '{"parent":"minecraft:item/template_spawn_egg"}')
        addon = self.root / "addon.jar"
        with zipfile.ZipFile(addon, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"addon"}')
            archive.writestr("data/addon/recipe/paper.json", json.dumps(dict(
                type="minecraft:crafting_shapeless", ingredients=["demo:second"], result=dict(id="minecraft:paper"),
                **{"neoforge:conditions": [dict(type="neoforge:mod_loaded", modid="demo")]})))
        entries = [dict(jar=str(path)) for path in (jar, addon)]
        policy = self.root / "entity-rules.json"
        rule = {"class": "demo/Finch", "carrier": "minecraft:parrot", "eyes": 0.75, "egg": "demo:second"}
        policy.write_text(json.dumps({"demo:rare": rule}))
        releases = port_pack.catalog(entries, None, [policy])
        directory, reports, members, shared, _ = port_pack.generate(self.root, releases, [], {})
        self.assertEqual(set(members), {"generated-demo", "generated-addon"})
        self.assertEqual(set(shared["creatures"]), {"demo:rare"})
        self.assertEqual(shared["recipes"][0]["inputs"][0], "demo:second")
        report = reports["generated-demo"]
        self.assertFalse(any(issue["path"] == "demo:second" for issue in report["review"]))
        crate = directory / "crates/generated-demo"
        self.assertIn("release_entities::register", (crate / "src/lib.rs").read_text())
        self.assertIn('Some(("demo:second", "Rare Egg"))', (crate / "src/release_entities.rs").read_text())
        script = (directory / "gameplay.txt").read_text()
        self.assertIn('mob:"demo:rare"', script)
        self.assertIn("type=minecraft:parrot", script)
        self.assertTrue(script.endswith("stop\n"))
        report["gameplay_sha256"] = shared["gameplay_sha256"]
        _, lock = port_sync.snapshot(directory, report)
        with self.assertRaisesRegex(ValueError, "creature binding"):
            port_sync.compatible(lock, dict(lock, creatures={}), None)
        changed = dict(lock, creatures={"demo:rare": dict(lock["creatures"]["demo:rare"], egg="demo:other")})
        with self.assertRaisesRegex(ValueError, "creature binding"):
            port_sync.compatible(lock, changed, None)
        with self.assertRaisesRegex(ValueError, "duplicate creature"):
            port_creatures.policies([policy, policy])
        policy.write_text(json.dumps({"demo:rare": dict(rule, egg="demo:bird_egg")}))
        with self.assertRaisesRegex(ValueError, "registered for demo:songbird"):
            port_pack.catalog(entries, None, [policy])

    def test_missing_temptation_excludes_the_reviewed_goal_set_for_only_that_species(self):
        rows = {"demo:finch": [{"sdk": {"native": "Float"}}, {"sdk": {"tempt": ["demo:missing"]}}],
                "demo:owl": [{"sdk": {"native": "Float"}}]}
        mobs = port_creatures.Creatures({}, {"goal": dict.fromkeys(rows, {})}, rows, {}, b"", [])
        review = []

        def missing(item):
            raise ValueError("not registered")

        selected = mobs.available(missing, review)
        self.assertEqual(set(selected.goals), {"demo:owl"})
        self.assertEqual(set(selected.rules["goal"]), {"demo:owl"})
        self.assertIn("demo:missing", review[0]["reason"])
        self.assertEqual(mobs.available(lambda _: None, []).goals, rows)
