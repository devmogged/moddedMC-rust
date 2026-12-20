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

    def test_registered_material_parent_exposes_only_named_unshadowed_classes(self):
        import port_registrate as r
        local = SimpleNamespace(hashes={("class","port/Machine.class"):1})
        dep = SimpleNamespace(hashes={("class","lib/Metal.class"):1,("class","lib/Other.class"):1})
        key, foreign = ("lib/Metal","donor","()V"), ("lib/Other","donor","()V")
        methods = r.material_sources(local, {foreign:"not imported"}, dep, {key:"released",foreign:"wrong"}, ["lib/Metal"])
        self.assertEqual(methods.get(key), "released")
        self.assertEqual(methods.get(foreign), "not imported")
        for bad in [[], ["lib/Missing"], ["lib/Metal","lib/Metal"], ["../outside"], ["port/Machine"]]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                r.material_sources(local, {}, dep, {}, bad)
        local.hashes[("class","lib/Metal.class")]=1
        with self.assertRaises(ValueError):
            r.material_sources(local, {}, dep, {}, ["lib/Metal"])

    def test_material_parent_uses_only_the_exact_separate_sibling_archive(self):
        import hashlib
        import port_registrate as r

        primary = self.root / "addon.jar"
        parent = self.root / "parent.jar"
        for jar in [primary, parent]:
            with zipfile.ZipFile(jar, "w") as target:
                target.writestr("marker", jar.name)
        pin = {"jar": parent.name, "sha256": hashlib.sha256(parent.read_bytes()).hexdigest(),
               "classes": ["lib/Donor"]}
        self.assertEqual(r.material_dependency(primary, pin)[0], parent)
        for diff in [{"jar": primary.name}, {"jar": "../parent.jar"}, {"jar": "absent.jar"},
                     {"sha256": "0"*64}, {"sha256": "bad"}]:
            with self.subTest(diff=diff), self.assertRaises(ValueError):
                r.material_dependency(primary, pin | diff)

    def test_registrate_properties_are_owned_by_the_final_registered_block(self):
        import port_registrate as r
        owner = "fixture/Blocks"
        props = "L"+port_blocks.SETTINGS+";"
        builder = "L"+r.BLOCK_BUILDER+";"
        supplier = "L"+r.API+"/util/nullness/NonNullSupplier;"
        op = "L"+r.API+"/util/nullness/NonNullUnaryOperator;"
        factory = ("LAMBDA","apply",f"()L{r.API}/util/nullness/NonNullFunction;","CONSTRUCTOR",
                   "fixture/Machine","<init>",f"({props})V")
        begin = ("INVOKEVIRTUAL",r.REGISTRATE,"block",f"(Ljava/lang/String;L{r.API}/util/nullness/NonNullFunction;){builder}")
        donor = ("LAMBDA","get","()"+supplier,"STATIC",owner,"donor","()L"+port_blocks.BLOCK+";")
        change = ("LAMBDA","apply","()"+op,"STATIC",owner,"properties",f"({props}){props}")
        end = [r.BLOCK_REGISTER,("PUTSTATIC",owner,"PRESS",r.BLOCK_ENTRY),("RETURN",)]
        holder = ("GETSTATIC",owner,"REGISTRATE","L"+r.REGISTRATE+";")
        init = [("STATIC",),("STRING","fixture"),("INVOKESTATIC",r.REGISTRATE,"create",
                f"(Ljava/lang/String;)L{r.REGISTRATE};"),("PUTSTATIC",*holder[1:]),holder,("STRING","press"),
                factory,begin,donor,("INVOKEVIRTUAL",r.BLOCK_BUILDER,"initialProperties",f"({supplier}){builder}"),
                change,("INVOKEVIRTUAL",r.BLOCK_BUILDER,"properties",f"({op}){builder}"),*end]
        forward = [("INSTANCE",),("LOAD","0"),("LOAD","1"),
                   ("INVOKESPECIAL",port_blocks.BLOCK,"<init>",f"({props})V"),("RETURN",)]
        update = [("STATIC",),("LOAD","0"),("FLOAT","4.0"),("FLOAT","6.0"),
                  ("INVOKEVIRTUAL",port_blocks.SETTINGS,"strength",f"(FF){props}"),("ARETURN",)]
        methods = {(owner,"<clinit>","()V"):init, factory[4:]:forward,
                   donor[4:]:[("STATIC",),("GETSTATIC",port_blocks.BASE+"Blocks","COBWEB","L"+port_blocks.BLOCK+";"),("ARETURN",)],
                   change[4:]:update}
        cobweb = dict(template="minecraft:cobweb", hardness=4.0, resistance=4.0,
                      tool=True, sound="minecraft:cobweb", donor_map_color=3)
        self.enterContext(patch("port_blocks.templates", return_value=({"COBWEB": cobweb}, {})))
        profile = r.material_rows(methods,owner,["press"],"fixture")["press"]
        self.assertEqual((profile["template"],profile["hardness"],profile["resistance"]),("minecraft:cobweb",4,6))
        # The builder retains a single initial supplier independently of ordered property callbacks.
        ci = init.index(donor)
        late = [*init[:ci], *init[ci+2:ci+4], *init[ci:ci+2], *end]
        ck = (owner,"<clinit>","()V")
        self.assertEqual(r.material_rows(methods|{ck:late},owner,["press"],"fixture")["press"], profile)
        with self.assertRaises(ValueError):
            r.material_rows(methods|{ck:late[:-3]+init[ci:ci+2]+end},owner,["press"],"fixture")
        # Two released variants may use the same settings with a different primitive flag.
        variant = (*factory[:3],"STATIC","fixture/Machine","variant",f"({props})Lfixture/Machine;")
        allocate = [("STATIC",),("NEW","fixture/Machine"),("DUP",),("INT","1"),("LOAD","0"),
                    ("INVOKESPECIAL","fixture/Machine","<init>",f"(Z{props})V"),("ARETURN",)]
        ctor = [*forward[:2],("LOAD","2"),*forward[3:]]
        sources = methods | {ck:[variant if x == factory else x for x in init],variant[4:]:allocate,
                             allocate[-2][1:]:ctor}
        self.assertEqual(r.material_rows(sources,owner,["press"],"fixture")["press"],profile)
        for key, code in [(variant[4:], [*allocate[:3],("LOAD","0"),("INT","1"),*allocate[5:]]),
                          (variant[4:], [*allocate[:3],("INT","2"),*allocate[4:]]),
                          (variant[4:], [*allocate[:-1],("LOAD","0"),("ARETURN",)]),
                          (variant[4:], [*allocate[:3],("IF","NE"),*allocate[3:]]),
                          (allocate[-2][1:], [*ctor[:-1],("LOAD","2"),("RETURN",)])]:
            with self.subTest(key=key,code=code), self.assertRaises(ValueError):
                r.material_rows(sources|{key:code},owner,["press"],"fixture")
        with self.assertRaisesRegex(ValueError, "does not own"):
            r.material_rows(methods,owner,["press"],"different")
        for key, body in [
            (factory[4:], [*forward[:3],("INVOKEVIRTUAL",port_blocks.SETTINGS,"unknown",f"(){props}"),*forward[3:]]),
            (factory[4:], [*forward[:-1],("LOAD","1"),("RETURN",)]),
            (change[4:], [*update[:2],("INVOKESTATIC",owner,"dynamic","()F"),*update[3:]]),
            ((owner,"<clinit>","()V"), [*init[:-3],("INVOKESTATIC",owner,"other","()Ljava/lang/Object;"),
                                           r.BLOCK_TRANSFORM,*end]),
        ]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                r.material_rows(dict(methods)|{key:body},owner,["press"],"fixture")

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
        log = "  ok: port_materials 0 1 2 15 0100000 6\n  ok: port_materials 1 2 6 0 0100000 3\n"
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
