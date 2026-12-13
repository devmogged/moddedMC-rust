"""Offline port trials using only synthetic fixtures."""

import io
import json
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_batch
import port_native
from port_items import Registrations

# Stand-ins only need to produce the registry and item descriptors. They are never executed.
SOURCES = {
    "net/minecraft/core/registries/Registries": """
        public class Registries { public static final Object ITEM = new Object(), BLOCK = new Object(); }
    """,
    "net/neoforged/neoforge/registries/DeferredRegister": """
        import java.util.function.Supplier;
        import net.minecraft.world.item.Item;
        public class DeferredRegister {
            public static DeferredRegister create(Object key, String id) { throw new AssertionError(); }
            public Supplier<Item> register(String name, Supplier<Item> factory) { throw new AssertionError(); }
            public static Items createItems(String id) { throw new AssertionError(); }
            public static class Items {
                public DeferredItem registerItem(String id, java.util.function.Function<Item.Properties, Item> factory) {
                    throw new AssertionError();
                }
            }
        }
        class DeferredItem {}
    """,
    "net/minecraft/world/item/Rarity": "public enum Rarity { RARE }",
    "net/minecraft/tags/TagKey": "public class TagKey {}",
    "com/tterrag/registrate/util/nullness/NonNullFunction": """
        public interface NonNullFunction<P, T> { T apply(P props); }
    """,
    "com/tterrag/registrate/util/nullness/NonNullUnaryOperator": """
        public interface NonNullUnaryOperator<T> { T apply(T props); }
    """,
    "com/tterrag/registrate/util/entry/ItemEntry": "public class ItemEntry {}",
    "com/tterrag/registrate/builders/ItemBuilder": """
        import com.tterrag.registrate.util.entry.ItemEntry;
        import com.tterrag.registrate.util.nullness.NonNullUnaryOperator;
        import net.minecraft.world.item.Item;
        import net.minecraft.tags.TagKey;
        public class ItemBuilder {
            public ItemBuilder properties(NonNullUnaryOperator<Item.Properties> change) { return this; }
            public ItemBuilder tag(TagKey... tags) { return this; }
            public ItemBuilder extra() { return this; }
            public ItemEntry register() { throw new AssertionError(); }
        }
    """,
    "com/simibubi/create/foundation/data/CreateRegistrate": """
        import com.tterrag.registrate.builders.ItemBuilder;
        import com.tterrag.registrate.util.nullness.NonNullFunction;
        import net.minecraft.world.item.Item;
        public class CreateRegistrate {
            public static CreateRegistrate create(String ns) { throw new AssertionError(); }
            public ItemBuilder item(String id, NonNullFunction<Item.Properties, Item> factory) { throw new AssertionError(); }
        }
    """,
    "net/minecraft/world/food/FoodProperties": """
        public class FoodProperties {
            public static class Builder {
                public Builder nutrition(int n) { return this; }
                public Builder saturationModifier(float m) { return this; }
                public Builder fast() { return this; }
                public FoodProperties build() { return null; }
            }
        }
    """,
    "net/minecraft/world/item/Item": """
        import net.minecraft.world.food.FoodProperties;
        public class Item {
            public Item(Properties p) {}
            public static class Properties {
                public Properties stacksTo(int count) { return this; }
                public Properties rarity(Rarity rarity) { return this; }
                public Properties food(FoodProperties p) { return this; }
                public Properties unknown() { return this; }
            }
        }
    """,
    "demo/Ingredients": """
        import com.simibubi.create.foundation.data.CreateRegistrate;
        import com.tterrag.registrate.util.entry.ItemEntry;
        import net.minecraft.world.item.*;
        import net.minecraft.tags.TagKey;
        import net.neoforged.neoforge.registries.DeferredRegister;
        public class Ingredients {
            static final CreateRegistrate REG = CreateRegistrate.create("demo");
            static final DeferredRegister.Items ITEMS = DeferredRegister.createItems("demo");
            static final TagKey TAG = new TagKey();
            static ItemEntry material(String name, TagKey... tags) {
                return REG.item(name, Item::new).tag(tags).register();
            }
            static final ItemEntry A = material("flour", TAG);
            static final ItemEntry B = REG.item("wire", Item::new).properties(p -> p.stacksTo(8)).register();
            static final ItemEntry C = REG.item("other", Item::new).extra().register();
            static final ItemEntry D = REG.item("unknown_props", Item::new).properties(p -> p.unknown()).register();
            static final ItemEntry E = REG.item("conflict", Item::new).register();
            static {
                ITEMS.registerItem("ingot", Item::new);
                ITEMS.registerItem("rare", p -> new Item(p.rarity(Rarity.RARE)));
                ITEMS.registerItem("conflict", Item::new);
                if (System.nanoTime() > 0) ITEMS.registerItem("optional", Item::new);
            }
        }
    """,
    "demo/Loop": """
        import net.neoforged.neoforge.registries.DeferredRegister;
        import net.minecraft.world.item.Item;
        public class Loop {
            static {
                do { Ingredients.ITEMS.registerItem("loop", Item::new); } while (System.nanoTime() > 0);
            }
        }
    """,
    "demo/Init": """
        import net.minecraft.core.registries.Registries;
        import net.minecraft.world.food.FoodProperties;
        import net.minecraft.world.item.Item;
        import net.neoforged.neoforge.registries.DeferredRegister;
        import java.util.function.Supplier;
        public class Init {
            static final DeferredRegister ITEMS = DeferredRegister.create(Registries.ITEM, "demo");
            static final DeferredRegister BLOCKS = DeferredRegister.create(Registries.BLOCK, "demo");
            static final FoodProperties FOOD = new FoodProperties.Builder().nutrition(3).saturationModifier(0.5f).fast().build();
            static Item.Properties food(FoodProperties p) { return new Item.Properties().food(p); }
            static Supplier<Item> helper(String id, Supplier<Item> f) { return ITEMS.register(id, f); }
            static Supplier<Item> more(String id, Supplier<Item> f) {
                Supplier<Item> item = ITEMS.register(id, f);
                System.nanoTime();
                return item;
            }
            static class Custom extends Item { Custom() { super(new Item.Properties()); } }
            static final Supplier<Item> A = helper("apple", () -> new Item(food(FOOD)));
            static final Supplier<Item> B = ITEMS.register("cup", () -> new Item(new Item.Properties().stacksTo(16)));
            static final Supplier<Item> C = BLOCKS.register("wrong", () -> new Item(new Item.Properties()));
            static final Supplier<Item> D = helper("custom", () -> new Custom());
            static final Supplier<Item> E = helper("unknown", () -> new Item(new Item.Properties().unknown()));
            static final Supplier<Item> F = helper("choice", () -> System.nanoTime() > 0 ? new Item(new Item.Properties()) : null);
            static final Supplier<Item> G = more("more", () -> new Item(new Item.Properties()));
        }
    """
}


class NativeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def test_real_classfile_recognizes_only_proven_factories(self):
        if not shutil.which("javac") or not shutil.which("java"):
            self.skipTest("JDK 25 not installed")
        version = subprocess.check_output(["javac", "-version"], text=True).strip()
        if int(version.split()[1].split(".")[0].split("-")[0]) < 25:
            self.skipTest("requires JDK 25")
        sources = []
        for path, body in SOURCES.items():
            source = self.root / (path + ".java")
            source.parent.mkdir(parents=True, exist_ok=True)
            package = path.rsplit("/", 1)[0].replace("/", ".")
            source.write_text(f"package {package};\n{body}", encoding="utf-8")
            sources.append(source)
        subprocess.run(["javac", "--release", "25", "-proc:none", "-d", self.root, *sources], check=True)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in self.root.rglob("*.class"):
                release.write(path, path.relative_to(self.root).as_posix())
            labels = {}
            for key in ("apple", "cup", "custom", "choice", "unknown", "wrong", "more", "flour", "wire", "ingot",
                        "rare", "other", "unknown_props", "conflict", "optional", "loop"):
                labels["item.demo." + key] = key.title()
                release.writestr(f"assets/demo/models/item/{key}.json", "{}")
            labels["item.demo.cup"] = 'Joe "the guy"\\cup'
            release.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
        release, items, skipped = port_native.extract(jar, [])
        self.assertEqual(set(items), {"demo:apple", "demo:cup", "demo:wire", "demo:ingot", "demo:rare", "demo:flour"})
        self.assertEqual(set(skipped), {"demo:choice", "demo:custom", "demo:unknown", "demo:other",
                                        "demo:unknown_props", "demo:conflict"})
        self.assertEqual(skipped["demo:conflict"], "ambiguous registration")
        self.assertEqual(port_native.evidence(release, items, skipped)["other_models"],
                         ["demo:loop", "demo:more", "demo:optional", "demo:wrong"])
        self.assertEqual(items["demo:wire"]["components"], {"minecraft:max_stack_size": 8})
        self.assertEqual(items["demo:rare"]["components"], {"minecraft:rarity": "rare"})
        self.assertEqual(items["demo:cup"]["components"], {"minecraft:max_stack_size": 16})
        defaults = items["demo:apple"]["components"]
        self.assertEqual(defaults["minecraft:food"]["saturation"], 3.0)
        self.assertEqual(defaults["minecraft:consumable"]["consume_seconds"], 0.8)
        rust = port_native.module(items).decode()
        self.assertIn(r'Joe \"the guy\"\\cup', rust)
        self.assertNotIn("demo:choice", rust)
        script = port_native.scenario(["demo"], items, eat=True).decode()
        self.assertIn("with demo:cup 16", script)
        self.assertEqual(script.count("bot use-item main"), 1)
        self.assertIn("foodSaturationLevel", script)

    def test_unsafe_scenario_and_component_literals(self):
        with self.assertRaises(ValueError):
            port_native.scenario(["safe"], {"demo:item\nstop": {}})
        with self.assertRaises(ValueError):
            port_native.literal("hello\nworld")
        self.assertEqual(port_native.literal(False), "0i8")

    def test_edited_or_retired_module_cannot_be_overwritten(self):
        port = self.root / "demo"
        target = port / "src/release_items.rs"
        target.parent.mkdir(parents=True)
        (port / "Cargo.toml").write_text("")
        old = {"demo:a": {"label": "A", "model": "demo:item/a", "components": {}}}
        new = {"demo:b": {"label": "B", "model": "demo:item/b", "components": {}}}
        release = SimpleNamespace(sha256="f" * 64, hashes={})
        args = ["new.jar", "--port", str(port), "--write", "--against", "old.jar", "--partial"]
        for current in (b"hand-written", port_native.module(old)):
            target.write_bytes(current)
            with patch("port_native.extract", side_effect=[(release, new, {}), (release, old, {})]), \
                    redirect_stderr(io.StringIO()), redirect_stdout(io.StringIO()), self.assertRaises(SystemExit):
                port_native.main(args)
            self.assertEqual(target.read_bytes(), current)

    def test_batch_groups_shared_missing_paths_and_respects_local_edits(self):
        entries = []
        for name in ("a", "b"):
            port = self.root / name
            port.mkdir()
            (port / "Cargo.toml").write_text("")
            jar = self.root / f"{name}.jar"
            with zipfile.ZipFile(jar, "w") as release:
                release.writestr(f"data/{name}/tags/items/simple.json", '{"values":[]}')
                release.writestr(f"data/{name}/recipes/legacy.json", '{"type":"other:station"}')
                release.writestr(f"data/{name}/recipes/conditional.json", '{"type":"other:station","conditions":[]}')
            entries.append({"port": str(port), "jar": str(jar)})
        local = self.root / "b/resources/data/b/tags/item/simple.json"
        local.parent.mkdir(parents=True)
        local.write_text('{"values":["b:my_item"]}')
        report = port_batch.scan(entries, {"other:station"})
        groups = {(row["family"], row["status"]): row["total"] for row in report["families"]}
        self.assertEqual(groups, {("tags/item", "add"): 1, ("recipe/other:station", "add"): 2,
                                  ("recipe/other:station", "loader conditions"): 2})
        with self.assertRaisesRegex(ValueError, "duplicate release"):
            port_batch.scan([entries[0], entries[0]], set())
        before = self.root / "before.jar"
        with zipfile.ZipFile(before, "w") as release:
            release.writestr("data/b/tags/items/simple.json", '{"values":["b:old"]}')
        report = port_batch.scan([dict(entries[1], against=str(before))], set())
        self.assertIn("local edit", [row["status"] for row in report["families"]])
        self.assertIn("b:my_item", local.read_text())

    def test_no_matching_classes_need_no_jdk(self):
        with patch("port_items.subprocess.run") as launch:
            self.assertEqual(Registrations().methods(), {})
            launch.assert_not_called()


if __name__ == "__main__":
    unittest.main()
