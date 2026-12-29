"""Offline port trials using only synthetic fixtures."""

import io
import hashlib
import json
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from types import SimpleNamespace
from unittest.mock import patch

import port_batch
import port_curios
import port_effects
import port_native
import port_registrate
import port_trial
import port_modules
from port_classfile import IndexedReleaseHashes, read_classes
from port_items import ITEM, NEO, PROPS, Registrations, analyze, direct_factory_type, method_groups, nesting_contract
from port_jar import Release
from port_test_fixture import JavaFixture


class ReviewedCatalogTest(JavaFixture):
    def test_keep_order_exact_assets_and_reviewed_native_gate(self):
        jar = self.root / "catalog.jar"
        with zipfile.ZipFile(jar, "w") as fixture:
            fixture.writestr("assets/demo/lang/en_us.json", json.dumps({
                "item.demo.wire": "Wired Pearl",
                "item.demo.pearl": "Pearl",
            }))
            fixture.writestr("assets/demo/models/item/wire.json", "{}")
            fixture.writestr("assets/demo/models/item/pearl.json", "{}")
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy = dict(namespace="demo", items=[
            dict(path="wire", carrier="minecraft:arrow", gate="wire.json", stack=16, glint=True),
            dict(path="pearl", carrier="minecraft:paper", stack=64, profile="lore_hint"),
        ])
        rows = port_native.reviewed_item_catalog(jar, policy, expected=digest)
        generated = port_native.catalog_module(rows)
        self.assertLess(generated.index(b'"demo:wire"'), generated.index(b'"demo:pearl"'))
        self.assertIn(b'"Wired Pearl", "demo:item/wire", "minecraft:arrow", 16', generated)
        self.assertIn(b'resources.disable_pack_item(registry, id)?', generated)
        self.assertIn(b'decorate(profile, &mut components)?', generated)
        self.assertEqual(port_modules.RUST["catalog"], "src/release_item_catalog.rs")
        with self.assertRaisesRegex(ValueError, "pinned"):
            port_native.reviewed_item_catalog(jar, policy, expected="0"*64)
        policy["items"][1]["path"] = "wire"
        with self.assertRaisesRegex(ValueError, "duplicate"):
            port_native.reviewed_item_catalog(jar, policy, expected=digest)
        policy["items"][1]["path"] = "absent"
        with self.assertRaisesRegex(ValueError, "label"):
            port_native.reviewed_item_catalog(jar, policy, expected=digest)



    def test_verified_java_mod_declarations_match_raw_membership_and_bytes(self):
        from port_probe import java_ids

        data = {"fabric.mod.json": b'{"id":"fabricdemo"}',
                "META-INF/neoforge.mods.toml": b'[[mods]]\nmodId="neodemo"\n',
                "META-INF/mods.toml": b'[[mods]]\nmodId="forgedemo"\n'}
        expected = {"fabricdemo", "neodemo", "forgedemo"}

        def archive(name, members):
            path = self.root / name
            with zipfile.ZipFile(path, "w") as out:
                for member, raw in members.items():
                    out.writestr(member, raw)
            return path

        baseline = archive("identity.jar", data)
        hashes = Release(baseline).hashes
        self.assertEqual(java_ids(baseline), expected)
        self.assertEqual(java_ids(baseline, hashes=hashes), expected)
        for index, member in enumerate(data):
            with self.subTest(member=member):
                change = archive(f"changed-{index}.jar", data | {member: data[member] + b"\n"})
                self.assertEqual(java_ids(change), expected)
                with self.assertRaisesRegex(ValueError, "metadata bytes changed since release analysis"):
                    java_ids(change, hashes=hashes)
                absent = archive(f"absent-{index}.jar", {name: raw for name, raw in data.items() if name != member})
                with self.assertRaisesRegex(ValueError, "metadata membership changed since release analysis"):
                    java_ids(absent, hashes=hashes)
                with self.assertRaisesRegex(ValueError, "metadata membership changed since release analysis"):
                    java_ids(baseline, hashes=Release(absent).hashes)

        duplicate = archive("duplicate-id.jar", data)
        with zipfile.ZipFile(duplicate, "a") as out, self.assertWarns(UserWarning):
            out.writestr("fabric.mod.json", data["fabric.mod.json"])
        with self.assertRaisesRegex(ValueError, "metadata membership changed since release analysis"):
            java_ids(duplicate, hashes=hashes)


class NestingFactoryTest(unittest.TestCase):
    def test_direct_subclass_not_declared_result_or_decoy(self):
        klass = "demo/items/Sealed"
        factory = ("demo/Items", "create", f"(L{PROPS};)L{ITEM};")
        body = [("STATIC",), ("NEW", klass), ("DUP",), ("LOAD", "0"),
                ("INVOKESPECIAL", klass, "<init>", f"(L{PROPS};)V"), ("ARETURN",)]
        self.assertEqual(direct_factory_type({factory: body}, factory), klass)
        # A call that consumes the actual constructed object cannot be classified.
        self.assertIsNone(direct_factory_type({factory: [
            *body[:-2], ("INVOKESTATIC", "demo/Items", "replace", f"(L{klass};L{klass};)L{PROPS};"),
            *body[-2:],
        ]}, factory))
        self.assertIsNone(direct_factory_type({factory: [
            *body[:-2], ("IFNE", "5"), *body[-2:],
        ]}, factory))

    def test_exact_literal_or_absent_override(self):
        klass = "demo/items/Sealed"
        predicate = (klass, "canFitInsideContainerItems", "()Z")
        self.assertIs(nesting_contract({predicate: [("INSTANCE",), ("INT", "0"), ("IRETURN",)]}, klass), False)
        self.assertIsNone(nesting_contract({}, klass))
        self.assertIsNone(nesting_contract({predicate: [("INSTANCE",), ("INT", "1"), ("IRETURN",)]}, klass))

    def test_block_item_family_requires_the_completed_and_wired_builder(self):
        reg = port_registrate
        items, owner, tag_enum, list_type = "demo/Blocks", "demo/Sealed", "demo/Tags", "demo/Batch"
        entry = (items, "factory", "(Ldemo/Variant;)" + reg.BLOCK_ENTRY)
        constructor = (owner, "<init>", f"(Lnet/minecraft/world/level/block/Block;L{PROPS};)V")
        enum_init = (tag_enum, "<clinit>", "()V")
        primary = (items, "<clinit>", "()V")
        item_call = ("INVOKEVIRTUAL", reg.BLOCK_BUILDER, "item",
                     f"(L{reg.API}/util/nullness/NonNullBiFunction;)L{reg.BUILDER};")
        bound = ("LAMBDA", "apply", "()Ljava/util/function/Function;", "STATIC", *entry)
        methods = {
            constructor: [("INSTANCE",)],
            enum_init: [("STRING", "SEALED"), ("INT", "0"), ("INVOKESPECIAL", tag_enum, "<init>", "()V"),
                        ("PUTSTATIC", tag_enum, "SEALED", f"L{tag_enum};")],
            primary: [("NEW", list_type), ("DUP",), bound,
                      ("INVOKESPECIAL", list_type, "<init>", "(Ljava/util/function/Function;)V"),
                      ("PUTSTATIC", items, "BATCH", f"L{list_type};")],
        }
        methods[entry] = [
            ("STATIC",), reg.BLOCK_FACTORY,
            ("LAMBDA", "apply", f"()L{reg.API}/util/nullness/NonNullBiFunction;", "CONSTRUCTOR", *constructor),
            item_call, *reg.proven_item_tag(methods, tag_enum, "SEALED"),
            ("INVOKEVIRTUAL", reg.BUILDER, "build", "()Ljava/lang/Object;"),
            ("CHECKCAST", reg.BLOCK_BUILDER), reg.BLOCK_REGISTER, ("ARETURN",),
        ]

        def proven():
            return reg.tagged_block_item_factory(methods, entry, tag_enum, "SEALED", owner, direct_factory_type)

        self.assertTrue(proven())
        original = methods[primary]
        methods[primary] = [("RETURN",)]
        self.assertFalse(proven())
        methods[primary] = original
        methods[entry].remove(reg.BLOCK_REGISTER)
        self.assertFalse(proven())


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
                public Properties craftRemainder(Item item) { return this; }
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


class NativeTest(JavaFixture):
    def test_reviewed_slot_setter_keeps_literal_arguments_and_refuses_dynamic_counts(self):
        self.compile_fixture({**SOURCES, "test/Pouch": """
            import net.minecraft.world.item.Item;
            import net.neoforged.neoforge.registries.DeferredRegister;
            import net.minecraft.core.registries.Registries;
            public class Pouch extends Item {
                static final DeferredRegister ITEMS = DeferredRegister.create(Registries.ITEM, "other");
                static int dynamic = 1;
                static {
                    ITEMS.register("pouch", () -> new Pouch(new Properties().stacksTo(1)).grant("pin", 3));
                    ITEMS.register("unknown", () -> new Pouch(new Properties()).grant("pin", dynamic));
                    ITEMS.register("double", () -> new Pouch(new Properties()).grant("pin", 2).grant("pin", 4));
                }
                Pouch(Properties props) { super(props); }
                Pouch grant(String slot, int size) { throw new AssertionError(); }
            }
        """})
        jar = self.root / "other.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.write(self.root / "test/Pouch.class", "test/Pouch.class")
            release.writestr("data/curios/tags/item/back.json", '{"values":["other:pouch"]}')
            release.writestr("data/curios/tags/item/pin.json", '{"values":["other:badge"]}')
        report = port_curios.grants(jar, "test/Pouch.grant")
        self.assertEqual(set(report["grants"]), {"other:pouch"})
        self.assertEqual(set(report["skipped"]), {"other:unknown", "other:double"})
        row = report["grants"]["other:pouch"]
        self.assertEqual(row["source"], "back")
        self.assertEqual(row["modifier"], dict(type="curios:pin", id="other:pouch", amount=3, operation="add_value"))
        probe = port_curios.grant_probe(3, port_curios.ROOT / "tests/scenarios/probe.txt", True)
        self.assertIn("slot 3 minecraft:emerald 1", probe)
        self.assertIn("Count: 3$", probe)

    def test_attribute_arrays_bind_only_reviewed_defaults_and_generate_native_probes(self):
        fields = "net/minecraft/world/entity/ai/attributes/"
        self.compile_fixture({
            **SOURCES,
            "net/minecraft/core/Holder": "public class Holder {}",
            fields + "Attributes": """
                import net.minecraft.core.Holder;
                public class Attributes { public static Holder ARMOR, LUCK; }
            """,
            fields + "AttributeModifier": """
                public class AttributeModifier { public enum Operation { ADD_VALUE, MULTIPLY } }
            """,
            "fixture/Accessory": """
                import net.minecraft.world.item.Item;
                import net.minecraft.core.Holder;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.world.entity.ai.attributes.AttributeModifier.Operation;
                import net.minecraft.world.entity.ai.attributes.Attributes;
                import net.neoforged.neoforge.registries.DeferredRegister;
                public class Accessory extends Item {
                    static final DeferredRegister ITEMS = DeferredRegister.create(Registries.ITEM, "other");
                    record Bonus(Holder field, double value, Operation op) {}
                    static class Pin extends Accessory { Pin(Properties props) { super(props); } }
                    static double computed = 3;
                    static {
                        ITEMS.register("bag", () -> new Accessory(new Properties().stacksTo(1)).grant("pin", 2));
                        ITEMS.register("star", () -> new Pin(new Properties().stacksTo(1)).apply("pin",
                            new Bonus(Attributes.LUCK, 1, Operation.ADD_VALUE),
                            new Bonus(Attributes.ARMOR, 3, Operation.ADD_VALUE)));
                        ITEMS.register("dynamic", () -> new Pin(new Properties()).apply("pin",
                            new Bonus(Attributes.LUCK, computed, Operation.ADD_VALUE)));
                        ITEMS.register("scale", () -> new Pin(new Properties()).apply("pin",
                            new Bonus(Attributes.LUCK, 1, Operation.MULTIPLY)));
                        ITEMS.register("wrong", () -> new Pin(new Properties()).apply("other",
                            new Bonus(Attributes.LUCK, 1, Operation.ADD_VALUE)));
                    }
                    Accessory(Properties props) { super(props); }
                    Accessory grant(String slot, int size) { throw new AssertionError(); }
                    Accessory apply(String slot, Bonus... bonuses) { throw new AssertionError(); }
                }
            """
        })
        jar = self.root / "other.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.write(self.root / "fixture/Accessory.class", "fixture/Accessory.class")
            release.writestr("data/curios/tags/item/back.json", '{"values":["other:bag"]}')
            release.writestr("data/curios/tags/item/pin.json",
                             '{"values":["other:star","other:dynamic","other:scale","other:wrong"]}')
        report = port_curios.grants(jar, "fixture/Accessory.grant",
                                    ("fixture/Accessory$Pin.apply", "fixture/Accessory$Bonus"))
        self.assertEqual(set(report["skipped"]), {"other:dynamic", "other:scale", "other:wrong"})
        self.assertEqual(set(report["accessories"]), {"other:star"})
        keys = ["other:bag", "other:star"]
        catalog = [dict(id=key, components={"minecraft:max_stack_size": 1,
                                           "minecraft:custom_data": {"retained": 1}}) for key in keys]
        bound = port_curios.bind_defaults(catalog, report, keys)
        custom = bound[1]["components"]["minecraft:custom_data"]
        self.assertEqual(custom["retained"], 1)
        self.assertEqual(custom["curios:attribute_modifiers"][1],
                         dict(type="minecraft:armor", id="other:star", slot="pin", amount=3.0, operation="add_value"))
        self.assertEqual(port_curios.bind_defaults(bound, report, keys), bound)
        custom["curios:attribute_modifiers"][0]["amount"] = 9
        with self.assertRaisesRegex(ValueError, "existing modifiers"):
            port_curios.bind_defaults(bound, report, keys)
        probe = port_curios.provider_probe(report, *keys, overflow=True, position=3, rows=2)
        self.assertIn("is 6$ && attribute tester minecraft:armor get", probe)
        self.assertIn("bot inventory-click 3 shift-left\nawait-crash", probe)
        self.assertIn('Item:{id:"other:star",count:1}', probe)
        self.assertNotIn("minecraft:custom_data", probe)

    def test_real_classfile_recognizes_only_proven_factories(self):
        self.compile_fixture(SOURCES)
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
        self.assertEqual(script.split("cmd tick rate 100\n", 1)[1].count("bot use-item main"), 1)
        self.assertIn("foodSaturationLevel", script)

    def test_shared_registration_reader_keeps_versions_and_empty_releases_separate(self):
        self.compile_fixture(SOURCES)
        old, new, empty = (self.root / name for name in ("old.jar", "new.jar", "empty.jar"))
        for jar, keys in [(old, ("cup", "apple")), (new, ("cup", "ingot"))]:
            with zipfile.ZipFile(jar, "w") as release:
                for path in self.root.rglob("*.class"):
                    release.write(path, path.relative_to(self.root).as_posix())
                for key in keys:
                    release.writestr(f"assets/demo/models/item/{key}.json", "{}")
                labels = {f"item.demo.{key}": jar.stem + " " + key for key in keys}
                release.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
        with zipfile.ZipFile(empty, "w") as release:
            release.writestr("assets/demo/lang/en_us.json", '{"item.demo.ingot":"Wrong release"}')
        entries = [dict(port="mods/data", jar=str(empty)),
                   dict(port="mods/demo", jar=str(new), against=str(old))]
        with patch("port_items.read_classes", wraps=read_classes) as reader:
            report = port_batch.native_report(entries)
            self.assertEqual(reader.call_count, 1)
        data, demo = report["releases"]
        self.assertEqual(data["items"]["supported"], [])
        self.assertEqual(demo["items"]["supported"], ["demo:cup", "demo:ingot"])
        self.assertEqual(demo["items"]["added"], ["demo:ingot"])
        self.assertEqual(demo["items"]["changed"], ["demo:cup"])
        self.assertEqual(demo["items"]["removed_or_unsupported"], ["demo:apple"])
        self.assertEqual(demo["changed_classes"], [])
        self.assertEqual(demo["items"]["skipped"]["demo:apple"], "missing or invalid item label")
        self.assertTrue(all(set(gap["ports"]) == {"mods/demo"} for gap in report["gaps"]))
        # Split a release pair across two reader batches.
        with patch("port_native.MAX_BATCH", 2):
            packages, items, rows = port_trial.generate(entries, self.root / "trial")
        self.assertEqual(packages, ["trial-demo"])
        self.assertEqual(items["demo:cup"]["label"], "new cup")
        self.assertEqual(rows[1]["removed_or_unsupported"], ["demo:apple"])
        self.assertEqual(rows[1]["skipped"], demo["items"]["skipped"])

    def test_registration_output_limit_splits_batches_but_rejects_a_single_oversized_jar(self):
        one, two = Registrations(), Registrations()
        one.classes.extend(b"x")
        two.classes.extend(b"y")
        limit = ValueError("Oversized registration index")
        with patch("port_items.read_classes", side_effect=[limit, ["A\tfoo\t()V"], ["B\tfoo\t()V"], limit]):
            self.assertEqual(list(method_groups([one, two])), [{("A", "foo", "()V"): []}, {("B", "foo", "()V"): []}])
            with self.assertRaisesRegex(ValueError, "Oversized registration index"):
                one.methods()

    def test_meat_bowl_and_vanilla_effects_keep_release_behavior(self):
        sources = dict(SOURCES)
        food = "net/minecraft/world/food/FoodProperties"
        sources[food] = sources[food].replace("public Builder fast()", """
            public Builder meat() { return this; }
            public Builder effect(java.util.function.Supplier<net.minecraft.world.effect.MobEffectInstance> effect,
                                  float chance) { return this; }
            public Builder fast()""")
        sources.update({
            "net/minecraft/world/effect/MobEffect": "public class MobEffect {}",
            "net/minecraft/world/effect/MobEffects": """
                public class MobEffects { public static final MobEffect HUNGER = new MobEffect(); }
            """,
            "net/minecraft/world/effect/MobEffectInstance": """
                public class MobEffectInstance {
                    public MobEffectInstance(MobEffect effect, int duration, int amplifier, boolean ambient,
                                             boolean visible) {}
                }
            """,
            "net/minecraft/world/item/BowlFoodItem": """
                public class BowlFoodItem extends Item { public BowlFoodItem(Properties p) { super(p); } }
            """,
            "demo/Stews": """
                import net.minecraft.world.item.*;
                import net.minecraft.world.food.FoodProperties;
                import net.minecraft.world.effect.*;
                public class Stews {
                    static final MobEffect HUNGER = new MobEffect();
                    static final FoodProperties STEW = new FoodProperties.Builder().nutrition(5)
                        .saturationModifier(0.4f).meat()
                        .effect(() -> new MobEffectInstance(MobEffects.HUNGER, 250, 2, false, false), 0.3f).build();
                    static final FoodProperties CUSTOM = new FoodProperties.Builder().nutrition(3)
                        .saturationModifier(0.4f)
                        .effect(() -> new MobEffectInstance(HUNGER, 250, 2, false, false), 1f).build();
                    static {
                        Init.helper("stew", () -> new BowlFoodItem(new Item.Properties().food(STEW).stacksTo(1)));
                        Init.helper("soup", () -> new Item(new Item.Properties().food(CUSTOM)));
                        Init.helper("stack", () -> new BowlFoodItem(new Item.Properties().food(STEW)));
                    }
                }
            """,
        })
        self.compile_fixture(sources)
        jar = self.root / "stews.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in self.root.rglob("*.class"):
                release.write(path, path.relative_to(self.root).as_posix())
            keys = ["stew", "soup", "stack"]
            for key in keys:
                release.writestr(f"assets/demo/models/item/{key}.json", "{}")
            release.writestr("assets/demo/lang/en_us.json", json.dumps({f"item.demo.{key}": key for key in keys}))
        release, items, skipped = port_native.extract(jar, ["demo:stew", "demo:soup", "demo:stack"])
        self.assertEqual(set(items), {"demo:stew"})
        self.assertEqual(skipped["demo:soup"], "unresolved food properties")
        self.assertEqual(skipped["demo:stack"], "custom bowl food")
        components = items["demo:stew"]["components"]
        self.assertEqual(components["minecraft:use_remainder"], {"id": "minecraft:bowl", "count": 1})
        action, = components["minecraft:consumable"]["on_consume_effects"]
        self.assertEqual(action["probability"], 0.3)
        self.assertEqual(action["effects"], [dict(id="minecraft:hunger", duration=250, amplifier=2,
                                                  ambient=False, show_particles=False, show_icon=False)])
        files = port_native.outputs(self.root, release, items, False)
        self.assertEqual(json.loads(files[self.root / "resources/data/minecraft/tags/item/meat.json"]),
                         {"values": ["demo:stew"]})
        script = port_native.scenario(["demo"], items, eat=True).decode()
        self.assertIn("clear tester #minecraft:meat 0", script)
        self.assertIn('id:"minecraft:bowl",count:1', script)
        self.assertNotIn("active_effects", script)

    def test_dependency_effects_require_an_exact_unshadowed_registration(self):
        food = "net/minecraft/world/food/FoodProperties"
        sources = {
            ITEM: SOURCES[ITEM], "net/minecraft/world/item/Rarity": SOURCES["net/minecraft/world/item/Rarity"],
            food: SOURCES[food].replace("public Builder fast()", """
                public Builder effect(java.util.function.Supplier<net.minecraft.world.effect.MobEffectInstance> effect,
                                      float chance) { return this; }
                public Builder fast()"""),
            "net/minecraft/core/Holder": "public interface Holder {}",
            "net/minecraft/resources/ResourceKey": "public class ResourceKey {}",
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                public class Registries { public static final ResourceKey MOB_EFFECT = null, ITEM = null; }
            """,
            NEO: """
                import net.minecraft.resources.ResourceKey;
                public class DeferredRegister {
                    public static DeferredRegister create(ResourceKey key, String id) { throw new AssertionError(); }
                    public <T> DeferredHolder register(String key, java.util.function.Supplier<T> factory) {
                        throw new AssertionError();
                    }
                }
            """,
            NEO.replace("DeferredRegister", "DeferredHolder"):
                "public class DeferredHolder implements net.minecraft.core.Holder {}",
            "net/minecraft/world/effect/MobEffectInstance": """
                public class MobEffectInstance {
                    public MobEffectInstance(net.minecraft.core.Holder h, int duration) {}
                }
            """,
            "base/Buffs": """
                import net.minecraft.core.registries.Registries;
                import net.neoforged.neoforge.registries.DeferredRegister;
                public class Buffs {
                    static final DeferredRegister REG = DeferredRegister.create(Registries.MOB_EFFECT, "base");
                    public static final net.minecraft.core.Holder HUNGER = REG.register("warm", Warm::new);
                }
                class Warm {}
            """,
            "demo/Foods": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.world.food.FoodProperties;
                import net.minecraft.world.item.Item;
                import net.minecraft.world.effect.MobEffectInstance;
                import net.neoforged.neoforge.registries.DeferredRegister;
                public class Foods {
                    static final DeferredRegister REG = DeferredRegister.create(Registries.ITEM, "demo");
                    static final FoodProperties STEW = new FoodProperties.Builder().nutrition(3)
                        .saturationModifier(0.4f).effect(() -> new MobEffectInstance(base.Buffs.HUNGER, 250), 1f).build();
                    static { REG.register("stew", () -> new Item(new Item.Properties().food(STEW))); }
                }
            """,
        }
        sources["base/Other"] = sources["base/Buffs"].replace("Buffs", "Other").replace(
            "MOB_EFFECT", "ITEM").replace("class Warm {}", "")
        self.compile_fixture(sources)
        provider, jar = self.root / "buffs.jar", self.root / "foods.jar"
        with zipfile.ZipFile(provider, "w") as release:
            release.writestr("META-INF/neoforge.mods.toml", '[[mods]]\nmodId="base"')
            for path in (self.root / "base").glob("*.class"):
                release.write(path, f"base/{path.name}")
        with zipfile.ZipFile(jar, "w") as release:
            release.write(self.root / "demo/Foods.class", "demo/Foods.class")
            release.writestr("assets/demo/models/item/stew.json", "{}")
            release.writestr("assets/demo/lang/en_us.json", '{"item.demo.stew":"Stew"}')
        native = [self.root / "base.mmc"]
        with self.assertRaisesRegex(ValueError, "matching native"):
            port_effects.providers([provider], [])
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            port_effects.providers([provider, provider], native)
        providers = port_effects.providers([provider], native)
        self.assertEqual(list(providers), [("base/Buffs", "HUNGER", "Lnet/minecraft/core/Holder;")])
        # Model a file substitution at this exact boundary using only owned
        # fixture bytes; no live race or class execution is involved.
        stale = self.root / "stale-provider.jar"
        with zipfile.ZipFile(provider) as original, zipfile.ZipFile(stale, "w") as out:
            for member in original.infolist():
                raw = (b'[[mods]]\nmodId="other"' if member.filename == "META-INF/neoforge.mods.toml"
                       else original.read(member))
                out.writestr(member.filename, raw)
        stale_digest = hashlib.sha256(stale.read_bytes()).hexdigest()
        with self.assertRaisesRegex(ValueError, "matching native"):
            port_effects.providers([stale], native)
        verified_receipts = []

        def replace_after_verified(path, *args, **kwargs):
            self.assertEqual(path, stale)
            snapshot = Release(path, *args, **kwargs)
            verified_receipts.append(snapshot.sha256)
            path.write_bytes(provider.read_bytes())
            return snapshot

        with patch.object(port_effects, "Release", side_effect=replace_after_verified):
            with self.assertRaisesRegex(ValueError, "metadata bytes changed since release analysis"):
                port_effects.providers([stale], native)
        self.assertEqual(verified_receipts, [stale_digest])
        self.assertEqual(stale.read_bytes(), provider.read_bytes())
        entries = [dict(jar=str(jar))]
        (_, _, plain, _), = port_native.release_pairs(entries, ("items",))
        self.assertIn("demo:stew", plain["items"][1])
        (entry, _, linked, _), = port_native.release_pairs(entries, ("items",), providers=providers)
        self.assertEqual(linked["items"][1], {})
        self.assertEqual(entry["effect_providers"][0]["sha256"], Release(provider).sha256)
        script = port_native.scenario(["demo"], linked["items"][0], eat=True).decode()
        self.assertIn('active_effects[{id:"base:warm"}]', script)

        def with_versioned(source, name, versions):
            candidate = self.root / name
            candidate.write_bytes(source.read_bytes())
            with zipfile.ZipFile(candidate, "a") as release:
                for version, owner in versions:
                    release.write(self.root / f"{owner}.class", f"META-INF/versions/{version}/{owner}.class")
            return candidate

        def linked_item(consumer, chosen):
            (entry, _, items, _), = port_native.release_pairs(
                [dict(jar=str(consumer))], ("items",), providers=chosen)
            return entry, items["items"]

        key, = providers
        # The registrar and direct constructor are exact base-only evidence.
        # Numeric directory copies conservatively shadow even identical bytes.
        for version, owner in (("21", "base/Buffs"), ("21", "base/Warm"), ("01", "base/Warm")):
            name = owner.rsplit("/", 1)[-1]
            with self.subTest(version=version, owner=owner):
                provider_shadow = with_versioned(provider, f"provider-{version}-{name}.jar", [(version, owner)])
                chosen = port_effects.providers([provider_shadow], native)
                self.assertNotIn(key, chosen)
                entry, items = linked_item(jar, chosen)
                self.assertIn("demo:stew", items[1])
                self.assertNotIn("effect_providers", entry)

                consumer_shadow = with_versioned(jar, f"consumer-{version}-{name}.jar", [(version, owner)])
                self.assertEqual(port_effects.bindings(providers, Release(consumer_shadow)), {})
                entry, items = linked_item(consumer_shadow, providers)
                self.assertIn("demo:stew", items[1])
                self.assertNotIn("effect_providers", entry)

        unrelated = [("21", "base/Other"), ("review", "base/Buffs"), ("21x", "base/Warm")]
        clean_provider = with_versioned(provider, "unrelated-provider.jar", unrelated)
        chosen = port_effects.providers([clean_provider], native)
        self.assertEqual(dict(chosen), {key: providers[key] | {"sha256": Release(clean_provider).sha256}})
        clean_consumer = with_versioned(jar, "unrelated-consumer.jar", unrelated)
        self.assertEqual(port_effects.bindings(chosen, Release(clean_consumer)), {key: "base:warm"})
        entry, items = linked_item(clean_consumer, chosen)
        self.assertEqual(items, linked["items"])
        self.assertEqual(entry["effect_providers"], list(chosen.values()))

        with zipfile.ZipFile(jar, "a") as release:
            release.write(self.root / "base/Buffs.class", "base/Buffs.class")
        (entry, _, shadow, _), = port_native.release_pairs(entries, ("items",), providers=providers)
        self.assertIn("demo:stew", shadow["items"][1])
        self.assertNotIn("effect_providers", entry)

    def test_known_food_field_owner_shadow_is_not_a_native_item_receipt(self):
        food = "net/minecraft/world/food/FoodProperties"
        sources = {key: SOURCES[key] for key in (ITEM, food, NEO, "net/minecraft/world/item/Rarity",
                                                   "net/minecraft/core/registries/Registries")}
        sources.update({
            "demo/FoodFields": """import net.minecraft.world.food.FoodProperties;
public class FoodFields {
    static final FoodProperties MEAL = new FoodProperties.Builder().nutrition(3).saturationModifier(0.4f).build();
}""",
            "demo/OtherFields": """import net.minecraft.world.food.FoodProperties;
public class OtherFields {
    static final FoodProperties MEAL = new FoodProperties.Builder().nutrition(5).saturationModifier(0.4f).build();
}""",
            "demo/Unused": "class Unused {}",
            "demo/ItemRegistry": """import net.minecraft.core.registries.Registries;
import net.minecraft.world.food.FoodProperties;
import net.minecraft.world.item.Item;
import net.neoforged.neoforge.registries.DeferredRegister;
public class ItemRegistry {
    static final DeferredRegister ROOT = DeferredRegister.create(Registries.ITEM, "demo");
    static {
        ROOT.register("selected", () -> new Item(new Item.Properties().food(FoodFields.MEAL)));
        ROOT.register("sibling", () -> new Item(new Item.Properties().food(OtherFields.MEAL)));
        ROOT.register("inline", () -> new Item(new Item.Properties().food(
            new FoodProperties.Builder().nutrition(2).saturationModifier(0.5f).build())));
        ROOT.register("plain", () -> new Item(new Item.Properties()));
        ROOT.register("unsupported", () -> new Item(new Item.Properties().food(FoodFields.MEAL).unknown()));
        ROOT.register("missing", () -> new Item(new Item.Properties().food(FoodFields.MEAL)));
    }
}""",
        })
        self.compile_fixture(sources)
        names = ("selected", "sibling", "inline", "plain", "unsupported", "missing")
        requested = ["demo:" + name for name in names]
        jar = self.root / "food-owner.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in (self.root / "demo").glob("*.class"):
                release.write(path, "demo/" + path.name)
            release.writestr("assets/demo/lang/en_us.json", json.dumps({
                f"item.demo.{name}": name for name in names if name != "missing"}))
            for name in names:
                release.writestr(f"assets/demo/models/item/{name}.json", "{}")

        _, items, skipped = port_native.extract(jar, requested)
        self.assertEqual(set(items), {"demo:selected", "demo:sibling", "demo:inline", "demo:plain"})
        self.assertEqual(items["demo:selected"]["components"]["minecraft:food"]["nutrition"], 3)
        self.assertEqual(items["demo:sibling"]["components"]["minecraft:food"]["nutrition"], 5)
        self.assertEqual(items["demo:inline"]["components"]["minecraft:food"]["nutrition"], 2)
        self.assertEqual(skipped, {"demo:unsupported": "custom property chain",
                                   "demo:missing": "missing or invalid item label"})
        previous = port_native.module({k: v for k, v in items.items() if k != "demo:selected"})

        with zipfile.ZipFile(jar, "a") as release:
            for version, name in (("21", "Unused"), ("review", "FoodFields"), ("21x", "OtherFields")):
                release.write(self.root / f"demo/{name}.class", f"META-INF/versions/{version}/demo/{name}.class")
        _, same, same_skipped = port_native.extract(jar, requested)
        self.assertEqual((same, same_skipped), (items, skipped))

        self.compile_fixture({"demo/FoodFields": "class FoodFields {}"})
        with zipfile.ZipFile(jar, "a") as release:
            release.write(self.root / "demo/FoodFields.class", "META-INF/versions/21/demo/FoodFields.class")
        _, selected, review = port_native.extract(jar, requested)
        self.assertEqual(selected, {k: v for k, v in items.items() if k != "demo:selected"})
        self.assertEqual(review, skipped | {
            "demo:selected": f"versioned shadow of direct food field: demo/FoodFields.MEAL:L{food};"})
        self.assertEqual(port_native.module(selected), previous)

        (_, _, report, _), = port_native.release_pairs([dict(jar=str(jar))], ("items",))
        self.assertEqual(report["items"], (selected, review))
        with zipfile.ZipFile(jar, "a") as release:
            release.write(self.root / "demo/ItemRegistry.class", "META-INF/versions/21/demo/ItemRegistry.class")
        _, _, both = port_native.extract(jar, requested)
        self.assertIn("versioned shadow of direct item callable", both["demo:selected"])
        self.assertEqual(both["demo:missing"], skipped["demo:missing"])

    def test_shared_meal_factories_return_the_right_container_twice(self):
        sources = dict(SOURCES)
        sources.update({
            "net/minecraft/world/item/Items": "public class Items { public static Item BOWL, TURTLE_SCUTE, OTHER; }",
            "vectorwing/farmersdelight/common/item/ConsumableItem": """
                import net.minecraft.world.item.Item;
                public class ConsumableItem extends Item {
                    public ConsumableItem(Properties p) { super(p); }
                    public ConsumableItem(Properties p, boolean effects) { super(p); }
                    public ConsumableItem(Properties p, boolean effects, boolean custom) { super(p); }
                }
            """,
            "demo/Meals": """
                import net.minecraft.world.item.*;
                import vectorwing.farmersdelight.common.item.ConsumableItem;
                public class Meals {
                    static class Special extends ConsumableItem { Special(Item.Properties p) { super(p); } }
                    static Item.Properties base() { return new Item.Properties().stacksTo(16); }
                    static Item.Properties bowl() { return base().craftRemainder(Items.BOWL); }
                    static {
                        Init.helper("salad", () -> new ConsumableItem(bowl().food(Init.FOOD), true, false));
                        Init.helper("stew", () -> new ConsumableItem(
                            base().food(Init.FOOD).craftRemainder(Items.TURTLE_SCUTE), false));
                        Init.helper("other", () -> new ConsumableItem(base().food(Init.FOOD).craftRemainder(Items.OTHER)));
                        Init.helper("risky", () -> new Special(bowl().food(Init.FOOD)));
                        Init.helper("plain", () -> new Item(bowl().food(Init.FOOD)));
                        Init.helper("custom_tip", () -> new ConsumableItem(bowl().food(Init.FOOD), true, true));
                        Init.helper("empty", () -> new ConsumableItem(bowl()));
                    }
                }
            """,
        })
        self.compile_fixture(sources)
        names = ["salad", "stew", "other", "risky", "plain", "custom_tip", "empty"]
        jar = self.root / "meals.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in self.root.rglob("*.class"):
                release.write(path, path.relative_to(self.root).as_posix())
            for key in names:
                release.writestr(f"assets/demo/models/item/{key}.json", "{}")
            release.writestr("assets/demo/lang/en_us.json", json.dumps({f"item.demo.{key}": key for key in names}))
        _, items, skipped = port_native.extract(jar, ["demo:" + key for key in names])
        self.assertEqual(set(items), {"demo:salad", "demo:stew", "demo:plain"})
        self.assertEqual(set(skipped), {"demo:other", "demo:risky", "demo:custom_tip", "demo:empty"})
        self.assertEqual(skipped["demo:empty"], "non-food consumable")
        self.assertEqual(items["demo:salad"]["crafting_remainder"], "minecraft:bowl")
        self.assertEqual(items["demo:plain"]["crafting_remainder"], "minecraft:bowl")
        self.assertNotIn("minecraft:use_remainder", items["demo:plain"]["components"])
        components = items["demo:stew"]["components"]
        self.assertEqual(components["minecraft:max_stack_size"], 16)
        self.assertEqual(components["minecraft:use_remainder"], {"id": "minecraft:turtle_scute", "count": 1})
        self.assertIn('("demo:stew", "minecraft:turtle_scute")', port_native.module(items).decode())
        script = port_native.scenario(["demo"], items, eat=True).decode()
        self.assertEqual(script.split("cmd tick rate 100\n", 1)[1].count("bot use-item main"), 5)
        self.assertIn("Found 2 matching item && clear tester minecraft:turtle_scute 0", script)

    def test_paired_block_helper_uses_constructor_even_with_one_model(self):
        self.compile_fixture({
            "net/minecraft/core/registries/Registries": SOURCES["net/minecraft/core/registries/Registries"],
            "net/minecraft/world/food/FoodProperties": SOURCES["net/minecraft/world/food/FoodProperties"],
            "net/minecraft/world/item/Item": SOURCES["net/minecraft/world/item/Item"],
            "net/minecraft/world/item/Rarity": SOURCES["net/minecraft/world/item/Rarity"],
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister {
                    public static DeferredRegister create(Object kind, String id) { throw new AssertionError(); }
                    public <T> Supplier<T> register(String id, Supplier<T> f) { throw new AssertionError(); }
                    public static Blocks createBlocks(String id) { throw new AssertionError(); }
                    public static class Blocks {
                        public <T> DeferredBlock<T> register(String id, Supplier<T> f) { throw new AssertionError(); }
                    }
                }
            """,
            "net/neoforged/neoforge/registries/DeferredBlock": """
                public class DeferredBlock<T> { public T get() { throw new AssertionError(); } }
            """,
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties ofFullCopy(BlockBehaviour b) { return new Properties(); }
                        public Properties strength(float value) { return this; }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/block/RotatedPillarBlock": """
                public class RotatedPillarBlock extends Block { public RotatedPillarBlock(Properties p) { super(p); } }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block STONE; }",
            "net/minecraft/world/item/BlockItem": """
                public class BlockItem extends Item {
                    public BlockItem(net.minecraft.world.level.block.Block block, Properties p) { super(p); }
                }
            """,
            "demo/Family": """
                import java.util.function.*;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.neoforged.neoforge.registries.*;
                public class Family {
                    static final DeferredRegister ITEMS = DeferredRegister.create(Registries.ITEM, "demo");
                    static final DeferredRegister.Blocks BLOCKS = DeferredRegister.createBlocks("demo");
                    static DeferredBlock<Block> add(String id, Supplier<Block> supplier,
                                                  Function<DeferredBlock<Block>, Supplier<BlockItem>> item) {
                        DeferredBlock<Block> h = BLOCKS.register(id, supplier);
                        ITEMS.register(id, item.apply(h));
                        return h;
                    }
                    static DeferredBlock<Block> pair(String id, Supplier<Block> f) {
                        return add(id, f, Family::item);
                    }
                    static Supplier<BlockItem> item(DeferredBlock<Block> h) {
                        return () -> {
                            DeferredBlock<Block> b = java.util.Objects.requireNonNull(h);
                            if (b == CUSTOM || b == SPECIAL) return new BlockItem(b.get(), new Item.Properties().stacksTo(8));
                            return new BlockItem(b.get(), new Item.Properties());
                        };
                    }
                    static final DeferredBlock<Block> CUSTOM = pair("custom", () -> new Block(Properties.ofFullCopy(Blocks.STONE)));
                    static final DeferredBlock<Block> SPECIAL = pair("special", () -> new Block(Properties.ofFullCopy(Blocks.STONE)));
                    static final DeferredBlock<Block> COPY = pair("copy",
                        () -> new Block(Properties.ofFullCopy(CUSTOM.get()).strength(1.75f)));
                    static DeferredBlock<Block> mutable = pair("mutable", () -> new Block(Properties.ofFullCopy(Blocks.STONE)));
                }
            """,
            "demo/Rocks": """
                import java.util.function.Supplier;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.neoforged.neoforge.registries.DeferredRegister;
                public class Rocks {
                    static final DeferredRegister ITEMS = DeferredRegister.create(Registries.ITEM, "demo");
                    static final DeferredRegister BLOCKS = DeferredRegister.create(Registries.BLOCK, "demo");
                    static Supplier<Item> pair(String id, Supplier<Block> h) {
                        return ITEMS.register(id, () -> new BlockItem(h.get(), new Item.Properties()));
                    }
                    static Supplier<Block> both(String id, Supplier<Block> f) {
                        Supplier<Block> b = BLOCKS.register(id, f);
                        pair(id, b);
                        return b;
                    }
                    static final Supplier<Block> A = both("pillar",
                        () -> new RotatedPillarBlock(Properties.ofFullCopy(Blocks.STONE).strength(2.5f)));
                    static final Supplier<Block> B = BLOCKS.register("other", () -> new Block(Properties.ofFullCopy(Blocks.STONE)));
                    static final Supplier<Item> WRONG = ITEMS.register("other", () -> new BlockItem(A.get(), new Item.Properties()));
                }
            """,
        })
        jar = self.root / "blocks.jar"
        with zipfile.ZipFile(jar, "w") as release:
            for path in self.root.rglob("*.class"):
                release.write(path, path.relative_to(self.root).as_posix())
            release.writestr("assets/demo/lang/en_us.json", '{"block.demo.pillar":"Pillar","block.demo.copy":"Copy"}')
            release.writestr("assets/demo/blockstates/copy.json", '{"variants":{"":{"model":"demo:block/pillar"}}}')
            release.writestr("assets/demo/models/item/copy.json", "{}")
            release.writestr("data/demo/loot_tables/blocks/copy.json", json.dumps({
                "type": "minecraft:block", "pools": [{"rolls": 1, "entries": [
                    {"type": "minecraft:item", "name": "demo:copy"}]}]}))
            release.writestr("assets/demo/blockstates/pillar.json", '{"variants":{"":{"model":"demo:block/pillar"}}}')
            release.writestr("assets/demo/models/block/pillar.json", "{}")
            release.writestr("assets/demo/models/item/pillar.json", "{}")
            release.writestr("data/demo/loot_tables/blocks/pillar.json", json.dumps({
                "type": "minecraft:block", "pools": [{"rolls": 1, "entries": [
                    {"type": "minecraft:item", "name": "demo:pillar"}]}]}))
            release.writestr("data/minecraft/tags/blocks/mineable/pickaxe.json",
                             '{"values":["demo:other","demo:pillar"]}')
        stone = dict(template="minecraft:stone", hardness=1.5, resistance=6, tool=True, sound="minecraft:stone")
        with patch("port_blocks.templates", return_value=({"STONE": stone}, {})):
            release, blocks, other = port_native.extract(jar, [], blocks=True)
        for key in ("demo:other", "demo:custom", "demo:special", "demo:mutable"):
            self.assertEqual(other[key], "no matching plain block item")
        self.assertEqual(set(blocks), {"demo:pillar", "demo:copy"})
        self.assertEqual(blocks["demo:copy"]["hardness"], 1.75)
        block = blocks["demo:pillar"]
        self.assertEqual((block["hardness"], block["resistance"]), (2.5, 2.5))
        self.assertEqual([v[0] for v in block["variants"]], ["axis=y", "axis=x", "axis=z"])
        scenario = port_native.scenario(["demo"], blocks, blocks=True).decode()
        self.assertIn("demo:pillar[axis=x]", scenario.split("stop\nstart\n")[1])
        files = port_native.outputs(self.root / "demo", release, blocks, True)
        tag = self.root / "demo/resources/data/minecraft/tags/block/mineable/pickaxe.json"
        self.assertEqual(json.loads(files[tag]), {"values": ["demo:pillar"]})

    def test_block_updates_protect_loot_and_retired_mining_tags(self):
        port = self.root / "rocks"
        key = "demo:rocks"
        block = dict(template="minecraft:stone", hardness=1.5, resistance=6, tool=True, sound="minecraft:stone",
                     label="Rocks", kind="cube", variants=[["", "demo:block/rocks", 0, 0]])
        tag = "minecraft/tags/block/mineable/pickaxe.json"
        loot = "demo/loot_table/blocks/rocks.json"
        base = SimpleNamespace(data={tag: ({"values": [key]}, b""), loot: ({}, b"{}")}, issues={})
        previous = port_native.outputs(port, base, {key: block}, True)
        port_native.write_files(previous)
        args = SimpleNamespace(port=port, write=True, against="old.jar", blocks=True, select=[])
        with patch("port_native.extract", return_value=(base, {key: block}, {})):
            no_tag = SimpleNamespace(data={loot: base.data[loot]}, issues={})
            with self.assertRaisesRegex(ValueError, "refusing to retire"):
                port_native.pending(args, no_tag, {key: block})
            changed = {key: dict(block, hardness=2)}
            target = port / "resources/data" / loot
            target.write_text('{"edited": true}')
            with self.assertRaisesRegex(ValueError, "edited"):
                port_native.pending(args, base, changed)
            self.assertEqual(json.loads(target.read_text()), {"edited": True})
            target.write_bytes(previous[target])
            pending = port_native.pending(args, base, changed)
            self.assertEqual(set(pending), {port / "src/release_blocks.rs"})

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

    def test_method_delta_ignores_debug_and_pool_order_but_keeps_behavior_and_metadata(self):
        (self.root / "Cargo.toml").touch()

        def release(version):
            self.compile_fixture({
                "demo/Example": f"""
                    public class Example {{
                        String {'newName' if version == 2 else 'oldName'}() {{ return "day {version}"; }}
                        String stable() {{ return "bee"; }}
                        String message(int n) {{ return "count {version} = " + n; }}
                        int limit(int n) {{ return n > {version} ? n : 0; }}
                        {'@Deprecated' if version == 2 else ''} void tick() {{}}
                    }}
                """,
                "demo/Fields": f"class Fields {{ static final int SIZE = {version}; }}",
                "demo/Lines": "\n" * version + "class Lines { int value() { return 3; } }",
            })
            path = self.root / f"v{version}.jar"
            with zipfile.ZipFile(path, "w") as jar:
                for item in self.root.rglob("*.class"):
                    jar.write(item, item.relative_to(self.root).as_posix())
                jar.writestr("broken.class", bytes(version))
                jar.writestr(f"only{version}.class", b"opaque")
            return str(path)

        old, new = release(1), release(2)
        pair = dict(port=str(self.root), against=old, jar=new)
        report = port_batch.scan([pair, dict(port=str(self.root), jar=old)], set(), methods=True)
        a, b = report["releases"]
        self.assertNotIn("methods", b)
        self.assertEqual(len(a["methods"]), a["entries"]["class"])
        rows = a["methods"]
        self.assertEqual(rows["broken.class"]["status"], "review")
        self.assertEqual(rows["only1.class"]["status"], "removed")
        self.assertEqual(rows["only2.class"]["status"], "added")
        self.assertEqual(rows["demo/Lines.class"]["status"], "normalized")
        self.assertTrue(rows["demo/Fields.class"]["metadata"])
        self.assertEqual(rows["demo/Fields.class"]["changed"], [])
        methods = rows["demo/Example.class"]
        self.assertEqual(methods["added"], ["newName()Ljava/lang/String;"])
        self.assertEqual(methods["removed"], ["oldName()Ljava/lang/String;"])
        self.assertEqual(methods["changed"], ["limit(I)I", "message(I)Ljava/lang/String;", "tick()V"])
        self.assertEqual(methods["unchanged"], 2)

    def test_repeated_lang_keys_refuse_only_conflicting_labels(self):
        # Shape of ReadRegistrations rows for ITEMS.registerItem(id, Item::new) after createItems("demo").
        items = ("demo/Init", "ITEMS", f"L{NEO}$Items;")
        code = [("STRING", "demo"), ("INVOKESTATIC", NEO, "createItems", f"(Ljava/lang/String;)L{NEO}$Items;"),
                ("PUTSTATIC", *items)]
        for key in ("ingot", "dust", "gem"):
            code += [("GETSTATIC", *items), ("STRING", key), ("FACTORY", ITEM, "<init>", f"(L{PROPS};)V"),
                     ("INVOKEVIRTUAL", f"{NEO}$Items", "registerItem",
                      f"(Ljava/lang/String;Ljava/util/function/Function;)L{NEO.rpartition('/')[0]}/DeferredItem;"),
                     ("POP",)]
        jar = self.root / "repeats.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("assets/demo/lang/en_us.json", '{"_comment": "Items", "item.demo.ingot": "Ingot",'
                             ' "item.demo.dust": "Dust", "item.demo.dust": "Dust", "item.demo.gem": "Gem",'
                             ' "_comment": "Blocks", "item.demo.gem": "Jewel"}')
            for key in ("ingot", "dust", "gem"):
                release.writestr(f"assets/demo/models/item/{key}.json", "{}")
        reg = Registrations()
        Release(jar, reg)
        generated, skipped = analyze(reg, {("demo/Init", "<clinit>", "()V"): code})
        self.assertEqual({key: item["label"] for key, item in generated.items()},
                         {"demo:ingot": "Ingot", "demo:dust": "Dust"})
        self.assertEqual(skipped, {"demo:gem": "ambiguous item label"})
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("assets/demo/lang/en_us.json", '{"item.demo.ingot": ')
        with self.assertRaisesRegex(ValueError, r"en_us\.json: Expecting value"):
            Release(jar, Registrations())

    def test_direct_item_callable_shadow_refuses_only_selected_base_bodies(self):
        r = port_registrate
        init = "demo/Init"
        supplier = ("demo/Supplier", "make", f"()L{ITEM};")
        modifier = ("demo/Modifier", "adjust", f"(L{PROPS};)L{PROPS};")
        items = (init, "ITEMS", f"L{NEO}$Items;")
        registrate = (init, "REG", f"L{r.REGISTRATE};")
        code = [
            ("STRING", "demo"), ("INVOKESTATIC", NEO, "createItems", f"(Ljava/lang/String;)L{NEO}$Items;"),
            ("PUTSTATIC", *items), ("GETSTATIC", *items), ("STRING", "supplied"), ("SUPPLIER", *supplier),
            ("INVOKEVIRTUAL", f"{NEO}$Items", "register",
             f"(Ljava/lang/String;Ljava/util/function/Supplier;)L{NEO.rpartition('/')[0]}/DeferredItem;"), ("POP",),
            ("GETSTATIC", *items), ("STRING", "unlabeled"), ("SUPPLIER", *supplier),
            ("INVOKEVIRTUAL", f"{NEO}$Items", "register",
             f"(Ljava/lang/String;Ljava/util/function/Supplier;)L{NEO.rpartition('/')[0]}/DeferredItem;"), ("POP",),
            ("GETSTATIC", *items), ("STRING", "plain"),
            ("INVOKEVIRTUAL", f"{NEO}$Items", "registerSimpleItem",
             f"(Ljava/lang/String;)L{NEO.rpartition('/')[0]}/DeferredItem;"), ("POP",),
            ("STRING", "demo"), ("INVOKESTATIC", r.REGISTRATE, "create",
                                 f"(Ljava/lang/String;)L{r.REGISTRATE};"),
            ("PUTSTATIC", *registrate),
            ("GETSTATIC", *registrate), ("STRING", "modified"), ("FACTORY", ITEM, "<init>", f"(L{PROPS};)V"),
            r.ITEM, ("FACTORY", *modifier), r.PROPERTIES, r.REGISTER, ("POP",),
        ]
        methods = {
            (init, "<clinit>", "()V"): code,
            supplier: [("NEW", ITEM), ("DUP",), ("NEW", PROPS), ("DUP",),
                       ("INVOKESPECIAL", PROPS, "<init>", "()V"),
                       ("INVOKESPECIAL", ITEM, "<init>", f"(L{PROPS};)V"), ("ARETURN",)],
            modifier: [("ALOAD_0",), ("INT", "16"),
                       ("INVOKEVIRTUAL", PROPS, "stacksTo", f"(I)L{PROPS};"), ("ARETURN",)],
        }
        labels = {f"item.demo.{key}": key.title() for key in ("supplied", "plain", "modified")}
        reg = Registrations()
        reg.labels["demo"] = labels
        reg.models.update(f"demo:{key}" for key in ("supplied", "plain", "modified"))
        base = {("class", f"{owner}.class"): "base" for owner in (init, supplier[0], modifier[0])}

        def result(extra=()):
            return analyze(reg, methods, hashes=IndexedReleaseHashes(base | dict(extra)))

        supported, skipped = result()
        self.assertEqual((supported, skipped), analyze(reg, methods))
        self.assertEqual(set(supported), {"demo:supplied", "demo:plain", "demo:modified"})
        self.assertEqual(skipped, {"demo:unlabeled": "missing or invalid item label"})
        self.assertEqual(supported["demo:modified"]["components"], {"minecraft:max_stack_size": 16})
        self.assertEqual(supported["demo:supplied"]["factory"], list(supplier))
        self.assertEqual(supported["demo:modified"]["modifiers"], [list(modifier)])

        for path, kind in (
            ("META-INF/versions/21/demo/Init.class", "class"),  # registration owner not in scope
            (f"META-INF/versions/21/{ITEM}.class", "class"),  # bare constructor API is not a base callable body
            ("META-INF/versions/21/demo/Supplier$Nested.class", "class"),
            ("META-INF/versions/21/demo/Other.class", "class"),
            ("META-INF/versions/21x/demo/Supplier.class", "class"),
            ("META-INF/versions/21/demo/Supplier.class.bak", "class"),
            ("META-INF/versions/21/demo/Supplier.class", "other"),
        ):
            self.assertEqual(result([((kind, path), "shadow")]), (supported, skipped))

        for role, operand, key in (("supplier", supplier, "demo:supplied"),
                                   ("modifier", modifier, "demo:modified")):
            for version in ("9", "21", "01", "0"):
                with self.subTest(role=role, version=version):
                    chosen, review = result([(("class", f"META-INF/versions/{version}/{operand[0]}.class"), "shadow")])
                    self.assertEqual(chosen, {k: v for k, v in supported.items() if k != key})
                    self.assertEqual(set(review), {key, "demo:unlabeled"})
                    self.assertEqual(review["demo:unlabeled"], skipped["demo:unlabeled"])
                    self.assertIn(f"{role} {operand[0]}.{operand[1]}{operand[2]}", review[key])
        both = [(("class", f"META-INF/versions/21/{operand[0]}.class"), "shadow")
                for operand in (supplier, modifier)]
        chosen, review = result(both)
        self.assertEqual(chosen, {"demo:plain": supported["demo:plain"]})
        self.assertEqual(set(review), {"demo:supplied", "demo:modified", "demo:unlabeled"})
        self.assertEqual(review["demo:unlabeled"], skipped["demo:unlabeled"])

        # A disposable release supplies actual verified membership and label/model
        # metadata; only the method reader is substituted with the normalized fixture.
        # All three production item analysis routes must pass that index.
        jar = self.root / "direct-item-shadow.jar"
        def archive(shadow):
            with zipfile.ZipFile(jar, "w") as file:
                file.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
                for key in ("supplied", "plain", "modified"):
                    file.writestr(f"assets/demo/models/item/{key}.json", "{}")
                for _, path in base:
                    file.writestr(path, b"opaque fixture class")
                if shadow:
                    file.writestr(f"META-INF/versions/21/{supplier[0]}.class", b"opaque versioned fixture")
                file.writestr("data/demo/recipe/material.json", json.dumps({
                    "type": "minecraft:crafting_shapeless", "ingredients": ["demo:supplied"],
                    "result": {"id": "demo:output"}}))

        policy = self.root / "direct-item-materials.json"
        for shadow in (False, True):
            archive(shadow)
            policy.write_text(json.dumps({"demo": {"source_jar": jar.name,
                "source_sha256": hashlib.sha256(jar.read_bytes()).hexdigest(), "recipes": ["material"]}}))
            expected = result([(("class", f"META-INF/versions/21/{supplier[0]}.class"), "shadow")]) if shadow else (
                supported, skipped)
            with patch.object(Registrations, "methods", return_value=methods):
                release, chosen, review = port_native.extract(jar, [])
                self.assertEqual((chosen, review), expected)
                if shadow:
                    with self.assertRaisesRegex(ValueError, "no proven base Item ingredient"):
                        port_native.crafting_material_module(self.root, policy)
                else:
                    self.assertIn(b'"demo:supplied"', port_native.crafting_material_module(self.root, policy))
            with patch.object(port_native, "method_groups", return_value=iter([methods])):
                (_, rows), = list(port_native.analyze_many([jar], {"items"}))
                self.assertEqual(rows["items"], expected)

    def test_crafting_material_proof_requires_rectangular_ordinary_shape(self):
        value = {"type": "minecraft:crafting_shaped", "key": {
            "A": "demo:material", "B": {"item": "minecraft:stick"}, "C": "demo:unused"},
            "result": {"id": "demo:output"}}
        for pattern in (["AB"], ["AB", "A "], [" A ", " BB"]):
            with self.subTest(pattern=pattern):
                self.assertEqual(port_native.recipe_materials(dict(value, pattern=pattern)),
                                 {"demo:material", "minecraft:stick"})
        for pattern in (["AB", "A"], ["A", "BB"], ["AB", "B", "BB"]):
            with self.subTest(pattern=pattern):
                with self.assertRaisesRegex(ValueError, "invalid shaped matrix"):
                    port_native.recipe_materials(dict(value, pattern=pattern))
        self.assertEqual(port_native.recipe_materials({
            "type": "minecraft:crafting_shapeless", "ingredients": [
                "demo:material", {"item": "minecraft:stick"}, "#demo:tag"],
            "result": {"id": "demo:output"}}), {"demo:material", "minecraft:stick"})

    def test_ragged_material_recipe_refuses_existing_generated_module_write(self):
        jar = self.root / "material-shape.jar"
        port = self.root / "material-port"
        (port / "src").mkdir(parents=True)
        policy = self.root / "material-shape.json"
        output = port / port_native.CRAFT_MATERIALS
        items = ("demo/Init", "ITEMS", f"L{NEO}$Items;")
        methods = {("demo/Init", "<clinit>", "()V"): [
            ("STRING", "demo"), ("INVOKESTATIC", NEO, "createItems", f"(Ljava/lang/String;)L{NEO}$Items;"),
            ("PUTSTATIC", *items), ("GETSTATIC", *items), ("STRING", "material"),
            ("FACTORY", ITEM, "<init>", f"(L{PROPS};)V"),
            ("INVOKEVIRTUAL", f"{NEO}$Items", "registerItem",
             f"(Ljava/lang/String;Ljava/util/function/Function;)L{NEO.rpartition('/')[0]}/DeferredItem;"),
            ("POP",),
        ]}
        args = [str(self.root), "--crafting-materials", str(policy), "--port", str(port), "--write"]

        def fixture(pattern):
            with zipfile.ZipFile(jar, "w") as file:
                file.writestr("assets/demo/lang/en_us.json", '{"item.demo.material": "Material"}')
                file.writestr("assets/demo/models/item/material.json", "{}")
                file.writestr("data/demo/recipe/selected.json", json.dumps({
                    "type": "minecraft:crafting_shaped", "pattern": pattern,
                    "key": {"A": "demo:material", "B": "minecraft:stick"},
                    "result": {"id": "demo:output"}}))
            policy.write_text(json.dumps({"demo": {"source_jar": jar.name,
                "source_sha256": hashlib.sha256(jar.read_bytes()).hexdigest(), "recipes": ["selected"]}}))

        with patch.object(Registrations, "methods", return_value=methods):
            fixture(["AB", "A "])
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                self.assertEqual(port_native.main(args), 0)
            prior = output.read_bytes()
            self.assertIn(b'"demo:material"', prior)
            fixture(["AB", "A"])
            policy_prior = policy.read_bytes()
            jar_prior = jar.read_bytes()
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as errors:
                with self.assertRaises(SystemExit) as stopped:
                    port_native.main(args)
            self.assertEqual(stopped.exception.code, 2)
            self.assertIn("invalid shaped matrix", errors.getvalue())
            self.assertEqual(output.read_bytes(), prior)
            self.assertEqual(policy.read_bytes(), policy_prior)
            self.assertEqual(jar.read_bytes(), jar_prior)

    def test_no_matching_classes_need_no_jdk(self):
        with patch("port_classfile.subprocess.run") as launch:
            self.assertEqual(Registrations().methods(), {})
            (self.root / "Cargo.toml").touch()
            path = self.root / "data.jar"
            with zipfile.ZipFile(path, "w") as jar:
                jar.writestr("Demo.class", b"unchanged")
            pair = dict(port=str(self.root), jar=str(path), against=str(path))
            self.assertEqual(port_batch.scan([pair], set(), methods=True)["releases"][0]["methods"], {})
            rows = port_batch.native_report([pair])["releases"]
            self.assertEqual(rows[0]["blocks"]["added"], [])
            launch.assert_not_called()


if __name__ == "__main__":
    unittest.main()
