"""Compile stand-ins for Forge registries. The class reader never loads these classes."""

import json
import unittest
import zipfile
from types import SimpleNamespace
from unittest.mock import patch

import port_blocks
import port_materials
import port_native
from port_test_fixture import JavaFixture


class ForgeBlocks(JavaFixture):
    def test_only_the_selected_plain_item_and_constant_material_are_generated(self):
        self.compile_fixture({
            "net/minecraftforge/registries/RegistryObject": """
                public class RegistryObject<T> { public T get() { throw new AssertionError(); } }
            """,
            "net/minecraftforge/registries/ForgeRegistries": """
                public class ForgeRegistries { public static Object BLOCKS, ITEMS; }
            """,
            "net/minecraftforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(Object key, String ns) { throw new AssertionError(); }
                    public RegistryObject<T> register(String id, Supplier<T> f) { throw new AssertionError(); }
                }
            """,
            "net/minecraft/world/item/Item": """
                public class Item { public static class Properties {} }
            """,
            "net/minecraft/world/item/BlockItem": """
                public class BlockItem extends Item {
                    public BlockItem(net.minecraft.world.level.block.Block b, Properties p) {}
                }
            """,
            "net/minecraft/world/level/material/MapColor": "public class MapColor { public static MapColor f_283818_; }",
            "net/minecraft/world/level/block/state/BlockState": "public class BlockState { public boolean bright; }",
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                import net.minecraft.world.level.material.MapColor;
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties m_284310_() { return new Properties(); }
                        public static Properties ofFullCopy(BlockBehaviour b) { return new Properties(); }
                        public Properties m_284180_(MapColor m) { return this; }
                        public Properties strength(float f) { return this; }
                        public Properties lightLevel(java.util.function.ToIntFunction<BlockState> f) { return this; }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block GLOWSTONE; }",
            "demo/Lights": """
                import net.minecraft.world.level.block.state.BlockState;
                class Lights {
                    static int off(BlockState state) { return 0; }
                    static int variable(BlockState state) { return state.bright ? 15 : 0; }
                }
            """,
            "demo/Registry": """
                import java.util.function.Supplier;
                import net.minecraftforge.registries.*;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import static net.minecraft.world.level.material.MapColor.f_283818_;
                class Custom extends Block {
                    Custom(Properties p) { super(p.strength(5f)); }
                }
                class External { void reset() { Registry.external = 7f; } }
                class Registry {
                    static final DeferredRegister<Block> BLOCKS = DeferredRegister.create(ForgeRegistries.BLOCKS, "demo");
                    static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, "demo");
                    static float strength = 2.5f, mutable = 3f, external = 4f;
                    static final Properties LIGHT = Properties.m_284310_().m_284180_(f_283818_)
                            .strength(strength).lightLevel(s -> 15);
                    static final Properties SHARED = Properties.m_284310_().m_284180_(f_283818_).strength(1f);
                    static final Properties ALIASED = Properties.m_284310_().m_284180_(f_283818_).strength(1f);
                    static void reset() { mutable = 4f; SHARED.strength(8f); }
                    static Supplier<Item> choose(int flag, RegistryObject<Block> h) {
                        switch (flag) {
                            case 1: return () -> new Item();
                            case 100: return () -> new BlockItem(h.get(), new Item.Properties());
                            default: return () -> new BlockItem(h.get(), new Item.Properties());
                        }
                    }
                    static RegistryObject<Block> add(String id, Supplier<Block> supplier, int flag) {
                        RegistryObject<Block> h = BLOCKS.register(id, supplier);
                        ITEMS.register(id, choose(flag, h));
                        return h;
                    }
                    static RegistryObject<Block> pair(String id, Supplier<Block> supplier) {
                        return add(id, supplier, 0);
                    }
                    static {
                        pair("lamp", () -> new Block(LIGHT));
                        add("second", () -> new Block(LIGHT), 100);
                        add("special", () -> new Block(LIGHT), 1);
                        pair("off", () -> new Block(Properties.ofFullCopy(
                                net.minecraft.world.level.block.Blocks.GLOWSTONE).lightLevel(Lights::off)));
                        pair("variable", () -> new Block(Properties.m_284310_().m_284180_(f_283818_)
                                .strength(1f).lightLevel(Lights::variable)));
                        pair("shared", () -> new Block(SHARED));
                        pair("aliased", () -> new Block(ALIASED));
                        pair("modifier", () -> new Custom(ALIASED));
                        pair("mutable", () -> new Block(Properties.m_284310_().m_284180_(f_283818_).strength(mutable)));
                        pair("external", () -> new Block(Properties.m_284310_().m_284180_(f_283818_).strength(external)));
                    }
                }
            """,
        })
        path = self.root / "demo.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for entry in (self.root / "demo").glob("*.class"):
                jar.write(entry, "demo/" + entry.name)
            labels = {}
            for key in ("lamp", "off", "second", "special", "shared", "variable", "aliased", "mutable", "external"):
                labels["block.demo." + key] = key
                jar.writestr(f"assets/demo/models/item/{key}.json", "{}")
                jar.writestr(f"assets/demo/models/block/{key}.json", "{}")
                jar.writestr(f"assets/demo/blockstates/{key}.json",
                             json.dumps({"variants": {"": {"model": f"demo:block/{key}"}}}))
                pool = {"rolls": 1, "entries": [{"type": "minecraft:item", "name": "demo:" + key}]}
                jar.writestr(f"data/demo/loot_tables/blocks/{key}.json", json.dumps({"type": "minecraft:block", "pools": [pool]}))
            jar.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
        glow = dict(template="minecraft:glowstone", hardness=0.3, resistance=0.3, sound="minecraft:glass",
                    tool=False, emission=15)
        with (patch("port_blocks.templates", return_value=({"GLOWSTONE": glow}, {})),
              patch("port_blocks.colors", return_value={"COLOR_GRAY": "color_gray"})):
            _, result = next(port_native.analyze_many([path], ("blocks",)))
        blocks, skipped = result["blocks"]
        self.assertEqual(set(blocks), {"demo:lamp", "demo:second", "demo:off"})
        self.assertEqual(blocks["demo:off"]["emission"], 0)
        self.assertIn(b"emission: Some(0)", port_blocks.module({"demo:off": blocks["demo:off"]}))
        self.assertEqual(blocks["demo:lamp"]["hardness"], 2.5)
        self.assertEqual(blocks["demo:lamp"]["emission"], 15)
        self.assertEqual(skipped["demo:special"], "no matching plain block item")
        self.assertEqual(skipped["demo:shared"], "unresolved shared block properties")
        self.assertEqual(skipped["demo:aliased"], "unresolved shared block properties")
        for key in ("demo:variable", "demo:mutable", "demo:external"):
            self.assertIn(key, skipped)


class Materials(unittest.TestCase):
    def test_nested_mining_tags_and_unintended_inheritance(self):
        tag = "minecraft/tags/block/needs_iron_tool.json"
        data = {tag: ({"values": ["#demo:lamps"]}, b""),
                "demo/tags/block/lamps.json": ({"values": ["demo:lamp", "demo:other"]}, b"")}
        blocks = {"demo:lamp": dict(hardness=1, resistance=2, emission=15),
                  "demo:tile": dict(hardness=2, resistance=6)}
        for key in blocks:
            data[port_blocks.loot_path(key)] = ({}, b"{}")
        release = SimpleNamespace(data=data, issues={})
        self.assertEqual(json.loads(port_blocks.resources(release, blocks)[tag]), {"values": ["demo:lamp"]})
        lamp, tile = port_materials.collect(release, blocks)
        groups = [[lamp], [tile]]
        log = "  ok: port_materials 0 1 2 15 0100000\n  ok: port_materials 1 2 6 0 0100000\n"
        port_materials.apply_results(log, groups)
        self.assertEqual(lamp["status"], "matches")
        self.assertEqual(tile["differences"], ["needs_iron_tool"])
        with self.assertRaisesRegex(ValueError, "incomplete"):
            port_materials.apply_results("", groups)
        with self.assertRaisesRegex(ValueError, "invalid material"):
            port_materials.apply_results(log.replace("15 ", "16 "), groups)
        del data["demo/tags/block/lamps.json"]
        self.assertNotIn("needs_iron_tool", port_materials.collect(release, blocks)[0]["expected"])

    def test_conditional_child_preserves_direct_members_and_pack_tags_can_add_a_tier(self):
        tag = "minecraft/tags/block/needs_iron_tool.json"
        nested = "demo/tags/block/conditional.json"
        release = SimpleNamespace(data={
            tag: ({"values": ["demo:ore", "#demo:conditional"]}, b""),
            nested: ({"values": ["demo:ore"], "forge:conditions": [{}]}, b""),
        }, issues={})
        ids = {"demo:ore", "demo:tile"}
        self.assertEqual(port_blocks.mining_members(release, tag, ids), ({"demo:ore"}, False))
        release.issues[tag] = "unknown conditions"
        with self.assertRaisesRegex(ValueError, "check mining"):
            port_blocks.mining_members(release, tag, ids)
        selected = SimpleNamespace(data={tag: ({"values": ["#other:hard"]}, b"")}, issues={})
        extra = SimpleNamespace(data={"other/tags/block/hard.json": ({"values": ["demo:ore"]}, b"")}, issues={})
        checks = [dict(path=key, expected={"needs_iron_tool": False}) for key in sorted(ids)]
        port_materials.reconcile(checks, selected, [extra])
        self.assertEqual([c["expected"] for c in checks], [{"needs_iron_tool": True}, {"needs_iron_tool": False}])
