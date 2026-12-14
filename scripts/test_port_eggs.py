"""Spawn egg discovery must use the actual holder, including when names differ."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
import zipfile

import port_egg_bindings as bindings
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
