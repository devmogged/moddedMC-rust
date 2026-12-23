"""Exercise registry adapters across class boundaries without running the fixtures."""

import json
import zipfile

import port_blocks
import port_forge_blocks as forge
import port_items
import port_wrappers
from port_jar import Release
from port_test_fixture import JavaFixture
from test_port_native import SOURCES


class RegistrationTest(JavaFixture):
    def test_registrate_terrain_accepts_exact_constructor_not_item_or_opaque_builder(self):
        import port_registrate as r

        owner = "demo/Blocks"
        root = "demo/Root"
        rs = f"L{r.REGISTRATE};"
        field = ("GETSTATIC", root, "REGISTER", rs)
        prefix = [("STATIC",), ("STRING", "demo"),
                  ("INVOKESTATIC", r.REGISTRATE, "create", "(Ljava/lang/String;)" + rs),
                  ("PUTSTATIC", *field[1:]), ("RETURN",)]
        callback = ("LAMBDA", "apply", f"()L{r.API}/util/nullness/NonNullFunction;", "CONSTRUCTOR",
                    port_blocks.BLOCK, "<init>", f"(L{port_blocks.SETTINGS};)V")
        method = ("INVOKEVIRTUAL", r.REGISTRATE, "block",
                  f"(Ljava/lang/String;L{r.API}/util/nullness/NonNullFunction;)L{r.BLOCK_BUILDER};")
        entries = [("STATIC",), field, ("STRING", "stone"), callback, method]
        tail = [r.BLOCK_REGISTER, ("PUTSTATIC", owner, "STONE", r.BLOCK_ENTRY), ("RETURN",)]
        get = ("INVOKESTATIC", owner, "other", f"()L{r.API}/util/nullness/NonNullFunction;")
        after = [get, r.BLOCK_TRANSFORM, ("CHECKCAST", r.BLOCK_BUILDER)]
        def found(body, declared=("demo",)):
            methods = {(root, "<clinit>", "()V"): prefix, (owner, "<clinit>", "()V"): body}
            return list(r.plain_terrain_registrations(methods, [owner], declared))

        self.assertEqual(found(entries + tail), ["demo:stone"])

        exact = found(entries + tail)
        pin = "a" * 64
        tag = json.loads(port_blocks.simple_terrain_output(exact, pin))
        self.assertEqual(tag, {"replace": False, "values": [{"id": "demo:stone", "required": False}]})
        native = port_blocks.simple_terrain_output(exact, pin, entityless_rust=True).decode()
        self.assertIn(f"Released source SHA-256: {pin}", native)
        self.assertTrue(native.endswith('pub(crate) const ENTITYLESS: &[&str] = &["demo:stone"];\n'))
        self.assertEqual(found(entries + tail, ("unowned",)), [])
        self.assertEqual(found(entries + after + tail), [])
        self.assertEqual(found(entries[:3] + [callback[:4] + ("demo/CustomStone", *callback[5:]), method] + tail), [])
        self.assertEqual(found(entries + [("GOTO", "8")] + tail), [])
        self.assertEqual(found(entries + [("POP",)] + tail), [])
        self.assertEqual(found(entries + tail[:-1] + entries[1:] + tail), [])

    def test_follow_exact_holders_and_ignore_mutable_custom_and_conditional_wrappers(self):
        neo = "net/neoforged/neoforge/registries/"
        self.compile_fixture({
            **{k: v for k, v in SOURCES.items() if k.startswith("net/minecraft/")},
            "net/minecraft/core/Holder": "public class Holder { public static class Reference {} }",
            port_wrappers.PUZZLES: """
                import net.minecraft.core.Holder;
                import net.minecraft.world.item.Item;
                public interface RegistryManager {
                    static RegistryManager from(String id) { throw new AssertionError(); }
                    Holder.Reference registerItem(String name, java.util.function.Supplier<Item> item);
                }""",
            port_wrappers.LOCATION: """
                public class ResourceLocation {
                    public static ResourceLocation fromNamespaceAndPath(String ns, String path) { return null; }
                    public String getPath() { return null; }
                }""",
            neo + "DeferredBlock": """
                public class DeferredBlock {
                    public Object get() { throw new AssertionError(); }
                    public String getRegisteredName() { throw new AssertionError(); }
                }""",
            neo + "DeferredHolder": """
                public class DeferredHolder implements java.util.function.Supplier<net.minecraft.world.item.Item> {
                    public net.minecraft.world.item.Item get() { throw new AssertionError(); }
                }""",
            neo + "DeferredItem": "public class DeferredItem {}",
            neo + "DeferredRegister": """
                import java.util.function.Supplier;
                import net.minecraft.world.item.Item;
                public class DeferredRegister {
                    public static DeferredRegister create(Object k, String ns) { throw new AssertionError(); }
                    public DeferredHolder register(String key, Supplier<Item> f) { throw new AssertionError(); }
                    public static Items createItems(String ns) { throw new AssertionError(); }
                    public static Blocks createBlocks(String ns) { throw new AssertionError(); }
                    public static class Items {
                        public DeferredItem register(String key, Supplier<Item> f) { throw new AssertionError(); }
                    }
                    public static class Blocks {
                        public DeferredBlock register(String key, Supplier<Object> f) { throw new AssertionError(); }
                    }
                }""",
            port_blocks.BLOCK: "public class Block {}",
            port_blocks.BLOCK_ITEM: """
                public class BlockItem extends Item {
                    public BlockItem(net.minecraft.world.level.block.Block block, Properties p) { super(p); }
                }""",
            "demo/Names": """
                import net.minecraft.resources.ResourceLocation;
                import fuzs.puzzleslib.api.init.v3.registry.RegistryManager;
                public class Names {
                    static final RegistryManager MANAGER = RegistryManager.from("demo");
                    static RegistryManager mutable = RegistryManager.from("demo");
                    static ResourceLocation name(String p) { return ResourceLocation.fromNamespaceAndPath("demo", p); }
                    static ResourceLocation wrap(String p) { return name(p); }
                    static final ResourceLocation GEM = wrap("gem");
                    static ResourceLocation other = wrap("other");
                }""",
            "demo/Content": """
                import java.util.*;
                import java.util.function.Supplier;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.resources.ResourceLocation;
                import net.minecraft.core.registries.Registries;
                import net.neoforged.neoforge.registries.*;
                public class Content {
                    enum Group { A, B }
                    static final DeferredRegister SET = DeferredRegister.create(Registries.ITEM, "demo");
                    static final DeferredRegister.Items ITEMS = DeferredRegister.createItems("demo");
                    static final DeferredRegister.Blocks BLOCKS = DeferredRegister.createBlocks("demo");
                    static final LinkedHashMap<DeferredItem, Group[]> TABS = new LinkedHashMap<>();
                    static final LinkedHashSet<DeferredHolder> GROUP = new LinkedHashSet<>();
                    static DeferredItem tab(String name, Supplier<Item> factory, Group... groups) {
                        DeferredItem h = ITEMS.register(name, factory);
                        TABS.put(h, groups);
                        return h;
                    }
                    static DeferredItem block(DeferredBlock b, Group... groups) {
                        return tab(b.getRegisteredName().replaceFirst("demo:", ""),
                                   () -> new BlockItem((Block)b.get(), new Item.Properties()), groups);
                    }
                    static Supplier<Item> add(ResourceLocation id, Supplier<Item> f) {
                        DeferredHolder item = SET.register(id.getPath(), f);
                        GROUP.add(item);
                        return item;
                    }
                    static Item.Properties fresh() { return new Item.Properties(); }
                    static Item.Properties custom() { return fresh().unknown(); }
                    static final DeferredBlock BAG = BLOCKS.register("bag", () -> new Block());
                    static boolean enabled;
                    static {
                        Names.MANAGER.registerItem("ring", () -> new Item(fresh().stacksTo(3)));
                        Names.mutable.registerItem("unsafe", () -> new Item(fresh()));
                        tab("plain", () -> new Item(fresh()), Group.A, Group.B);
                        tab("custom", () -> new Item(custom()));
                        add(Names.GEM, () -> new Item(fresh()));
                        add(Names.other, () -> new Item(fresh()));
                        block(BAG, Group.A);
                        if (enabled) tab("maybe", () -> new Item(fresh()), Group.A);
                    }
                }""",
        })
        path = self.root / "content.jar"
        with zipfile.ZipFile(path, "w") as archive:
            for entry in (self.root / "demo").glob("*.class"):
                archive.write(entry, "demo/" + entry.name)
            names = ("ring", "unsafe", "plain", "custom", "gem", "other", "maybe")
            archive.writestr("assets/demo/lang/en_us.json", json.dumps({f"item.demo.{k}": k for k in names}))
            for key in names:
                archive.writestr(f"assets/demo/models/item/{key}.json", "{}")
        reader = port_blocks.BlockRegistrations()
        Release(path, reader)
        methods = reader.methods()
        chosen, skipped = port_items.analyze(reader, methods)
        self.assertEqual(set(chosen), {"demo:gem", "demo:plain", "demo:ring"})
        self.assertEqual(chosen["demo:ring"]["components"], {"minecraft:max_stack_size": 3})
        self.assertEqual(skipped, {"demo:custom": "custom property chain"})
        block, = port_blocks.block_declarations(methods)
        self.assertEqual((block[0], block[1], block[3]), ("demo", "bag", True))


    def test_typed_item_metadata_cannot_replace_the_registered_block_holder(self):
        owner = "demo/Blocks"
        prop = "Ldemo/Food;"
        registry_type = f"L{forge.FORGE};"
        blocks = owner, "BLOCKS", registry_type
        items = owner, "ITEMS", registry_type
        factory = owner, "block", f"()L{forge.BLOCK};"
        supplier = owner, "item", f"({forge.HOLDER}{prop})Ldemo/EdibleItem;"
        wrapper = owner, "add", f"({forge.STRING}{forge.SUPPLIER}{prop}){forge.HOLDER}"
        init = owner, "<clinit>", "()V"
        tables = {
            factory: [("STATIC",), ("ARETURN",)],
            supplier: [("STATIC",), ("ARETURN",)],
            wrapper: [
                ("STATIC",), ("GETSTATIC", *blocks), ("LOAD", "0"), ("LOAD", "1"),
                forge.REGISTER, ("STORE", "3"), ("GETSTATIC", *items),
                ("LOAD", "0"), ("LOAD", "3"), ("LOAD", "2"),
                ("LAMBDA", "get", f"({forge.HOLDER}{prop}){forge.SUPPLIER}", "STATIC", *supplier),
                forge.REGISTER, ("POP",), ("LOAD", "3"), ("ARETURN",),
            ],
            init: [
                ("STATIC",), ("STRING", "crate"),
                ("LAMBDA", "get", f"(){forge.SUPPLIER}", "STATIC", *factory),
                ("GETSTATIC", owner, "SNACK", prop),
                ("INVOKESTATIC", *wrapper),
                ("PUTSTATIC", owner, "CRATE", forge.HOLDER), ("RETURN",),
            ],
        }
        def discover():
            return list(forge.property_wrapper_declarations(tables, {blocks: "demo"}, {items: "demo"}))

        self.assertEqual(discover(), [("demo", "crate", factory, False, None)])
        tables[wrapper][13] = ("LOAD", "2")
        self.assertEqual(discover(), [])
        tables[wrapper][13] = ("LOAD", "3")
        tables[init][3] = ("GETSTATIC", owner, "OTHER", "Ldemo/Opaque;")
        self.assertEqual(discover(), [])
