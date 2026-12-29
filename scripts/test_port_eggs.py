"""Spawn egg discovery must use the actual holder, including when names differ."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
import zipfile

import port_egg_bindings as bindings
import port_entity_bindings as entity_bindings
import port_entities
import port_goals
import port_native
import port_plan
from port_test_fixture import JavaFixture
from test_port_entities import NEO, SOURCES


ITEM = "net/minecraft/world/item/"
FORGE = "net/minecraftforge/registries/"
REG = NEO + "registries/DeferredRegister"
SOURCES_WITH_EGGS = SOURCES | {
    REG: SOURCES[REG].replace("public class DeferredRegister {", """public class DeferredRegister {
        public static Items createItems(String namespace) { return null; }
        public static class Items extends DeferredRegister {
            public <T> DeferredItem<T> register(String name, java.util.function.Supplier<T> supplier) {
                return null;
            }
        }"""),
    NEO + "registries/DeferredItem": "public class DeferredItem<T> extends DeferredHolder<T> {}",
    ITEM + "Rarity": "public enum Rarity { EPIC, RARE }",
    ITEM + "Item": """public class Item {
        public static class Properties {
           public Properties rarity(Rarity value) { return this; }
           public Properties stacksTo(int count) { return this; }
        }
    }""",
    ITEM + "SpawnEggItem": """public class SpawnEggItem extends Item {
        public SpawnEggItem(net.minecraft.world.entity.EntityType t, int a, int b, Properties p) {}
    }""",
    "demo/Eggs": """import net.neoforged.neoforge.registries.*;
        import net.minecraft.world.item.*;
        public class Eggs {
            static final DeferredRegister.Items EGGS = DeferredRegister.createItems("demo");
            static DeferredRegister.Items mutable = DeferredRegister.createItems("other");
            static final DeferredItem<SpawnEggItem> EGG = EGGS.register("bird_egg", () ->
                new SpawnEggItem(Release.FIRST.get(), 0xff010203, 0x040506, new Item.Properties().rarity(Rarity.EPIC)));
            static {
                mutable.register("untrusted", () -> new SpawnEggItem(Release.FIRST.get(), 2, 3, new Item.Properties()));
                EGGS.register("duplicate", () -> new SpawnEggItem(Release.FIRST.get(), 2, 3, new Item.Properties()));
                EGGS.register("duplicate", () -> new Item());
                EGGS.register("custom", () -> new SpawnEggItem(Release.FIRST.get(), 2, 3, new Item.Properties().stacksTo(2)));
                EGGS.register("dynamic", () -> new SpawnEggItem(Release.FIRST.get(), 2, Release.enabled ? 3 : 1,
                                                                    new Item.Properties()));
                EGGS.register("decoy", () -> new SpawnEggItem(Release.DECOY.get(), 2, 3, new Item.Properties()));
                group();
            }
            static void group() {
                EGGS.register("second", () -> new SpawnEggItem(Release.SECOND.get(), 2, 3, new Item.Properties()));
                if (Release.enabled)
                    EGGS.register("maybe", () -> new SpawnEggItem(Release.FIRST.get(), 1, 2, new Item.Properties()));
            }
        }""",
}


class EggTest(JavaFixture):
    def jar(self, name, change=None):
        source = SOURCES_WITH_EGGS["demo/Eggs"]
        self.compile_fixture(SOURCES_WITH_EGGS | {"demo/Eggs": source.replace(*change) if change else source})
        path = self.root / (name + ".jar")
        with zipfile.ZipFile(path, "w") as jar:
            for entry in (self.root / "demo").glob("*.class"):
                jar.write(entry, "demo/" + entry.name)
            jar.writestr("assets/demo/lang/en_us.json", '{"item.demo.bird_egg":"Finch Egg"}')
            jar.writestr("assets/demo/models/item/bird_egg.json", '{"parent":"minecraft:item/template_spawn_egg"}')
        return path

    def test_literal_constructors_and_unconditional_group_prefix_only(self):
        jar = self.jar("demo")
        release, catalog = port_entities.scan(jar)
        self.assertEqual(catalog["eggs"], {
            "demo:bird_egg": dict(entity="demo:songbird", colors=[0x010203, 0x040506], rarity="epic"),
            "demo:second": dict(entity="demo:rare", colors=[2, 3], rarity="common"),
        })
        chosen = bindings.select(jar, release, catalog, {"demo:songbird": "minecraft:parrot_spawn_egg"})
        self.assertTrue(chosen["demo:songbird"]["fire_immune"])
        self.assertIn(b'rarity: "epic"', bindings.module(chosen))
        self.assertIn(b'Finch Egg', bindings.module(chosen))
        rules = self.root / "entity-rules.json"
        rules.write_text('{"demo:songbird":{"class":"demo/Finch","carrier":"minecraft:parrot"}}')
        self.assertNotIn(b"set_fire_immune", bindings.module(chosen, self.root))
        rules.write_text('{"demo:songbird":{"egg":"demo:bird_egg"}}')
        with self.assertRaisesRegex(ValueError, "already registered"):
            bindings.module(chosen, self.root)
        with self.assertRaisesRegex(ValueError, "exactly one"):
            bindings.select(jar, release, catalog, {"demo:decoy": "minecraft:parrot_spawn_egg"})
        with self.assertRaisesRegex(ValueError, "vanilla"):
            bindings.select(jar, release, catalog, {"demo:songbird": "demo:bird_egg"})

    def test_direct_egg_supplier_shadow_refuses_bindings_and_palette_only(self):
        source = SOURCES_WITH_EGGS["demo/Eggs"]
        factory = """import net.minecraft.world.item.*;
public class BirdFactory {
    static SpawnEggItem bird() {
        return new SpawnEggItem(Release.FIRST.get(), 0xff010203, 0x040506, new Item.Properties());
    }
}"""
        source = source.replace("""() ->
                new SpawnEggItem(Release.FIRST.get(), 0xff010203, 0x040506, new Item.Properties().rarity(Rarity.EPIC))""",
                                "BirdFactory::bird")
        self.assertIn("EGGS.register(\"bird_egg\", BirdFactory::bird)", source)
        self.compile_fixture(SOURCES_WITH_EGGS | {"demo/Eggs": source, "demo/BirdFactory": factory,
                                                 "demo/Unrelated": "class Unrelated {}",
                                                 "demo/BirdFactory$Nested": "class BirdFactory$Nested {}"})
        jar = self.root / "direct-shadow.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            archive.writestr("assets/demo/lang/en_us.json",
                             '{"item.demo.bird_egg":"Finch Egg","item.demo.second":"Second Egg"}')
            for name in ("bird_egg", "second"):
                archive.writestr(f"assets/demo/models/item/{name}.json",
                                 '{"parent":"minecraft:item/template_spawn_egg"}')
        release, catalog = port_entities.scan(jar)
        eggs = catalog["eggs"]
        self.assertEqual(eggs, {
            "demo:bird_egg": dict(entity="demo:songbird", colors=[0x010203, 0x040506], rarity="common"),
            "demo:second": dict(entity="demo:rare", colors=[2, 3], rarity="common"),
        })
        egg_rule = {"demo:songbird": "minecraft:parrot_spawn_egg"}
        sibling_rule = {"demo:rare": "minecraft:parrot_spawn_egg"}
        entity_rule = {"demo:songbird": dict(egg="demo:bird_egg", carrier="minecraft:parrot", **{"class": "demo/Finch"})}
        sibling_entity = {"demo:rare": dict(egg="demo:second", carrier="minecraft:parrot", **{"class": "demo/Finch"})}
        egg_source = bindings.module(bindings.select(jar, release, catalog, egg_rule))
        sibling_source = bindings.module(bindings.select(jar, release, catalog, sibling_rule))

        def select_entity(current, report, policy):
            return entity_bindings.module(entity_bindings.select(
                jar, current, report["supported"], policy, report["eggs"]))

        entity_source = select_entity(release, catalog, entity_rule)
        sibling_entity_source = select_entity(release, catalog, sibling_entity)
        palette = json.loads(bindings.colors(release, catalog))["colors"]
        with zipfile.ZipFile(jar, "a") as archive:
            for version, name in (("21", "Unrelated"), ("21", "BirdFactory$Nested"), ("review", "BirdFactory")):
                archive.write(self.root / f"demo/{name}.class", f"META-INF/versions/{version}/demo/{name}.class")
        clean, unchanged = port_entities.scan(jar)
        self.assertEqual(unchanged, catalog)
        self.assertEqual(bindings.module(bindings.select(jar, clean, unchanged, egg_rule)), egg_source)
        self.assertEqual(select_entity(clean, unchanged, entity_rule), entity_source)
        self.assertEqual(json.loads(bindings.colors(clean, unchanged))["colors"], palette)

        # Real marker-free replacement class at the selected exact owner.
        self.compile_fixture({"demo/BirdFactory": "class BirdFactory {}"})
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / "demo/BirdFactory.class", "META-INF/versions/21/demo/BirdFactory.class")
        shadow, report = port_entities.scan(jar)
        expected = catalog | {"eggs": eggs | {"demo:bird_egg": eggs["demo:bird_egg"] | {
            "versioned_supplier": "demo/BirdFactory"}}}
        self.assertEqual(report, expected)
        shared, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        self.assertEqual(shared["entities"]["eggs"], expected["eggs"])
        refusal = "demo:bird_egg: review versioned spawn egg supplier demo/BirdFactory"
        with self.assertRaisesRegex(ValueError, refusal):
            bindings.select(jar, shadow, report, egg_rule)
        with self.assertRaisesRegex(ValueError, refusal):
            select_entity(shadow, report, entity_rule)
        with self.assertRaisesRegex(ValueError, refusal):
            bindings.colors(shadow, report)
        self.assertEqual(bindings.module(bindings.select(jar, shadow, report, sibling_rule)), sibling_source)
        self.assertEqual(select_entity(shadow, report, sibling_entity), sibling_entity_source)

        port = self.root / "birds"
        port.mkdir()
        (port / "Cargo.toml").touch()
        (port / "src").mkdir()
        outputs = {port / bindings.COLORS: b"prior colors",
                   port / "src/release_eggs.rs": b"prior eggs",
                   port / "src/release_entities.rs": b"prior entities",
                   port / "egg-rules.json": json.dumps(egg_rule).encode(),
                   port / "entity-rules.json": json.dumps(entity_rule).encode()}
        for path, raw in outputs.items():
            path.write_bytes(raw)
        plan = dict(shared, port=port, jar=jar)
        row, = port_plan.generated(plan, shared, families={"colors"})
        self.assertEqual((row["status"], row["reason"]), ("review", refusal))
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            for args in (["--eggs"], ["--eggs", str(port / "egg-rules.json")],
                         ["--entities", str(port / "entity-rules.json")]):
                with self.subTest(args=args), self.assertRaises(SystemExit):
                    port_native.main([str(jar), *args, "--port", str(port), "--write"])
                self.assertEqual({path: path.read_bytes() for path in outputs}, outputs)

    def test_forge_captured_holder_and_concatenated_name(self):
        self.compile_fixture(SOURCES_WITH_EGGS | {
            FORGE + "IForgeRegistry": "public interface IForgeRegistry {}",
            FORGE + "ForgeRegistries": "public class ForgeRegistries { public static IForgeRegistry ITEMS, ENTITY_TYPES; }",
            FORGE + "RegistryObject": """public class RegistryObject<T> implements java.util.function.Supplier<T> {
                public T get() { return null; }
            }""",
            FORGE + "DeferredRegister": """public class DeferredRegister {
                public static DeferredRegister create(IForgeRegistry key, String ns) { return null; }
                public <T> RegistryObject<T> register(String name, java.util.function.Supplier<T> factory) { return null; }
            }""",
            "net/minecraftforge/common/ForgeSpawnEggItem": """import net.minecraft.world.item.Item;
                public class ForgeSpawnEggItem extends Item {
                    public ForgeSpawnEggItem(java.util.function.Supplier<?> type, int a, int b, Item.Properties p) {}
                }""",
            "demo/ForgeEggs": """import net.minecraftforge.registries.*;
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.world.item.Item;
                import net.minecraftforge.common.ForgeSpawnEggItem;
                public class ForgeEggs {
                    static final DeferredRegister MOBS = DeferredRegister.create(ForgeRegistries.ENTITY_TYPES, "aviary");
                    static final DeferredRegister ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, "aviary");
                    static final RegistryObject<Object> BIRD = MOBS.register("thrush", () -> null);
                    static ResourceKey tab;
                    static java.util.Map<Object, Object> tabs;
                    static { egg("bird", BIRD, 10, 20, tab); }
                    static void egg(String name, RegistryObject<?> holder, int a, int b, ResourceKey key) {
                        RegistryObject<Item> item = ITEMS.register("egg_" + name, () ->
                            new ForgeSpawnEggItem(holder, a, b, new Item.Properties()));
                        tabs.put(key, item);
                    }
                }""",
        })
        path = self.root / "forge.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.write(self.root / "demo/ForgeEggs.class", "demo/ForgeEggs.class")
        _, catalog = port_entities.scan(path)
        self.assertEqual(catalog["eggs"], {
            "aviary:egg_bird": dict(entity="aviary:thrush", colors=[10, 20], rarity="common"),
        })

    def test_change_report_and_guarded_update(self):
        old, new = self.jar("old"), self.jar("new", ("Rarity.EPIC", "Rarity.RARE"))
        port = self.root / "birds"
        port.mkdir()
        (port / "Cargo.toml").touch()
        rules = port / "egg-rules.json"
        rules.write_text('{"demo:songbird":"minecraft:parrot_spawn_egg"}')
        args = ["--eggs", str(rules), "--port", str(port), "--write"]
        test = self.root / "eggs.txt"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(port_native.main([str(old), *args, "--scenario", str(test)]), 0)
            self.assertIn('mob:"demo:songbird"', test.read_text())
            row, = port_goals.batch([dict(jar=new, against=old, port=port)], with_sounds=True)["releases"]
            self.assertEqual(row["entities"]["changed_eggs"], ["demo:bird_egg"])
            self.assertEqual([r["status"] for r in port_plan.generated(row, row)], ["differs", "differs"])
            self.assertEqual(port_native.main([str(new), *args, "--against", str(old)]), 0)
            self.assertEqual([r["status"] for r in port_plan.generated(row, row)], ["matches", "matches"])
            palette = port / bindings.COLORS
            self.assertEqual(json.loads(palette.read_bytes())["sha256"], row["sha256"])
            module = port / "src/release_eggs.rs"
            module.write_text("// local change")
            with self.assertRaises(SystemExit):
                port_native.main([str(old), *args, "--against", str(new)])
            self.assertEqual(module.read_text(), "// local change")
            self.assertEqual(json.loads(palette.read_bytes())["sha256"], row["sha256"])
            retarget = self.jar("retarget", ("Release.FIRST.get()", "Release.SECOND.get()"))
            with self.assertRaises(SystemExit):
                port_native.main([str(retarget), "--eggs", "--port", str(port), "--write", "--against", str(new)])
