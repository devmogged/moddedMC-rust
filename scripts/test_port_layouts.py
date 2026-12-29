"""Exercise shared switch targets and screen bindings against real class files."""

import hashlib
import io
import json
import struct
import subprocess
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

import port_batch
import port_item_maps
import port_layouts
import port_menu_slots
import port_modules
from port_factory_receivers import ClassIndex
from port_test_fixture import JavaFixture

GRID = """
public enum Grid {
    SMALL, TALL, WIDE;
    public int cols() {
        switch (this) {
            case SMALL: case TALL: return 9;
            case WIDE: return 20;
        }
        return 0;
    }
    public int rows() {
        switch (this) {
            case SMALL: return 3;
            case TALL: return 8;
            case WIDE: return 12;
        }
        return 0;
    }
}"""
SCREEN = """
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.network.chat.Component;
class Base {
    Base(AbstractContainerMenu menu, Inventory player, Component title, int w, int h) {}
}
class Screen extends Base {
    Screen(AbstractContainerMenu menu, Inventory player, Component title) {
        super(menu, player, title, 176, 220);
    }
}"""
RULES = dict(grid=dict(owner="demo/Grid", columns="cols", rows="rows", variants=["SMALL", "TALL", "WIDE"]),
             screens={"FRAME": ["demo/Screen"]}, watch=["demo/Base"])

MENU_IMPORTS = """
import net.minecraft.world.Container;
import net.minecraft.world.inventory.*;
import net.minecraft.world.entity.player.Inventory;"""
PLAYER_SLOTS = """
        for (int i = 0; i < 27; i++)
            addSlot(new Slot(player, i + 9, 8 + 18 * (i % 9), 84 + 18 * (i / 9)));
        for (int i = 0; i < 9; i++)
            addSlot(new Slot(player, i, 8 + 18 * i, 142));"""
MENU = MENU_IMPORTS + """
class Box extends AbstractContainerMenu {
    Box(int windowId, Container inventory, Inventory player) {
        super(null, windowId);
        for (int i = 0; i < 9; i++)
            addSlot(new Slot(inventory, i, 61 + 18 * (i % 3), 17 + 18 * (i / 3)));
        """ + PLAYER_SLOTS + """
    }
}"""


class LayoutTest(JavaFixture):
    def test_saved_bank_pairs_literal_key_and_same_actual_handler_in_both_methods(self):
        owner = "demo/Mill"
        nbt = "net/minecraft/nbt/CompoundTag"
        provider = "Lnet/minecraft/core/HolderLookup$Provider;"
        ref = f"L{nbt};"
        handler = port_layouts.NF_ITEMS + "ItemStackHandler"
        field = ("GETFIELD", owner, "slots", f"L{handler};")
        shape = f"({ref}{provider}Z)V"
        save = (owner, "write", shape)
        read = (owner, "read", shape)
        save_body = [
            ("INSTANCE",), ("LOAD", "1"), ("STRING", "Cargo"), ("LOAD", "0"), field, ("LOAD", "2"),
            ("INVOKEVIRTUAL", handler, "serializeNBT", f"({provider}){ref}"),
            ("INVOKEVIRTUAL", nbt, "put", "(Ljava/lang/String;Lnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;"),
            ("POP",), ("RETURN",),
        ]
        read_body = [
            ("INSTANCE",), ("LOAD", "0"), field, ("LOAD", "2"), ("LOAD", "1"), ("STRING", "Cargo"),
            ("INVOKEVIRTUAL", nbt, "getCompound", f"(Ljava/lang/String;){ref}"),
            ("INVOKEVIRTUAL", handler, "deserializeNBT", f"({provider}{ref})V"), ("RETURN",),
        ]
        rule = {"field": (owner, "slots"), "kind": "item_handler"}
        both = {save: save_body, read: read_body}
        self.assertEqual(port_layouts.saved_bank(both, rule), {"layout": "handler", "key": "Cargo"})
        for unproven in (
            read_body[:5] + [("STRING", "Other")] + read_body[6:],
            read_body[:2] + [("GETFIELD", owner, "backup", field[-1])] + read_body[3:],
            read_body[:1] + [("GOTO", "7")] + read_body[1:],
        ):
            with self.assertRaisesRegex(ValueError, "unverified saved inventory bank"):
                port_layouts.saved_bank({**both, read: unproven}, rule)

    def test_fixed_saved_banks_retain_real_width_wire_and_protected_siblings(self):
        # Import locally: unittest discovery must not collect the packer's TestCase here.
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            # JavaFixture and the nested importer must share the isolated work tree.
            with patch.object(self, "root", root):
                self._exercise_fixed_saved_banks()

        PackModTests()._with_isolated_git_fixture(exercise)

    def _exercise_fixed_saved_banks(self):
        l = port_layouts
        classes = {
            "net/minecraft/nbt/Tag": "public class Tag { public static final int TAG_COMPOUND = 10; }",
            "net/minecraft/nbt/ListTag": "public class ListTag extends Tag {}",
            "net/minecraft/nbt/CompoundTag": """public class CompoundTag extends Tag {
                public Tag put(String key, Tag value) { return value; }
                public CompoundTag getCompound(String key) { return null; }
                public ListTag getList(String key, int kind) { return null; }
            }""",
            "net/minecraft/core/HolderLookup": """public class HolderLookup {
                public static class Provider {}
            }""",
            l.HANDLER: """import net.minecraft.nbt.CompoundTag;
                import net.minecraft.core.HolderLookup;
                public class ItemStackHandler {
                    public ItemStackHandler(int size) {}
                    public CompoundTag serializeNBT(HolderLookup.Provider provider) { return null; }
                    public void deserializeNBT(HolderLookup.Provider provider, CompoundTag value) {}
                }""",
            l.MC_SIMPLE_CONTAINER: """import net.minecraft.nbt.ListTag;
                import net.minecraft.core.HolderLookup;
                public class SimpleContainer {
                    public SimpleContainer(int size) {}
                    public ListTag createTag(HolderLookup.Provider provider) { return null; }
                    public void fromTag(ListTag value, HolderLookup.Provider provider) {}
                }""",
            "net/minecraft/core/NonNullList": """public class NonNullList<T> {
                public static <T> NonNullList<T> m_122780_(int size, T item) { return null; }
            }""",
            "net/minecraft/world/item/ItemStack": """public class ItemStack {
                public static final ItemStack f_41583_ = new ItemStack();
            }""",
            "net/minecraft/world/ContainerHelper": """import net.minecraft.nbt.CompoundTag;
                import net.minecraft.core.NonNullList;
                import net.minecraft.world.item.ItemStack;
                public class ContainerHelper {
                    public static CompoundTag m_18976_(CompoundTag tag, NonNullList<ItemStack> list,
                                                       boolean empty) { return tag; }
                    public static void m_18980_(CompoundTag tag, NonNullList<ItemStack> list) {}
                }""",
            "demo/Handler": """import net.minecraft.nbt.CompoundTag;
                import net.minecraft.core.HolderLookup;
                import net.neoforged.neoforge.items.ItemStackHandler;
                public class Handler {
                    private final ItemStackHandler inventory = new ItemStackHandler(9);
                    public void write(CompoundTag tag, HolderLookup.Provider provider, boolean sync) {
                        tag.put("Cargo", inventory.serializeNBT(provider));
                    }
                    public void read(CompoundTag tag, HolderLookup.Provider provider, boolean sync) {
                        inventory.deserializeNBT(provider, tag.getCompound("Cargo"));
                    }
                }""",
            "demo/Legacy": """import net.minecraft.nbt.CompoundTag;
                import net.minecraft.core.NonNullList;
                import net.minecraft.world.item.ItemStack;
                import net.minecraft.world.ContainerHelper;
                public class Legacy {
                    private final NonNullList<ItemStack> inventory =
                        NonNullList.m_122780_(5, ItemStack.f_41583_);
                    public void m_183515_(CompoundTag tag) {
                        ContainerHelper.m_18976_(tag, inventory, true);
                    }
                    public void m_142466_(CompoundTag tag) {
                        ContainerHelper.m_18980_(tag, inventory);
                    }
                }""",
            "demo/Ordered": """import net.minecraft.nbt.CompoundTag;
                import net.minecraft.core.HolderLookup;
                import net.minecraft.world.SimpleContainer;
                public class Ordered {
                    private final SimpleContainer inventory = new Slots(this, 3);
                    // The released constructor witness has an owner parameter
                    // but no captured-owner field. Make that synthetic bytecode
                    // shape explicit rather than depend on javac's inner-class
                    // capture optimization.
                    private static class Slots extends SimpleContainer {
                        Slots(Ordered owner, int size) { super(size); }
                    }
                    public void write(CompoundTag tag, HolderLookup.Provider provider, boolean sync) {
                        tag.put("contents", inventory.createTag(provider));
                    }
                    public void read(CompoundTag tag, HolderLookup.Provider provider, boolean sync) {
                        inventory.fromTag(tag.getList("contents", tag.TAG_COMPOUND), provider);
                    }
                }""",
        }
        self.compile_fixture(classes)
        widths = {
            "HANDLER_WIDTH": dict(field=["demo/Handler", "inventory"], kind="item_handler"),
            "LEGACY_WIDTH": dict(field=["demo/Legacy", "inventory"], kind="fixed_empty_list"),
            "ORDERED_WIDTH": dict(field=["demo/Ordered", "inventory"], kind="forwarded_container",
                                  delegate="demo/Ordered$Slots"),
        }
        banks = {name.replace("_WIDTH", "_SAVED"): name for name in widths}
        before = dict(constructor_widths=widths, saved_banks=banks)
        after = dict(before, fixed_saved_banks=list(banks))
        jar = self.root / "saved-banks.jar"

        def raw(value):
            return json.dumps(value).encode()

        def sha(data):
            return hashlib.sha256(data).hexdigest()

        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("META-INF/neoforge.mods.toml", '[[mods]]\nmodId="demo"\nversion="1"\n')
            for owner in sorted({cls for rule in widths.values() for cls in l.width_sources(rule)}):
                filename = owner + ".class"
                archive.write(self.root / filename, filename)
            archive.writestr("data/demo/tags/item/woods.json", raw({"values": ["demo:oak"]}))
            archive.writestr("assets/demo/blockstates/oak.json", "{}")
            archive.writestr("data/" + port_item_maps.FUEL, raw({
                "values": {"#demo:woods": {"burn_time": 200}}}))
        digest = sha(jar.read_bytes())
        result = l.select(jar, before, expected=digest)
        self.assertEqual(result["constructor_widths"],
                         dict(HANDLER_WIDTH=9, LEGACY_WIDTH=5, ORDERED_WIDTH=3))
        self.assertEqual(result["saved_banks"], {
            "HANDLER_SAVED": {"layout": "handler", "key": "Cargo"},
            "LEGACY_SAVED": {"layout": "vanilla_slots", "key": "Items"},
            "ORDERED_SAVED": {"layout": "ordered", "key": "contents"},
        })
        old_rust = l.module(result)
        expected = l.module(l.select(jar, after, expected=digest))
        self.assertEqual(l.render_locked_fixed_saved_banks(old_rust, before, after), expected)
        self.assertTrue(expected.startswith(old_rust))
        self.assertIn(b"FixedSavedItemBank<HANDLER_WIDTH>", expected[len(old_rust):])
        self.assertIn(b"FixedSavedItemBank<LEGACY_WIDTH>", expected[len(old_rust):])
        self.assertIn(b"FixedSavedItemBank<ORDERED_WIDTH>", expected[len(old_rust):])
        for bad in (dict(after, fixed_saved_banks=[]), dict(after, fixed_saved_banks=["UNKNOWN"]),
                    dict(after, fixed_saved_banks=["HANDLER_SAVED", "HANDLER_SAVED"]),
                    dict(after, saved_banks={"HANDLER_SAVED": "ORDERED_WIDTH"})):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                l.render_locked_fixed_saved_banks(old_rust, before, bad)
        for bad in (old_rust.replace(b"LEGACY_WIDTH: usize = 5", b"LEGACY_WIDTH: usize = 0"),
                    old_rust.replace(b'SavedItemBank::vanilla_slots("Items")',
                                     b'SavedItemBank::ordered("Items")'),
                    old_rust + b"pub(crate) const LEGACY_WIDTH: usize = 6;\n"):
            with self.assertRaisesRegex(ValueError, "retained physical width or wire"):
                l.render_locked_fixed_saved_banks(bad, before, after)

        root = self.root
        port = root / "mods" / "demo"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n', encoding="utf-8")
        rule = port / "layouts-rules.json"
        rule.write_bytes(raw(before))
        (port / "maps-rules.json").write_bytes(raw({"namespace": "demo", "tags": ["demo:woods"]}))

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        git("init", "-q")
        entry = dict(port=str(port), jar=str(jar))
        output = port / l.OUTPUT
        lock = port / port_modules.LOCK
        sibling = port / port_modules.output_path(port, "maps")
        manifest = root / "saved-banks.json"
        manifest.write_bytes(raw([{"port": str(port)}]))
        with patch.object(port_modules, "ROOT", root):
            port_modules.initial_modules(port, jar, ["layouts", "maps"], expected=digest, write=True)
            self.assertEqual(output.read_bytes(), old_rust)
            self.assertFalse(lock.exists())
            port_modules.refresh([entry], ("layouts", "maps"), write=True, explicit=True)
            old_lock, old_sibling = lock.read_bytes(), sibling.read_bytes()
            revision = commit("protected widths and wires")
            git("update-ref", "refs/remotes/origin/main", revision)
            rule.write_bytes(raw(after))
            commit("reviewed fixed bank binding")
            command = ["--render-locked-saved-banks", str(manifest), "--prior-commit", revision, "--json"]
            rule.write_bytes(rule.read_bytes() + b"\n")
            with self.assertRaisesRegex(ValueError, "exact current HEAD tracked rule"):
                port_modules.render_locked_saved_banks([{"port": str(port)}], revision, write=True)
            rule.write_bytes(raw(after))
            sibling.write_bytes(old_sibling + b"\n")
            with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                port_modules.render_locked_saved_banks([{"port": str(port)}], revision, write=True)
            sibling.write_bytes(old_sibling)
            self.assertEqual(output.read_bytes(), old_rust)
            self.assertEqual(lock.read_bytes(), old_lock)
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(command), 1)
            receipt = json.loads(preview.getvalue())
            self.assertFalse(receipt["fresh_archive_verified"])
            self.assertFalse(receipt["ports"][0]["fresh_archive_verified"])
            self.assertEqual(receipt["ports"][0]["changes"], [l.OUTPUT, port_modules.LOCK])
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                port_batch.main(command + ["--modules"])
            with redirect_stdout(io.StringIO()) as applied:
                self.assertEqual(port_batch.main(command + ["--write"]), 0)
            self.assertEqual(json.loads(applied.getvalue()), receipt)
            with redirect_stdout(io.StringIO()) as no_change:
                self.assertEqual(port_batch.main(command), 0)
            self.assertEqual(json.loads(no_change.getvalue())["ports"][0]["changes"], [])
            self.assertEqual(output.read_bytes(), expected)
            self.assertEqual(sibling.read_bytes(), old_sibling)
            actual = json.loads(lock.read_bytes())
            old = json.loads(old_lock)
            actual_layout = actual["modules"].pop("layouts")
            old["modules"].pop("layouts")
            self.assertEqual(actual, old)
            self.assertEqual(actual_layout["sha256"], sha(expected))
            self.assertEqual(actual_layout["rules"], {"layouts-rules.json": sha(raw(after))})
            self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])

    def test_literal_sided_array_proves_width_order_and_full_initialization(self):
        owner, field = "demo/Furnace", "BOTTOM"
        put = ("PUTSTATIC", owner, field, "[I")
        init = [("STATIC",), ("INT", "2"), ("INT_ARRAY",),
                ("DUP",), ("INT", "0"), ("INT", "3"), ("IASTORE",),
                ("DUP",), ("INT", "1"), ("INT", "4"), ("IASTORE",), put, ("RETURN",)]
        fields = (owner, "<fields>", "-")
        body = (owner, "<clinit>", "()V")
        tables = {fields: [("STATIC", field, "[I")], body: init}
        self.assertEqual(port_layouts.literal_slots(tables, owner, put[1:], 5), [3, 4])
        for invalid in (init[:5] + [("INT", "5")] + init[6:],
                        init[:8] + [("INT", "0")] + init[9:],
                        init[:2] + [("NEWARRAY",)] + init[3:],
                        init[:-1] + [put, ("RETURN",)]):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_layouts.literal_slots({**tables, body: invalid}, owner, put[1:], 5)

    def test_centered_value_box_requires_authored_voxel_vector(self):
        draw = [("INSTANCE",), ("DOUBLE","8.0"), ("DOUBLE","8.0"), ("DOUBLE","12.5"),
                ("INVOKESTATIC","net/createmod/catnip/math/VecHelper","voxelSpace",
                 "(DDD)Lnet/minecraft/world/phys/Vec3;"), ("ARETURN",)]
        self.assertEqual(port_layouts.value_box_south(draw), 4.5)
        with self.assertRaisesRegex(ValueError, "center"):
            port_layouts.value_box_south([*draw[:1],("DOUBLE","8.25"),*draw[2:]])
        with self.assertRaisesRegex(ValueError, "center"):
            port_layouts.value_box_south([*draw[:3],("DOUBLE","NaN"),*draw[4:]])

    def test_value_box_lowers_explicit_branch_polarity_from_bytecode(self):
        tail = [("IF_ACMPNE","8"),("INT","1"),("GOTO","9"),("INT","0"),("IRETURN",)]
        self.assertTrue(port_layouts.value_box_comparison(tail, 5))
        inverse = [("IF_ACMPNE","8"),("INT","0"),("GOTO","9"),("INT","1"),("IRETURN",)]
        self.assertFalse(port_layouts.value_box_comparison(inverse, 5))
        with self.assertRaisesRegex(ValueError, "branches"):
            port_layouts.value_box_comparison([*tail[:2],("GOTO","8"),*tail[3:]], 5)

    def test_unsided_capability_rejects_a_side_gate_or_rebound_inventory(self):
        # The provider is static and returns the current block's published field;
        # a callback that inspects Direction cannot inherit an all-face result.
        o, h, reg = "demo/Machine", "demo/Handler", "demo/Entries"
        cap = port_layouts.NF_CAP
        c, p, e = (cap+n for n in ("BlockCapability","ICapabilityProvider","RegisterCapabilitiesEvent"))
        entity = "net/minecraft/world/level/block/entity/BlockEntityType"
        entry = "com/tterrag/registrate/util/entry/BlockEntityEntry"
        ih = port_layouts.ITEM_HANDLER
        desc = f"(L{o};{port_layouts.DIRECTION}){ih}"
        ctor = ("INVOKESPECIAL",h,"<init>",f"(L{o};)V")
        body = [("STATIC",),("LOAD","0"),("GETSTATIC",cap+"Capabilities$ItemHandler","BLOCK",f"L{c};"),
                ("GETSTATIC",reg,"TEST",f"L{entry};"),("INVOKEVIRTUAL",entry,"get","()Ljava/lang/Object;"),
                ("CHECKCAST",entity),("LAMBDA","getCapability",f"()L{p};","STATIC",o,"callback",desc),
                ("INVOKEVIRTUAL",e,"registerBlockEntity",f"(L{c};L{entity};L{p};)V"),("RETURN",)]
        getter = [("STATIC",),("LOAD","0"),("GETFIELD",o,"inventory",ih),("ARETURN",)]
        init = [("INSTANCE",),("LOAD","0"),("NEW",h),("DUP",),("LOAD","0"),ctor,("PUTFIELD",o,"inventory",ih),("RETURN",)]
        methods = {(o,"registerCapabilities",""):body, (o,"callback",desc):getter, (o,"<init>",""):init}
        rule = dict(registration=[o,reg,"TEST"],wrapper=h)
        self.assertEqual(port_layouts.unsided_wrapper(methods, rule), h)
        methods[o,"callback",desc] = getter[:1] + [("LOAD","1"),("IFNONNULL","3")] + getter[1:]
        with self.assertRaisesRegex(ValueError, "capability"):
            port_layouts.unsided_wrapper(methods, rule)
        methods[o,"callback",desc] = getter
        methods[o,"<init>",""] = init[:1] + [("LOAD","1"),("IFNULL","8")] + init[1:]
        with self.assertRaisesRegex(ValueError, "capability"):
            port_layouts.unsided_wrapper(methods, rule)
        methods[o,"<init>",""] = init
        methods[o,"change","()V"] = [("INSTANCE",),("PUTFIELD",o,"inventory",ih),("RETURN",)]
        with self.assertRaisesRegex(ValueError, "capability"):
            port_layouts.unsided_wrapper(methods, rule)

    def jar(self, name, grid=GRID, screen=SCREEN):
        self.compile_fixture({"demo/Grid": grid, "demo/Screen": screen,
                              "net/minecraft/world/inventory/AbstractContainerMenu": "public class AbstractContainerMenu {}",
                              "net/minecraft/world/entity/player/Inventory": "public class Inventory {}",
                              "net/minecraft/network/chat/Component": "public class Component {}"})
        archive = self.root / (name + ".jar")
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            for path in (self.root / "demo").glob("*.class"):
                jar.write(path, path.relative_to(self.root))
        return str(archive)

    def test_installed_scroll_requires_its_exact_field_source_and_wrench_policy(self):
        # Normalized method tuples produced by the existing JVM instruction reader.
        b=port_layouts.KINETIC_SCROLL
        base=port_layouts.BASE_SCROLL
        owner="demo/Machine"
        field=(owner,"knob","L"+base+";")
        signature = ("(Lnet/minecraft/network/chat/Component;Lcom/simibubi/create/foundation/blockEntity/SmartBlockEntity;"
                     "Lcom/simibubi/create/foundation/blockEntity/behaviour/ValueBoxTransform;)V")
        get=("GETFIELD",*field)
        ops=[("INSTANCE",),("INT","256"),("STORE","2"),("LOAD","0"),("NEW",b),("DUP",),
             ("STRING","demo.speed"),("INT","0"),("ARRAY","java/lang/Object"),
             ("INVOKESTATIC","com/simibubi/create/foundation/utility/CreateLang","translateDirect",
              "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;"),
             ("LOAD","0"),("LOAD","3"),("INVOKESPECIAL",b,"<init>",signature),("PUTFIELD",*field),
             ("LOAD","0"),get,("LOAD","2"),("INEG",),("LOAD","2"),("INVOKEVIRTUAL",base,"between","(II)L"+base+";"),("POP",),
             ("LOAD","0"),get,("INT","32"),("PUTFIELD",base,"value","I"),
             ("LOAD","0"),get,("INVOKEVIRTUAL",base,"requiresWrench","()L"+base+";"),("POP",),
             ("LOAD","1"),("LOAD","0"),get,("INVOKEINTERFACE","java/util/List","add","(Ljava/lang/Object;)Z"),("POP",),("RETURN",)]
        rule=dict(owner=owner,field="knob",behaviour=b,title="demo.speed",limit=256)
        def get_board(body):
            return port_layouts.scroll_spec({(owner,"addBehaviours","(Ljava/util/List;)V"): body},rule)
        found=get_board(ops)
        self.assertEqual((found["default"],found["key"],found["board"],found["wrench"]), (32,"Speed",256,True))
        for before,after in [
                (("INT","256"),("INT","128")),
                (("STRING","demo.speed"),("STRING","demo.other")),
                (("INEG",),("IADD",)),
                (("INVOKEVIRTUAL",base,"requiresWrench","()L"+base+";"),("INVOKEVIRTUAL",base,"onlyActiveWhen","()V")),
                (("INVOKEINTERFACE","java/util/List","add","(Ljava/lang/Object;)Z"),("INVOKESTATIC",owner,"record","()V"))]:
            with self.subTest(after=after), self.assertRaises(ValueError):
                get_board([after if op==before else op for op in ops])

    def menu_jar(self, classes):
        self.compile_fixture({
            "net/minecraft/resources/Identifier": """public class Identifier {
                public static Identifier fromNamespaceAndPath(String ns, String path) { return null; }
            }""",
            "net/minecraft/world/Container": "public interface Container {}",
            "net/minecraft/world/inventory/MenuType": "public class MenuType {}",
            "net/minecraft/world/inventory/AbstractContainerMenu": """public class AbstractContainerMenu {
                public AbstractContainerMenu(MenuType type, int id) {}
                public Slot addSlot(Slot slot) { return slot; }
            }""",
            "net/minecraft/world/inventory/Slot": """public class Slot {
                public Slot(net.minecraft.world.Container inventory, int index, int x, int y) {}
            }""",
            "net/minecraft/world/entity/player/Inventory": "public class Inventory implements net.minecraft.world.Container {}",
            "net/minecraft/network/chat/Component": "public class Component {}",
            **classes,
        })
        archive = self.root / "slots.jar"
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            for path in (self.root / "demo").glob("*.class"):
                jar.write(path, path.relative_to(self.root))
            jar.writestr("assets/demo/textures/gui/box.png",
                         b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">II", 256, 256))
        return archive

    def test_fixed_handler_requires_a_direct_capacity_and_literal_limit(self):
        classes = {"demo/Base": "class Base { Base(int n) {} }"}
        for name, slots, limit, extra in (
            ("Rack", 4, "1", ""), ("Wider", 6, "16", ""),
            ("Dynamic", 4, "slot == 0 ? 1 : 16", ""), ("Zero", 4, "0", ""),
            ("Overload", 4, "1", "Overload(int n) { super(n); }"),
            ("Override", 4, "1", "int getSlots() { return 8; }"),
        ):
            classes["demo/" + name] = f"""class {name} extends Base {{
                {name}() {{ super({slots}); }}
                int getSlotLimit(int slot) {{ return {limit}; }}
                {extra}
            }}"""
        archive = self.menu_jar(classes)

        def extract(name, parent="demo/Base"):
            rule = dict(owner="demo/" + name, parent=parent)
            return port_layouts.select(archive, {"handlers": {"UPGRADE": rule}})

        rack = extract("Rack")
        self.assertIn("demo/Rack.class", rack["watched"])
        self.assertIn(b"UPGRADE_SLOTS: usize = 4;", port_layouts.module(rack))
        self.assertIn(b"UPGRADE_LIMIT: u8 = 1;", port_layouts.module(rack))
        with self.assertRaisesRegex(ValueError, "changed inventory"):
            port_layouts.check_update(rack, extract("Wider"))
        for name in ("Dynamic", "Zero", "Overload", "Override"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "slot limit|inventory"):
                extract(name)
        with self.assertRaisesRegex(ValueError, "constructor"):
            extract("Rack", "demo/Other")

    def test_constructor_width_requires_same_argument_and_witnesses(self):
        outer = ("demo/Device", "<init>", "()V")
        inner = ("demo/Storage", "<init>", "(JJI)V")
        store = ("PUTFIELD", "demo/Device", "inventory", "Ldemo/Storage;")
        start = [("INSTANCE",), ("LOAD", "0"), ("NEW", "demo/Storage"), ("DUP",),
                 ("LONG", "0"), ("LONG", "0")]
        call = ("INVOKESPECIAL", *inner)
        direct = start + [("INT", "8"), call, store, ("RETURN",)]
        delegated = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "5"),
                     ("INVOKESPECIAL", "demo/Base", "<init>", "(I)V"), ("RETURN",)]

        def policy(methods):
            return {"constructor": ["demo/Storage", "(JJI)V"], "store": list(store[1:]),
                    "methods": [[*key, hashlib.sha256(json.dumps(methods[key], separators=(",", ":")).encode()).hexdigest()]
                                for key in (outer, inner)]}

        original = {outer: direct, inner: delegated}
        rule = policy(original)
        self.assertEqual(port_layouts.width_rules({"SIZE": rule}), {"SIZE": rule})
        self.assertEqual(port_layouts.constructor_width(original, rule), 8)
        altered = {**original, inner: delegated[:2] + [("LOAD", "3")] + delegated[3:]}
        with self.assertRaisesRegex(ValueError, "changed constructor width evidence"):
            port_layouts.constructor_width(altered, rule)
        for wrong in (
                start + [("LOAD", "5"), call, store, ("RETURN",)],
                start + [("INT", "8"), call, store, store, ("RETURN",)],
                start + [("INT", "8"), call, ("PUTFIELD", "demo/Device", "other", "Ldemo/Storage;"), ("RETURN",)],
                start + [("GOTO", "7"), ("INT", "8"), call, store, ("RETURN",)],
        ):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                methods = {**original, outer: wrong}
                port_layouts.constructor_width(methods, policy(methods))
        with self.assertRaisesRegex(ValueError, "review changed constructor width"):
            port_layouts.check_update({"constructor_widths": {"SIZE": 8}}, {"constructor_widths": {"SIZE": 9}})

    def test_physical_inventory_field_distinguishes_receiver_delegate_and_empty_value(self):
        owner = "demo/Device"
        stack, items = "net/minecraft/world/item/ItemStack", "net/minecraft/core/NonNullList"
        container, handler = "net/minecraft/world/SimpleContainer", "net/neoforged/neoforge/items/ItemStackHandler"
        this, literal = ("LOAD", "0"), ("INT", "5")
        tests = [
            ("item_handler", handler, [this, ("NEW", handler), ("DUP",), literal,
                                       ("INVOKESPECIAL", handler, "<init>", "(I)V")]),
            ("fixed_empty_list", items, [this, literal, ("GETSTATIC", stack, "f_41583_", f"L{stack};"),
                                         ("INVOKESTATIC", items, "m_122780_", f"(ILjava/lang/Object;)L{items};")]),
            ("forwarded_container", container, [this, ("NEW", owner+"$Slots"), ("DUP",), this, literal,
                                                ("INVOKESPECIAL", owner+"$Slots", "<init>", f"(L{owner};I)V")]),
        ]
        for kind, storage, wire in tests:
            with self.subTest(kind=kind):
                rule = {"field": [owner, "inventory"], "kind": kind}
                more = {}
                if kind == "forwarded_container":
                    rule["delegate"] = owner+"$Slots"
                    key = (rule["delegate"], "<init>", f"(L{owner};I)V")
                    more[key] = [("INSTANCE",), this, ("LOAD", "2"),
                                 ("INVOKESPECIAL", container, "<init>", "(I)V"), ("RETURN",)]
                port_layouts.width_rules({"WIDTH": rule})
                store = ("PUTFIELD", owner, "inventory", f"L{storage};")
                ctor = (owner, "<init>", "()V")
                def methods(code):
                    return {**more, ctor: [("INSTANCE",), *code, ("RETURN",)]}
                self.assertEqual(port_layouts.constructor_width(methods(wire + [store]), rule), 5)
                mutated = methods(wire + [store])
                mutated[(owner, "reload", "()V")] = [("INSTANCE",), *wire, store, ("RETURN",)]
                with self.assertRaisesRegex(ValueError, "reassigned"):
                    port_layouts.constructor_width(mutated, rule)
                with self.assertRaisesRegex(ValueError, "duplicate physical"):
                    port_layouts.width_rules({"WIDTH": rule, "OTHER_WIDTH": rule})
                wrong = ([("LOAD", "1"), *wire[1:], store], [*wire, store, *wire, store],
                         [("GOTO", "4"), *wire, store],
                         [("LOAD", "3") if op == literal else op for op in wire] + [store])
                for code in wrong:
                    with self.assertRaises(ValueError):
                        port_layouts.constructor_width(methods(code), rule)
                if kind == "fixed_empty_list":
                    code = [op if op[0] != "GETSTATIC" else (op[0], op[1], "other", op[3]) for op in wire]
                    with self.assertRaises(ValueError):
                        port_layouts.constructor_width(methods(code+[store]), rule)
                if "delegate" in rule:
                    changed = methods(wire + [store])
                    changed[key] = [("INT", "5") if op == ("LOAD", "2") else op for op in changed[key]]
                    with self.assertRaises(ValueError):
                        port_layouts.constructor_width(changed, rule)

    def test_anonymous_handler_proves_actual_owner_and_forwarded_literal_with_captures(self):
        l = port_layouts
        owner, delegate, context = "trial/Bank", "trial/Bank$1", "trial/Context"
        handler = f"L{l.HANDLER};"
        desc = f"(L{owner};IL{context};)V"
        outer = (owner, "<init>", f"(L{context};)V")
        inner = (delegate, "<init>", desc)
        store = ("PUTFIELD", owner, "inventory", handler)
        wire = [("INSTANCE",), ("LOAD", "0"), ("NEW", delegate), ("DUP",), ("LOAD", "0"),
                ("INT", "8"), ("LOAD", "1"), ("INVOKESPECIAL", *inner), store, ("RETURN",)]
        forwarding = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "3"),
                      ("PUTFIELD", delegate, "val$context", f"L{context};"),
                      ("LOAD", "0"), ("LOAD", "2"),
                      ("INVOKESPECIAL", l.HANDLER, "<init>", "(I)V"), ("RETURN",)]
        rule = {"field": [owner, "inventory"], "kind": "anonymous_item_handler", "delegate": delegate}
        methods = {outer: wire, inner: forwarding,
                   (delegate, "<type>", l.HANDLER): [],
                   (owner, "<fields>", "-"): [("MUTABLE", "inventory", handler)],
                   (owner, "<writes>", "-"): [store],
                   (delegate, "<fields>", "-"): [("INSTANCE", "val$context", f"L{context};")],
                   (delegate, "<writes>", "-"): [forwarding[3]]}
        self.assertEqual(l.width_rules({"WIDTH": rule}), {"WIDTH": rule})
        self.assertEqual(l.constructor_width(methods, rule), 8)
        # Exact newer compiler form observed in Storage Network's $1:
        # requireNonNull checks the enclosing reference, then stores it unchanged.
        enclosed = [("LOAD", "0"), ("LOAD", "1"), ("DUP",),
                    ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                     "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",),
                    ("PUTFIELD", delegate, "this$0", f"L{owner};")]
        checked = [forwarding[0], *enclosed, *forwarding[1:]]
        fields_key = (delegate, "<fields>", "-")
        writes_key = (delegate, "<writes>", "-")
        checked_methods = {**methods, inner: checked,
                           fields_key: [*methods[fields_key], ("INSTANCE", "this$0", f"L{owner};")],
                           writes_key: [*methods[writes_key], enclosed[-1]]}
        self.assertEqual(l.constructor_width(checked_methods, rule), 8)
        bad_check = [("INVOKESTATIC", "trial/Other", "requireNonNull", op[3])
                     if op[:3] == ("INVOKESTATIC", "java/util/Objects", "requireNonNull") else op
                     for op in checked]
        with self.assertRaises(ValueError):
            l.constructor_width({**checked_methods, inner: bad_check}, rule)
        for mutated in (
                {**methods, outer: [("LOAD", "2") if op == ("INT", "8") else op for op in wire]},
                {**methods, inner: [("INT", "8") if op == ("LOAD", "2") else op for op in forwarding]},
                {**methods, inner: [("LOAD", "1") if op == ("LOAD", "2") else op for op in forwarding]},
                {**methods, outer: [("LOAD", "0") if op == ("LOAD", "1") else op for op in wire]},
                {**methods, (owner, "reset", "()V"): [("INSTANCE",), store, ("RETURN",)]},
                {**methods, (owner, "<writes>", "-"): [store, ("SETTER", owner, "inventory", handler)]},
                {**methods, (delegate, "<writes>", "-"): []},
                {key: value for key, value in methods.items() if key != (delegate, "<type>", l.HANDLER)},
        ):
            with self.subTest(mutated=mutated), self.assertRaises(ValueError):
                l.constructor_width(mutated, rule)
        with self.assertRaisesRegex(ValueError, "nested"):
            l.width_rules({"WIDTH": {**rule, "delegate": "trial/Foreign$1"}})

    def test_real_anonymous_handler_widths_and_dependency_shadow(self):
        from unittest.mock import patch
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            with patch.object(self, "root", root):
                self._exercise_real_anonymous_handler_widths_and_dependency_shadow()

        PackModTests()._with_isolated_git_fixture(exercise)

    def _exercise_real_anonymous_handler_widths_and_dependency_shadow(self):
        l = port_layouts
        classes = {
            l.HANDLER: """public class ItemStackHandler {
                public ItemStackHandler(int size) {}
                protected void changed() {}
            }""",
            "trial/Context": "public class Context { public void notifyChange() {} }",
            "trial/Capture": """import net.neoforged.neoforge.items.ItemStackHandler;
                public class Capture {
                    private ItemStackHandler inventory;
                    public Capture(Context ctx) {
                        inventory = new ItemStackHandler(8) {
                            @Override protected void changed() { ctx.notifyChange(); }
                        };
                    }
                }""",
            "trial/Plain": """import net.neoforged.neoforge.items.ItemStackHandler;
                public class Plain {
                    private final ItemStackHandler inventory = new ItemStackHandler(9) {
                        @Override protected void changed() { Plain.this.notifyChange(); }
                    };
                    private void notifyChange() {}
                }""",
            "trial/Dynamic": """import net.neoforged.neoforge.items.ItemStackHandler;
                public class Dynamic {
                    private final ItemStackHandler inventory;
                    public Dynamic(int size) { inventory = new ItemStackHandler(size) {}; }
                }""",
            "trial/Rebound": """import net.neoforged.neoforge.items.ItemStackHandler;
                public class Rebound {
                    private ItemStackHandler inventory = new ItemStackHandler(8) {};
                    public void reset() { inventory = new ItemStackHandler(9); }
                }""",
        }
        self.compile_fixture(classes)

        def select(*names, shadow=False):
            policy = {"constructor_widths": {
                name.upper(): {"field": [f"trial/{name}", "inventory"],
                               "kind": "anonymous_item_handler", "delegate": f"trial/{name}$1"}
                for name in names}}
            jar = self.root / ("-".join(names) + ("-shadow" if shadow else "") + ".jar")
            selected = {cls for rule in policy["constructor_widths"].values() for cls in l.width_sources(rule)}
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
                for cls in sorted(selected | ({l.HANDLER} if shadow else set())):
                    path = cls + ".class"
                    archive.write(self.root / path, path)
            return l.select(jar, policy, expected=hashlib.sha256(jar.read_bytes()).hexdigest())

        result = select("Capture", "Plain")
        self.assertEqual(result["constructor_widths"], dict(CAPTURE=8, PLAIN=9))
        for name, width in result["constructor_widths"].items():
            self.assertIn(f"pub(crate) const {name}: usize = {width};".encode(), l.module(result))

        # Use the same real class archive for old output, strictly additive
        # generation, and a new locked ordinary check without a second javac.
        jar = self.root / "Capture-Plain.jar"
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        root = (self.root / "width-repo").resolve()
        port = root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\nversion="0.1.0"\n')
        rule = port / "layouts-rules.json"
        output = port / l.OUTPUT
        lock = port / port_modules.LOCK
        widths = {
            name.upper(): {"field": [f"trial/{name}", "inventory"],
                           "kind": "anonymous_item_handler", "delegate": f"trial/{name}$1"}
            for name in ("Capture", "Plain")
        }
        previous = {"constructor_widths": {"CAPTURE": widths["CAPTURE"]}}
        updated = {"constructor_widths": widths, "watch": ["trial/Plain$1"]}

        def policy(value):
            rule.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

        policy(previous)
        original_output = l.module(l.select(jar, previous, expected=digest))
        output.write_bytes(original_output)
        entry = dict(port=str(port), jar=str(jar))
        port_modules.refresh([entry], ["layouts"], explicit=True, write=True)
        original_lock = lock.read_bytes()
        for args in (["init", "-q"], ["add", "mods"],
                     ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                      "commit", "-qm", "reviewed previous layout widths"]):
            subprocess.run(["git", *args], cwd=root, check=True)
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
        with patch.object(port_modules, "ROOT", root):
            for bad, reason in (
                    ({"constructor_widths": {"PLAIN": widths["PLAIN"]}}, "cannot edit or retire"),
                    ({**updated, "watch": ["trial/Dynamic"]}, "append newly selected"),
                    ({**updated, "screens": {"EXTRA": ["trial/Plain"]}}, "another layout rule")):
                policy(bad)
                with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, reason):
                    port_modules.refresh([entry], extend_constructor_widths=revision, explicit=True, write=True)
                self.assertEqual(output.read_bytes(), original_output)
                self.assertEqual(lock.read_bytes(), original_lock)

            policy(updated)
            with self.assertRaisesRegex(ValueError, "choose one additive"):
                port_modules.refresh([entry], extend_block_defaults=revision,
                                     extend_constructor_widths=revision, explicit=True, write=True)
            output.write_bytes(original_output + b"// local edit\n")
            with self.assertRaisesRegex(ValueError, "cannot reproduce exact previous"):
                port_modules.refresh([entry], extend_constructor_widths=revision, explicit=True, write=True)
            self.assertEqual(lock.read_bytes(), original_lock)
            output.write_bytes(original_output)
            args = [str(jar), "--port-dir", str(port), "--modules", "--json",
                    "--extend-constructor-widths", revision]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(args), 1)
            self.assertEqual(set(json.loads(preview.getvalue())[0]["changes"]), {l.OUTPUT, port_modules.LOCK})
            self.assertEqual(output.read_bytes(), original_output)
            self.assertEqual(lock.read_bytes(), original_lock)
            with redirect_stdout(io.StringIO()):
                self.assertEqual(port_batch.main([*args, "--write"]), 0)
                self.assertEqual(port_batch.main([str(jar), "--port-dir", str(port), "--modules", "--json"]), 0)
            self.assertEqual(output.read_bytes(), l.module(l.select(jar, updated, expected=digest)))
            self.assertEqual(output.read_bytes().replace(b"pub(crate) const PLAIN: usize = 9;\n", b""), original_output)
            self.assertEqual(json.loads(lock.read_bytes())["sha256"], digest)
        # The extension observes the exact existing local screen path whenever
        # a validated menu policy would make the geometry checker open it.
        panel = {"menu": "trial/Menu", "screen": "trial/Screen", "rows": 1, "slots": [0]}
        self.assertEqual(port_modules.layout_screen_inputs(port, {"menus": {"trial:box": panel}}),
                         {port / "resources/assets/trial/moddedmc/screens.json"})

        for name in ("Dynamic", "Rebound"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                select(name)
        with self.assertRaisesRegex(ValueError, "shadows a selected inventory dependency"):
            select("Capture", "Plain", shadow=True)

    def test_discarded_enclosing_guard_is_exact_and_pre_super(self):
        # Actual JDK 25 Capture$1 lowering: final captured Context, unused
        # outer instance null-checked and discarded, then original int sent
        # unchanged to the external superclass.
        l = port_layouts
        owner, delegate, ctx = "trial/Capture", "trial/Capture$1", "trial/Context"
        desc = f"(L{owner};IL{ctx};)V"
        bank = ("PUTFIELD", owner, "inventory", f"L{l.HANDLER};")
        capture = ("PUTFIELD", delegate, "val$ctx", f"L{ctx};")
        owner_body = [
            ("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
            ("LOAD", "0"), ("NEW", delegate), ("DUP",), ("LOAD", "0"), ("INT", "8"),
            ("LOAD", "1"), ("INVOKESPECIAL", delegate, "<init>", desc), bank, ("RETURN",),
        ]
        guard = [
            ("LOAD", "1"), ("DUP",), ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                                     "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",), ("POP",),
        ]
        prefix = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "3"), capture]
        parent = [("LOAD", "0"), ("LOAD", "2"), ("INVOKESPECIAL", l.HANDLER, "<init>", "(I)V")]
        key = (delegate, "<init>", desc)
        methods = {
            (owner, "<init>", f"(L{ctx};)V"): owner_body,
            (owner, "<fields>", "-"): [("MUTABLE", bank[2], bank[3])],
            (owner, "<writes>", "-"): [bank],
            (delegate, "<type>", l.HANDLER): [],
            (delegate, "<fields>", "-"): [("INSTANCE", capture[2], capture[3])],
            (delegate, "<writes>", "-"): [capture],
            key: prefix + guard + parent + [("RETURN",)],
        }
        rule = dict(kind="anonymous_item_handler", field=[owner, "inventory"], delegate=delegate)
        self.assertEqual(l.constructor_width(methods, rule), 8)
        for invalid in (
                prefix + [("LOAD", "3"), *guard[1:]] + parent,
                prefix + guard + guard + parent,
                prefix + parent + guard,
                prefix + guard[:-1] + parent,
                prefix + [*guard[:2], ("INVOKESTATIC", "trial/Other", "requireNonNull",
                                       "(Ljava/lang/Object;)Ljava/lang/Object;"), *guard[3:]] + parent):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                l.constructor_width({**methods, key: invalid + [("RETURN",)]}, rule)
        with self.assertRaises(ValueError):
            l.constructor_width({**methods, (delegate, "<fields>", "-"):
                                 [*methods[(delegate, "<fields>", "-")],
                                  ("INSTANCE", "this$0", f"L{owner};")]}, rule)

    def test_real_fixed_physical_inventory_limits_and_additive_receipt(self):
        from unittest.mock import patch
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            with patch.object(self, "root", root):
                self._exercise_real_fixed_physical_inventory_limits_and_additive_receipt()

        PackModTests()._with_isolated_git_fixture(exercise)

    def _exercise_real_fixed_physical_inventory_limits_and_additive_receipt(self):
        l = port_layouts
        classes = {
            l.HANDLER_IFACE: "public interface IItemHandlerModifiable { int getSlotLimit(int slot); }",
            l.HANDLER: """public class ItemStackHandler {
                public ItemStackHandler(int size) {}
                public int getSlotLimit(int slot) { return 64; }
            }""",
            l.MC_ITEM: "public class ItemStack {}",
            l.MC_SIMPLE_CONTAINER: """import net.minecraft.world.item.ItemStack;
                public class SimpleContainer {
                    public SimpleContainer(int slots) {}
                    public int getMaxStackSize() { return 64; }
                    public int getMaxStackSize(ItemStack stack) { return 64; }
                    public void changed() {}
                }""",
            "trial/HandlerOwner": """public class HandlerOwner {
                private final DirectHandler inventory = new DirectHandler(this);
            }""",
            "trial/DirectHandler": """import net.neoforged.neoforge.items.IItemHandlerModifiable;
                public class DirectHandler implements IItemHandlerModifiable {
                    public DirectHandler(HandlerOwner owner) {}
                    public int getSlotLimit(int slot) { return 1; }
                }""",
            "trial/Cradle": """import net.neoforged.neoforge.items.ItemStackHandler;
                public class Cradle {
                    private final ItemStackHandler inventory = new ItemStackHandler(9) {
                        @Override public int getSlotLimit(int slot) { return 1; }
                    };
                }""",
            "trial/Filtered": """import net.minecraft.world.SimpleContainer;
                public class Filtered extends SimpleContainer { public Filtered(int slots) { super(slots); } }""",
            "trial/Pattern": """import net.minecraft.world.item.ItemStack;
                public class Pattern extends Filtered {
                    public Pattern(int slots) { super(slots); }
                    @Override public int getMaxStackSize() { return 1; }
                    @Override public int getMaxStackSize(ItemStack stack) { return 1; }
                }""",
            "trial/PatternOwner": """public class PatternOwner {
                private final Pattern inventory = new Pattern(9) {
                    @Override public void changed() { super.changed(); }
                };
            }""",
        }
        self.compile_fixture(classes)
        rules = {
            "PACKAGE_LIMIT": dict(kind="handler", owner="trial/DirectHandler", concrete="trial/DirectHandler",
                                  field=["trial/HandlerOwner", "inventory", "Ltrial/DirectHandler;"]),
            "CRADLE_LIMIT": dict(kind="handler", owner="trial/Cradle$1", concrete="trial/Cradle$1",
                                 field=["trial/Cradle", "inventory", f"L{l.HANDLER};"]),
            "PATTERN_LIMIT": dict(kind="container", owner="trial/Pattern", concrete="trial/PatternOwner$1",
                                  field=["trial/PatternOwner", "inventory", "Ltrial/Pattern;"],
                                  lineage=["trial/Filtered"]),
        }
        selected = {cls for rule in rules.values() for cls in l.inventory_limit_sources(rule)}
        jar = self.root / "limits.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            for cls in sorted(selected):
                path = cls + ".class"
                archive.write(self.root / path, path)
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        with zipfile.ZipFile(jar) as archive:
            hashes = {("class", path): hashlib.sha256(archive.read(path)).hexdigest()
                      for path in archive.namelist() if path.endswith(".class")}
            index = ClassIndex(archive, hashes, {"--tables": "<type>", "--settings": "<type>"})
            index.require(selected)
            methods = dict(index.tables["--tables"])
            for rule in rules.values():
                caller = rule["field"][0]
                for name in ("<fields>", "<writes>"):
                    key = (caller, name, "-")
                    methods[key] = index.tables["--settings"][key]
                ctor = methods[(caller, "<init>", "()V")]
                rule["constructor"] = ["()V", hashlib.sha256(json.dumps(ctor, separators=(",", ":")).encode()).hexdigest()]
        policy = {"inventory_limits": rules}
        result = l.select(jar, policy, expected=digest)
        self.assertEqual(result["inventory_limits"], dict(PACKAGE_LIMIT=1, CRADLE_LIMIT=1, PATTERN_LIMIT=1))
        self.assertEqual(set(result["watched"]), {name + ".class" for name in selected})
        for name in rules:
            self.assertIn(f"pub(crate) const {name}: u8 = 1;\n".encode(), l.module(result))

        # Exercise actual compiled method rows, then mutate only one proof fact.
        pattern = rules["PATTERN_LIMIT"]
        handler = rules["PACKAGE_LIMIT"]
        crate_owner = "trial/HandlerOwner"
        malformed = [
            (pattern, {("trial/Pattern", "getMaxStackSize", f"(L{l.MC_ITEM};)I"):
                       [("INSTANCE",), ("INT", "2"), ("IRETURN",)]}),
            (pattern, {("trial/PatternOwner$1", "getMaxStackSize", "()I"):
                       [("INSTANCE",), ("INT", "2"), ("IRETURN",)]}),
            (handler, {("trial/DirectHandler", "getSlotLimit", "(I)I"):
                       [("INSTANCE",), ("LOAD", "1"), ("IRETURN",)]}),
            (handler, {(crate_owner, "<writes>", "-"): [*methods[(crate_owner, "<writes>", "-")],
                       ("SETTER", crate_owner, "inventory", "Ltrial/DirectHandler;")]}),
            (handler, {("trial/DirectHandler", "<type>", "java/lang/Object"): []}),
        ]
        for rule, changed in malformed:
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                l.inventory_limit({**methods, **changed}, rule)
        with self.assertRaisesRegex(ValueError, "review changed physical inventory limit constructor"):
            l.inventory_limit(methods, {**handler, "constructor": ["()V", "0" * 64]})
        # Even independently pinned modified bytecode cannot change the actual
        # owning argument or substitute a computed integer in the allocation.
        for rule, old_arg, new_arg in (
                (handler, ("LOAD", "0"), ("LOAD", "1")),
                (rules["CRADLE_LIMIT"], ("INT", "9"), ("LOAD", "1"))):
            caller = rule["field"][0]
            key = (caller, "<init>", "()V")
            ctor = list(methods[key])
            start = ctor.index(("NEW", rule["concrete"]))
            call = next(i for i in range(start+2, len(ctor))
                        if ctor[i][:3] == ("INVOKESPECIAL", rule["concrete"], "<init>"))
            at = ctor.index(old_arg, start+2, call)
            ctor[at] = new_arg
            changed_rule = {**rule, "constructor": ["()V",
                hashlib.sha256(json.dumps(ctor, separators=(",", ":")).encode()).hexdigest()]}
            with self.subTest(argument=new_arg), self.assertRaises(ValueError):
                l.inventory_limit({**methods, key: ctor}, changed_rule)
        shadow = self.root / "limits-shadow.jar"
        shadow.write_bytes(jar.read_bytes())
        with zipfile.ZipFile(shadow, "a") as archive:
            path = l.HANDLER + ".class"
            archive.write(self.root / path, path)
        with self.assertRaisesRegex(ValueError, "shadows a selected inventory dependency"):
            l.select(shadow, policy)

        # Exact same class archive: adopt prior subset, then allow only a new
        # reviewed scalar family addition and its automatic exact class watches.
        root = (self.root / "limits-repo").resolve()
        port = root / "mods" / "trial"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="trial"\nversion="0.1.0"\n')
        rule_file = port / "layouts-rules.json"
        output = port / l.OUTPUT
        lock = port / port_modules.LOCK
        prior = {"inventory_limits": {"PACKAGE_LIMIT": handler}}
        rule_file.write_text(json.dumps(prior) + "\n")
        old_output = l.module(l.select(jar, prior, expected=digest))
        output.write_bytes(old_output)
        entry = dict(port=str(port), jar=str(jar))
        port_modules.refresh([entry], ["layouts"], explicit=True, write=True)
        old_lock = lock.read_bytes()
        for args in (["init", "-q"], ["add", "mods"],
                     ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                      "commit", "-qm", "reviewed previous physical limit"]):
            subprocess.run(["git", *args], cwd=root, check=True)
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
        with patch.object(port_modules, "ROOT", root):
            for bad, diagnostic in (
                    ({"inventory_limits": {"PATTERN_LIMIT": pattern}}, "cannot edit or retire"),
                    ({**policy, "watch": ["trial/Foreign"]}, "append newly selected"),
                    ({**policy, "screens": {"EXTRA": ["trial/Filtered"]}}, "another layout rule")):
                rule_file.write_text(json.dumps(bad) + "\n")
                with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, diagnostic):
                    port_modules.refresh([entry], extend_inventory_limits=revision, explicit=True, write=True)
                self.assertEqual(output.read_bytes(), old_output)
                self.assertEqual(lock.read_bytes(), old_lock)
            rule_file.write_text(json.dumps(policy) + "\n")
            args = [str(jar), "--port-dir", str(port), "--modules", "--json",
                    "--extend-inventory-limits", revision]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(args), 1)
            self.assertEqual(set(json.loads(preview.getvalue())[0]["changes"]), {l.OUTPUT, port_modules.LOCK})
            self.assertEqual(output.read_bytes(), old_output)
            self.assertEqual(lock.read_bytes(), old_lock)
            with redirect_stdout(io.StringIO()):
                self.assertEqual(port_batch.main([*args, "--write"]), 0)
                self.assertEqual(port_batch.main([str(jar), "--port-dir", str(port), "--modules", "--json"]), 0)
            self.assertEqual(output.read_bytes(), l.module(result))
            self.assertEqual(output.read_bytes().replace(b"pub(crate) const CRADLE_LIMIT: u8 = 1;\n", b"")
                             .replace(b"pub(crate) const PATTERN_LIMIT: u8 = 1;\n", b""), old_output)
            self.assertEqual(json.loads(lock.read_bytes())["sha256"], digest)

    def test_physical_device_coordinates_follow_real_backings_and_constructor(self):
        # View order is not storage identity: this range starts at native slot 4,
        # its middle member is intentionally off screen, and player data is separate.
        body = MENU_IMPORTS + """
        class Panel extends AbstractContainerMenu {
            Panel(int id, Container bank, Inventory player) { super(null,id);
                int[] xs = {21, -10000, 57};
                for (int i=0; i<3; ++i)
                    addSlot(new DeviceSlot(bank,i,xs[i],i==1 ? -10000 : 23));
        """ + PLAYER_SLOTS + "}}"
        slot = MENU_IMPORTS + """
        class DeviceSlot extends Slot {
            DeviceSlot(Container b,int i,int x,int y) { super(b,i,x,y); }
        }"""
        entry = ["demo/Panel", "<init>", "(ILnet/minecraft/world/Container;Lnet/minecraft/world/entity/player/Inventory;)V"]
        rule = {"entry": entry, "banks": [[2,4,3]], "classes": ["demo/DeviceSlot"]}
        policies = {"device_slots":{"BANK":rule}}
        examples = {"Panel":body, "DeviceSlot":slot}
        for name, old, new in [
                ("Dynamic", "xs[i]", "id"),
                ("Moved", "new DeviceSlot(bank,i,", "new DeviceSlot(bank,2-i,"),
                ("WrongBank", "new DeviceSlot(bank,", "new DeviceSlot(player,"),
                ("OutOfFrame", "? -10000 : 23", "? -1 : 23")]:
            examples[name] = body.replace("Panel",name).replace(old,new)
        jar = self.menu_jar({"demo/"+k:v for k,v in examples.items()})
        chosen = port_layouts.select(jar,policies)
        self.assertEqual(chosen["device_slots"]["BANK"],
                         {"slots":[[4,21,23],[6,57,23]], "inventory":[8,84,142]})
        for name in ("Dynamic","Moved","WrongBank","OutOfFrame"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                port_layouts.select(jar,{"device_slots":{"BANK":dict(rule,entry=["demo/"+name,*entry[1:]])}})
        for banks in ([[2,53,2]], [[2,0,3],[4,2,1]], [[2,0,3],[2,9,1]]):
            with self.subTest(banks=banks), self.assertRaises(ValueError):
                port_menu_slots.physical_rules({"BANK": dict(rule,banks=banks)})

    def test_native_screen_slots_retain_real_geometry_roles_and_protected_siblings(self):
        # Keep the caller's real git index/config out of the three-port fixture.
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            with patch.object(self, "root", root):
                self._exercise_native_screen_slots()

        PackModTests()._with_isolated_git_fixture(exercise)

    def _exercise_native_screen_slots(self):
        l = port_layouts
        fixed = MENU_IMPORTS + """
        class Panel extends AbstractContainerMenu {
            Panel(int id, Container bank, Inventory player) { super(null,id);
                int[] xs = {21, -10000, 57};
                for (int i=0; i<3; ++i)
                    addSlot(new DeviceSlot(bank,i,xs[i],i==1 ? -10000 : 23));
        """ + PLAYER_SLOTS + "}}"
        slot = MENU_IMPORTS + """
        class DeviceSlot extends Slot {
            DeviceSlot(Container b,int i,int x,int y) { super(b,i,x,y); }
        }"""
        paged = MENU_IMPORTS + """
        class Hold extends AbstractContainerMenu {
            Hold(MenuType type, int id, Inventory player, Ship ship) {
                super(type,id);
                int rows = ship.data.method_17390(0);
                int page = ship.data.method_17390(2);
                int count = rows * 9;
                for (int i=0; i<count; ++i)
                    addSlot(new Slot(ship,page*count+i,8+(i%9)*18,18+(i/9)*18));
                int top = 31 + rows * 18;
        """ + PLAYER_SLOTS.replace("84 +", "top +").replace(", 142)", ", top + 58)") + "}}"
        archive = self.menu_jar({
            "demo/Panel": fixed, "demo/DeviceSlot": slot, "demo/Hold": paged,
            "demo/Ship": MENU_IMPORTS + "class Ship implements Container { ContainerData data; }",
            "net/minecraft/world/inventory/ContainerData":
                "public interface ContainerData { int method_17390(int key); }",
        })

        def raw(value):
            return json.dumps(value).encode()

        def sha(data):
            return hashlib.sha256(data).hexdigest()

        with zipfile.ZipFile(archive, "a") as jar:
            jar.writestr("data/demo/tags/item/woods.json", raw({"values": ["demo:oak"]}))
            jar.writestr("assets/demo/blockstates/oak.json", "{}")
            jar.writestr("data/" + port_item_maps.FUEL, raw({
                "values": {"#demo:woods": {"burn_time": 200}}}))
        digest = sha(archive.read_bytes())
        fixed_rule = {
            "entry": ["demo/Panel", "<init>",
                      "(ILnet/minecraft/world/Container;Lnet/minecraft/world/entity/player/Inventory;)V"],
            "banks": [[2, 4, 3]], "classes": ["demo/DeviceSlot"],
        }
        paged_rule = {
            "entry": ["demo/Hold", "<init>",
                      "(Lnet/minecraft/world/inventory/MenuType;ILnet/minecraft/world/entity/player/Inventory;Ldemo/Ship;)V"],
            "page_data": ["data", "demo/Ship"], "classes": [],
        }
        expected_fixed = {"slots": [[4, 21, 23], [6, 57, 23]], "inventory": [8, 84, 142]}
        expected_paged = {"grid": [8, 18, 18, 18],
                          "inventory": [[8, 31 + 18 * r, 89 + 18 * r] for r in range(1, 7)]}
        rows = []
        root = self.root
        for name, rule, mode, expected_device in (
            ("toolbox", fixed_rule, "fixed_storage", expected_fixed),
            ("furnace", fixed_rule, "fixed_caller_role", expected_fixed),
            ("hold", paged_rule, "paged_storage", expected_paged),
        ):
            key = name.upper()
            before = {"device_slots": {key: rule}}
            after = dict(before, native_screen_slots={key: mode})
            result = l.select(archive, before, expected=digest)
            self.assertEqual(result["device_slots"][key], expected_device)
            old_rust = l.module(result)
            new_rust = l.module(l.select(archive, after, expected=digest))
            self.assertEqual(l.render_locked_native_screen_slots(old_rust, before, after), new_rust)
            self.assertTrue(new_rust.startswith(old_rust))
            suffix = new_rust[len(old_rust):]
            if mode == "fixed_storage":
                self.assertIn(b"TOOLBOX_NATIVE_SLOTS: [Slot; TOOLBOX_SLOTS.len()]", suffix)
                self.assertIn(b"role: Role::Storage,", suffix)
            elif mode == "fixed_caller_role":
                self.assertIn(b"furnace_native_slots(role: impl Fn(u8) -> Role)", suffix)
                self.assertIn(b"role: role(index),", suffix)
                self.assertNotIn(b"role: Role::Storage,", suffix)
            else:
                self.assertIn(b"count.div_ceil(9)", suffix)
                self.assertIn(b"HOLD_PLAYER.get(rows.checked_sub(1)?)?", suffix)
                self.assertIn(b"hold_slot(index)", suffix)
            for bad in (dict(after, native_screen_slots={}),
                        dict(after, native_screen_slots={"UNKNOWN": mode}),
                        dict(after, native_screen_slots={key: "unknown"}),
                        dict(after, native_screen_slots={key: "fixed_storage" if mode == "paged_storage"
                                                                  else "paged_storage"}),
                        dict(after, watch=["demo/Ship"])):
                with self.subTest(name=name, bad=bad), self.assertRaises(ValueError):
                    l.render_locked_native_screen_slots(old_rust, before, bad)
            if mode == "paged_storage":
                changed = old_rust.replace(b"u16::from(i / 9) * 18", b"u16::from(i / 9) * 0")
                changed_origin = old_rust.replace(b"[8, 49, 107]", b"[8, 18, 107]")
            else:
                changed = old_rust.replace(b"(4, 21, 23)", b"(7, 21, 23)")
                changed_origin = old_rust.replace(b"(6, 57, 23)", b"(6, 21, 23)")
            for bad in (new_rust, changed, changed_origin, old_rust + old_rust):
                self.assertNotEqual(bad, old_rust)
                with self.subTest(name=name, bad=bad), self.assertRaises(ValueError):
                    l.render_locked_native_screen_slots(bad, before, after)
            port = root / "mods" / name
            (port / "src").mkdir(parents=True)
            (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n', encoding="utf-8")
            rule_path = port / "layouts-rules.json"
            rule_path.write_bytes(raw(before))
            (port / "maps-rules.json").write_bytes(raw({"namespace": "demo", "tags": ["demo:woods"]}))
            rows.append(dict(port=port, rule=rule_path, after=after, old_rust=old_rust, new_rust=new_rust))

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        git("init", "-q")
        manifest = root / "native-screens.json"
        manifest.write_bytes(raw([{"port": str(row["port"])} for row in rows]))
        entries = [dict(port=str(row["port"]), jar=str(archive)) for row in rows]
        with patch.object(port_modules, "ROOT", root):
            for row in rows:
                port = row["port"]
                port_modules.initial_modules(port, archive, ["layouts", "maps"], expected=digest, write=True)
                self.assertEqual((port / l.OUTPUT).read_bytes(), row["old_rust"])
                self.assertFalse((port / port_modules.LOCK).exists())
            for entry in entries:
                port_modules.refresh([entry], ("layouts", "maps"), write=True, explicit=True)
            for row in rows:
                port = row["port"]
                row["lock"] = (port / port_modules.LOCK).read_bytes()
                row["sibling"] = port / port_modules.output_path(port, "maps")
                row["sibling_raw"] = row["sibling"].read_bytes()
            revision = commit("protected visible slots and independent maps")
            git("update-ref", "refs/remotes/origin/main", revision)
            for row in rows:
                row["rule"].write_bytes(raw(row["after"]))
            commit("reviewed native screen bindings")
            command = ["--render-locked-native-screen-slots", str(manifest), "--prior-commit", revision, "--json"]
            rows[1]["sibling"].write_bytes(rows[1]["sibling_raw"] + b"\n")
            with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                port_modules.render_locked_native_screen_slots(
                    [{"port": str(row["port"])} for row in rows], revision, write=True)
            rows[1]["sibling"].write_bytes(rows[1]["sibling_raw"])
            for row in rows:
                self.assertEqual((row["port"] / l.OUTPUT).read_bytes(), row["old_rust"])
                self.assertEqual((row["port"] / port_modules.LOCK).read_bytes(), row["lock"])
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(command), 1)
            receipt = json.loads(preview.getvalue())
            self.assertFalse(receipt["fresh_archive_verified"])
            self.assertEqual(len(receipt["ports"]), 3)
            for row in receipt["ports"]:
                self.assertFalse(row["fresh_archive_verified"])
                self.assertEqual(row["changes"], [l.OUTPUT, port_modules.LOCK])
            with redirect_stdout(io.StringIO()) as applied:
                self.assertEqual(port_batch.main(command + ["--write"]), 0)
            self.assertEqual(json.loads(applied.getvalue()), receipt)
            with redirect_stdout(io.StringIO()) as no_change:
                self.assertEqual(port_batch.main(command), 0)
            self.assertEqual([row["changes"] for row in json.loads(no_change.getvalue())["ports"]], [[], [], []])
            for row in rows:
                port = row["port"]
                self.assertEqual((port / l.OUTPUT).read_bytes(), row["new_rust"])
                self.assertEqual(row["sibling"].read_bytes(), row["sibling_raw"])
                actual = json.loads((port / port_modules.LOCK).read_bytes())
                previous = json.loads(row["lock"])
                selection = actual["modules"].pop("layouts")
                previous["modules"].pop("layouts")
                self.assertEqual(actual, previous)
                self.assertEqual(selection["sha256"], sha(row["new_rust"]))
                self.assertEqual(selection["rules"], {"layouts-rules.json": sha(raw(row["after"]))})
            self.assertTrue(all(not row["changes"] for row in port_modules.refresh(entries)))

    def test_inherited_menu_uses_initialized_inventory_not_a_field_spelling(self):
        base = MENU_IMPORTS + """
        abstract class PanelBase<T> extends AbstractContainerMenu {
            Inventory pack; net.minecraft.world.entity.player.Player actor; T contents;
            PanelBase(MenuType t,int id,Inventory inv,T source){super(t,id); setup(inv,source);}
            void setup(Inventory inv,T source) {
                actor=inv.player; pack=inv; contents=source; accept(contents); bind();
            }
            abstract void accept(T source); abstract void bind();
            void appendPlayer(){""" + PLAYER_SLOTS.replace("player", "pack") + "}}"
        child = MENU_IMPORTS + """
        class Tray extends PanelBase<Rack> {
            Tray(MenuType t,int id,Inventory inv,Rack rack){super(t,id,inv,rack);}
            void accept(Rack rack) {}
            void bind(){Container source=((Rack)contents).bank;
                addSlot(new Slot(source,0,45,31));appendPlayer();}
        }"""
        archive = self.menu_jar({
            "demo/PanelBase":base, "demo/Tray":child,
            "demo/Changed":child.replace("Tray","Changed").replace("void accept(Rack rack) {}",
                        "void accept(Rack rack) {pack=null;}"),
            "demo/Rack":"class Rack { net.minecraft.world.Container bank; }",
            "net/minecraft/world/entity/player/Inventory":"""public class Inventory
                implements net.minecraft.world.Container {public Player player;}""",
            "net/minecraft/world/entity/player/Player":"public class Player {}"})
        def read(name):
            rule = {"entry":["demo/"+name,"bind","()V"], "banks":[[0,0,1]], "classes":["demo/PanelBase"]}
            return port_layouts.select(archive,{"device_slots":{"TRAY":rule}})["device_slots"]["TRAY"]
        self.assertEqual(read("Tray"), {"slots":[[0,45,31]], "inventory":[8,84,142]})
        with self.assertRaises(ValueError):
            read("Changed")

    def test_intermediary_device_layout_preserves_mod_owners(self):
        alias = "net/minecraft/class_1263"
        owner = "example/" + alias
        signature = f"(L{alias};L{owner};)V"
        key = (owner, "hold", signature)
        result = port_menu_slots.intermediary({key:[("NEW", alias),("NEW", owner)]})
        bank = port_menu_slots.CONTAINER
        self.assertEqual(result, {(owner, "hold", f"(L{bank};L{owner};)V"):[
            ("NEW", bank), ("NEW", owner)]})
        with self.assertRaises(ValueError):
            port_menu_slots.physical_rules({"1_BAD":{}})

    def test_fixed_inventory_slots_and_refused_geometry(self):
        screen = SCREEN.replace("Screen(AbstractContainerMenu", "Screen(Box").replace("176, 220", "176, 166")
        screen = screen.replace("class Screen extends Base {", """class Screen extends Base {
            final net.minecraft.resources.Identifier texture =
                net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "textures/gui/box.png");""")
        classes = {"demo/Base": SCREEN.split("class Screen extends")[0]}
        panel = screen.split("class Base {")[0] + screen[screen.index("class Screen extends"):]
        for name, menu in {"Box": MENU, "Shift": MENU.replace("61 +", "62 +"),
                           "Dynamic": MENU.replace("61 +", "windowId +"),
                           "Overlap": MENU.replace("61 +", "8 +").replace("17 +", "84 +")}.items():
            classes[f"demo/{name}"] = menu.replace("Box", name)
            classes[f"demo/{name}Screen"] = panel.replace("Box", name).replace("Screen", name + "Screen")
        archive = self.menu_jar(classes)

        def extract(name, count=9):
            menu = dict(menu=f"demo/{name}", screen=f"demo/{name}Screen", rows=1, slots=list(range(count)))
            return port_layouts.select(archive, {"menus": {"demo:box": menu}})

        source = extract("Box")
        slots = source["menus"]["demo:box"]
        self.assertEqual(slots["slots"][8], dict(index=8, x=97, y=53))
        self.assertEqual(slots["inventory"], dict(x=8, y=84, hotbarY=142))
        self.assertIn("assets/demo/textures/gui/box.png", source["watched"])
        path = self.root / "resources/assets/demo/moddedmc/screens.json"
        path.parent.mkdir(parents=True)
        native = json.loads(json.dumps(slots))
        native["slots"][0]["frame"] = "box"
        path.write_text(json.dumps({"box": native}))
        port_menu_slots.check(self.root, source["menus"])
        for wrong in (False, 5):
            native["slots"][0]["index"] = wrong
            path.write_text(json.dumps({"box": native}))
            with self.assertRaisesRegex(ValueError, "review native screen geometry"):
                port_menu_slots.check(self.root, source["menus"])
        with self.assertRaisesRegex(ValueError, "changed release menu slots"):
            port_layouts.check_update(source, extract("Shift"))
        with self.assertRaisesRegex(ValueError, "slot count"):
            extract("Box", 1)
        with self.assertRaisesRegex(ValueError, "unknown registry table value"):
            extract("Dynamic")
        with self.assertRaisesRegex(ValueError, "overlapping"):
            extract("Overlap")

    def test_screen_owned_samples_and_shared_inventory(self):
        gui = "net/minecraft/client/gui/"
        classes = {
            "net/minecraft/network/chat/Component": """public class Component {
                public static MutableComponent translatable(String key) { return null; }
            }""",
            "net/minecraft/network/chat/MutableComponent": "public class MutableComponent extends Component {}",
            "net/minecraft/world/item/ItemStack": "public class ItemStack { public int getCount() { return 1; } }",
            "com/google/common/collect/Lists": """public class Lists {
                public static <T> java.util.ArrayList<T> newArrayList() { return null; }
            }""",
            gui + "Font": "public class Font {}",
            gui + "GuiGraphicsExtractor": "public class GuiGraphicsExtractor {}",
            gui + "components/events/GuiEventListener": "public interface GuiEventListener {}",
            gui + "components/Button": """
                import net.minecraft.client.gui.components.events.GuiEventListener;
                public class Button implements GuiEventListener {
                public interface OnPress { void onPress(Button b); }
                public interface CreateNarration {}
                public Button(int x, int y, int w, int h, net.minecraft.network.chat.Component c,
                              OnPress p, CreateNarration n) {}
            }""",
            gui + "screens/inventory/AbstractContainerScreen": """
                import net.minecraft.client.gui.components.events.GuiEventListener;
                public class AbstractContainerScreen {
                    protected int leftPos, topPos;
                    protected net.minecraft.client.gui.Font font;
                    public AbstractContainerScreen(net.minecraft.world.inventory.AbstractContainerMenu menu,
                        net.minecraft.world.entity.player.Inventory inventory, net.minecraft.network.chat.Component title) {}
                    protected <T extends GuiEventListener> T addRenderableWidget(T button) { return button; }
                }""",
            "demo/Base": MENU_IMPORTS + """
                class Base extends AbstractContainerMenu {
                    Base(int id) { super(null, id); }
                    void bind(Inventory player) {""" + PLAYER_SLOTS + """
                    }
                }""",
            "demo/Box": """
                import net.minecraft.client.gui.*;
                import net.minecraft.client.gui.components.Button;
                import net.minecraft.network.chat.Component;
                import net.minecraft.world.item.ItemStack;
                import net.minecraft.world.entity.player.Inventory;
                class Box extends Base {
                    Handler handler;
                    Box(int id, Inventory player) { super(id); bind(player); }
                }
                class Handler { ItemStack getStackInSlot(int slot) { return null; } }
                class Ghost {
                    Ghost(Object parent, ItemStack item, int x, int y, int count, int left, int top, boolean shown) {}
                    void drawSlot(GuiGraphicsExtractor g, Font font, int x, int y) {}
                }
                class Toggle extends Button {
                    Toggle(int x, int y, String key, OnPress p, CreateNarration n) {
                        super(x, y, 16, 16, Component.translatable(key), p, n);
                    }
                }""",
        }
        screen = """
            import net.minecraft.client.gui.*;
            import net.minecraft.client.gui.components.Button;
            import net.minecraft.network.chat.Component;
            import net.minecraft.world.entity.player.Inventory;
            class GridView extends net.minecraft.client.gui.screens.inventory.AbstractContainerScreen {
                final net.minecraft.resources.Identifier image =
                    net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "textures/gui/box.png");
                static Button.CreateNarration DEFAULT_NARRATION;
                Box box;
                Toggle toggle;
                java.util.List<Ghost> cells;
                GridView(Box box, Inventory player, Component title) { super(box, player, title); this.box = box; }
                void init() {
                    toggle = addRenderableWidget(new Toggle(leftPos+9, topPos+5, "=", b -> {}, DEFAULT_NARRATION));
                }
                void extractBackground(GuiGraphicsExtractor g, int mx, int my, float f) {
                    cells = com.google.common.collect.Lists.newArrayList();
                    int index = 0;
                    for (int y = 0; y < 2; y++) for (int x = 0; x < 9; x++) {
                        var item = box.handler.getStackInSlot(index++);
                        cells.add(new Ghost(this, item, leftPos+8+x*18, topPos+40+y*18,
                                            item.getCount(), leftPos, topPos, true));
                    }
                    for (var cell : cells) cell.drawSlot(g, font, mx, my);
                }
            }"""
        for name, source in {"GridView": screen, "Absolute": screen.replace("leftPos+8", "8"),
                             "Repeated": screen.replace("index++", "x"),
                             "Changed": screen.replace("leftPos+9", "leftPos+10"),
                             "Invalid": screen.replace("item.getCount()", "1")}.items():
            classes["demo/" + name] = source.replace("GridView", name)
        jar = self.menu_jar(classes)

        def read(name="GridView", **extra):
            rule = dict(menu="demo/Box", inventory="demo/Base", screen="demo/" + name, ghost="demo/Ghost",
                        rows=3, slots=list(range(18)), widget="demo/Toggle", buttons={"toggle": 19}, **extra)
            return port_layouts.select(jar, {"menus": {"demo:box": rule}})

        source = read()
        panel = source["menus"]["demo:box"]
        self.assertEqual(panel["slots"][-1], dict(index=17, x=152, y=58))
        self.assertEqual(panel["inventory"], dict(x=8, y=84, hotbarY=142))
        self.assertEqual(panel["buttons"], [dict(slot=19, x=9, y=5, width=16, height=16)])
        for name in ("Toggle", "Base", "Ghost"):
            self.assertIn(f"demo/{name}.class", source["watched"])
        with self.assertRaisesRegex(ValueError, "changed release menu slots"):
            port_layouts.check_update(source, read("Changed"))
        for name in ("Absolute", "Repeated", "Invalid"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                read(name)
        with self.assertRaisesRegex(ValueError, "conflicting"):
            read(fixed=[[19, 30, 5]])
        with self.assertRaisesRegex(ValueError, "overlapping"):
            read(fixed=[[20, 8, 40]])

    def test_reproduce_and_guard_bound_geometry(self):
        old = self.jar("old")
        report = port_layouts.select(old, RULES)
        self.assertEqual(report["sizes"], dict(SMALL=[9, 3], TALL=[9, 8], WIDE=[20, 12], FRAME=[176, 220]))
        port = self.root / "native"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "demo"\n')
        (port / "layouts-rules.json").write_text(json.dumps(RULES))
        (port / port_layouts.OUTPUT).write_bytes(port_layouts.module(report))
        port_modules.refresh([dict(jar=old, port=port)], ["layouts"], write=True, explicit=True)
        receipt = (port / port_modules.LOCK).read_bytes()
        new = self.jar("new", GRID.replace("return 12", "return 13"))
        with self.assertRaisesRegex(ValueError, "WIDE: review layout"):
            port_modules.refresh([dict(jar=new, against=old, port=port)], write=True, explicit=True)
        self.assertEqual((port / port_modules.LOCK).read_bytes(), receipt)
        changed = self.jar("watched", screen=SCREEN.replace("class Base {", "class Base { int y = 6;"))
        with self.assertRaisesRegex(ValueError, "Base.class: review layout"):
            port_layouts.check_update(report, port_layouts.select(changed, RULES))

    def test_refuse_unreviewed_sizes_and_dynamic_constructors(self):
        jar = self.jar("bad", GRID.replace("SMALL, TALL", "TALL, SMALL"),
                       SCREEN.replace("176, 220", "176, title.hashCode()"))
        with self.assertRaisesRegex(ValueError, "binding or order"):
            port_layouts.select(jar, RULES)
        with self.assertRaisesRegex(ValueError, "literal width"):
            port_layouts.select(jar, dict(screens=RULES["screens"]))

    def test_extract_reviewed_sprite_regions_and_guard_atlas_updates(self):
        policy = dict(sprites=dict(owner="demo/Grid", u="cols", v="rows", atlas="demo:textures/gui/tabs.png",
                                   variants=["SMALL", "TALL", "WIDE"], regions={"SMALL": [7, 9], "TALL": [7, 8]}))
        jar = self.jar("icons")
        with self.assertRaisesRegex(ValueError, "missing or oversized"):
            port_layouts.select(jar, policy)
        for name, width, depth in (("16", 16, 8), ("32", 32, 8), ("changed", 16, 16)):
            path = self.root / f"icons-{name}.jar"
            path.write_bytes((self.root / "icons.jar").read_bytes())
            with zipfile.ZipFile(path, "a") as archive:
                header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">IIB", width, 16, depth)
                archive.writestr("assets/demo/textures/gui/tabs.png", header)
        old = self.root / "icons-16.jar"
        result = port_layouts.select(old, policy)
        self.assertEqual(result["sizes"], dict(ICON_ATLAS=[16, 16], ICON_SMALL=[9, 3, 7, 9], ICON_TALL=[9, 8, 7, 8]))
        self.assertIn(b"ICON_SMALL: [u16; 4] = [9, 3, 7, 9]", port_layouts.module(result))
        with self.assertRaisesRegex(ValueError, "review layout"):
            port_layouts.check_update(result, port_layouts.select(self.root / "icons-32.jar", policy))
        changed = port_layouts.select(self.root / "icons-changed.jar", policy)
        self.assertEqual(result["sizes"], changed["sizes"])
        with self.assertRaisesRegex(ValueError, "tabs.png: review layout"):
            port_layouts.check_update(result, changed)
        policy["sprites"]["regions"]["TALL"] = [7, 9]
        with self.assertRaisesRegex(ValueError, "outside atlas"):
            port_layouts.select(old, policy)
        policy["sprites"]["regions"] = {"REMOVED": [1, 1]}
        with self.assertRaisesRegex(ValueError, "reviewed regions"):
            port_layouts.select(old, policy)

class PhysicalBankPairTest(JavaFixture):
    def sources(self, *, resized=False):
        l = port_layouts
        classes = {
            l.HANDLER_IFACE: "public interface IItemHandlerModifiable { int getSlots(); }",
            l.HANDLER: """
                public class ItemStackHandler implements IItemHandlerModifiable {
                    private int slots;
                    public ItemStackHandler(int slots) { this.slots = slots; }
                    public int getSlots() { return slots; }
                    public void setSize(int size) { slots = size; }
                    public boolean isItemValid(int slot, net.minecraft.world.item.ItemStack item) { return true; }
                }""",
            l.SYNCED_BE: "public class SyncedBlockEntity {}",
            l.SMART_CONTAINER: """
                import net.neoforged.neoforge.items.IItemHandlerModifiable;
                public class ItemHandlerContainer {
                    protected final IItemHandlerModifiable inv;
                    public ItemHandlerContainer(IItemHandlerModifiable inv) { this.inv = inv; }
                }""",
            l.SMART_INVENTORY: """
                import com.simibubi.create.foundation.blockEntity.*;
                import net.neoforged.neoforge.items.*;
                import net.minecraft.world.item.ItemStack;
                import java.util.function.BiPredicate;
                public class SmartInventory extends ItemHandlerContainer {
                    protected boolean insertionAllowed, extractionAllowed, stackNonStackables;
                    protected SyncedStackHandler wrapped;
                    protected int stackSize;
                    public SmartInventory(int slots, SyncedBlockEntity be, int stackSize, boolean nonStackables) {
                        this(new SyncedStackHandler(slots, be, nonStackables, stackSize), stackSize, nonStackables);
                    }
                    public SmartInventory(IItemHandlerModifiable inv, int stackSize, boolean nonStackables) {
                        super(inv);
                        this.stackNonStackables = nonStackables;
                        insertionAllowed = true;
                        extractionAllowed = true;
                        this.stackSize = stackSize;
                        this.wrapped = (SyncedStackHandler)inv;
                    }
                    public SmartInventory forbidInsertion() { insertionAllowed = false; return this; }
                    public SmartInventory withMaxStackSize(int maxStackSize) {
                        stackSize = maxStackSize; wrapped.stackSize = maxStackSize; return this;
                    }
                    public int getSlots() { return inv.getSlots(); }
                    protected static class SyncedStackHandler extends ItemStackHandler {
                        private SyncedBlockEntity blockEntity;
                        private boolean stackNonStackables;
                        private int stackSize;
                        private BiPredicate<Integer,ItemStack> isValid = super::isItemValid;
                        public SyncedStackHandler(int slots, SyncedBlockEntity be, boolean nonStackables, int stackSize) {
                            super(slots);
                            this.blockEntity = be;
                            this.stackNonStackables = nonStackables;
                            this.stackSize = stackSize;
                        }
                    }
                }""",
            l.MC_ITEM: "public class ItemStack { public static final ItemStack EMPTY = new ItemStack(); }",
            l.MC_LIST: """
                public class NonNullList<T> {
                    public static <T> NonNullList<T> withSize(int size, T value) { return new NonNullList<>(); }
                }""",
            l.MC_RANDOM_CONTAINER: "public class RandomizableContainerBlockEntity {}",
            l.RS_RESOURCE: "public record ResourceAmount(long amount) {}",
            l.RS_KEY: "public interface ResourceKey {}",
            l.RS_FACTORY: "public interface ResourceFactory {}",
            l.RS_CONTAINER: "public interface ResourceContainer { int size(); }",
            l.RS_API: """
                import java.util.Set;
                import com.refinedmods.refinedstorage.common.api.support.resource.ResourceFactory;
                public interface RefinedStorageApi {
                    RefinedStorageApi INSTANCE = null;
                    ResourceFactory getItemResourceFactory();
                    Set<ResourceFactory> getAlternativeResourceFactories();
                }""",
            l.RS_FILTER: """
                import java.util.function.Consumer;
                import com.refinedmods.refinedstorage.common.api.support.resource.ResourceContainer;
                public final class FilterWithFuzzyMode {
                    private final ResourceContainer filterContainer;
                    private FilterWithFuzzyMode(ResourceContainer filterContainer, Runnable changeListener,
                                                Consumer<?> unique, Consumer<?> listener) {
                        this.filterContainer = filterContainer;
                    }
                    public ResourceContainer getFilterContainer() { return filterContainer; }
                    public static FilterWithFuzzyMode create(ResourceContainer resourceContainer,
                                                              Runnable changeListener) {
                        return new FilterWithFuzzyMode(resourceContainer, changeListener, null, null);
                    }
                }""",
            "trial/Resources": """
                import java.util.Set;
                import java.util.function.ToLongFunction;
                import com.refinedmods.refinedstorage.api.resource.*;
                import com.refinedmods.refinedstorage.common.api.support.resource.*;
                import net.minecraft.world.item.ItemStack;
                public class Resources implements ResourceContainer {
                    private final ResourceAmount[] slots;
                    private final ItemStack[] stackRepresentations;
                    public Resources(int size, ToLongFunction<ResourceKey> max, ResourceFactory primary, Set<?> extra) {
                        this.slots = new ResourceAmount[size];
                        this.stackRepresentations = new ItemStack[size];
                    }
                    public int size() { return slots.length; }
                }""",
        }
        for variant, input_width, output_width, logical, declared in (
                ("Good", 6, 6, 7, 8), ("Bad", 6, 5, 7, 8)):
            basin, bank = variant + "Basin", variant + "BasinInventory"
            trough, iface, exported = variant + "Trough", variant + "Interface", variant + "Exported"
            classes[f"trial/{basin}"] = f"""
                import com.simibubi.create.foundation.blockEntity.SyncedBlockEntity;
                import com.simibubi.create.foundation.item.SmartInventory;
                public class {basin} extends SyncedBlockEntity {{
                    public {bank} inputInventory;
                    protected SmartInventory outputInventory;
                    public {basin}() {{
                        inputInventory = new {bank}({input_width}, this);
                        outputInventory = new {bank}({output_width}, this).forbidInsertion().withMaxStackSize(64);
                    }}
                }}"""
            classes[f"trial/{bank}"] = f"""
                import com.simibubi.create.foundation.item.SmartInventory;
                public class {bank} extends SmartInventory {{
                    private {basin} blockEntity;
                    public {bank}(int slots,{basin} be) {{ super(slots,be,64,true); this.blockEntity=be; }}
                }}"""
            classes[f"trial/{trough}"] = f"""
                import net.minecraft.core.NonNullList;
                import net.minecraft.world.item.ItemStack;
                import net.minecraft.world.level.block.entity.RandomizableContainerBlockEntity;
                public class {trough} extends RandomizableContainerBlockEntity {{
                    private NonNullList<ItemStack> stacks;
                    public {trough}() {{ stacks = NonNullList.withSize({logical}, ItemStack.EMPTY); }}
                    public int getContainerSize() {{ return {logical if variant == "Good" else logical + 1}; }}
                    public void setItems(NonNullList<ItemStack> items) {{ stacks = items; }}
                }}"""
            classes[f"trial/{iface}"] = f"""
                import com.refinedmods.refinedstorage.api.resource.ResourceKey;
                import com.refinedmods.refinedstorage.common.api.RefinedStorageApi;
                import com.refinedmods.refinedstorage.common.api.support.resource.ResourceContainer;
                import com.refinedmods.refinedstorage.common.support.FilterWithFuzzyMode;
                public class {iface} {{
                    private static final int EXPORT_SLOTS = {declared};
                    private final FilterWithFuzzyMode filter;
                    private final {exported} exportedResources;
                    public {iface}() {{
                        filter = FilterWithFuzzyMode.create(createFilterContainer(), this::setChanged);
                        exportedResources = createExportedResourcesContainer(filter);
                    }}
                    private void setChanged() {{}}
                    public static long getTransferQuota(ResourceKey r) {{ return 0; }}
                    static ResourceContainer createFilterContainer() {{
                        return new Resources(EXPORT_SLOTS, {iface}::getTransferQuota,
                            RefinedStorageApi.INSTANCE.getItemResourceFactory(),
                            RefinedStorageApi.INSTANCE.getAlternativeResourceFactories());
                    }}
                    static {exported} createExportedResourcesContainer(FilterWithFuzzyMode filter) {{
                        return new {exported}(EXPORT_SLOTS{"" if variant == "Good" else " + 1"}, filter);
                    }}
                }}"""
            classes[f"trial/{exported}"] = f"""
                import com.refinedmods.refinedstorage.common.api.RefinedStorageApi;
                import com.refinedmods.refinedstorage.common.support.FilterWithFuzzyMode;
                public class {exported} extends Resources {{
                    private final FilterWithFuzzyMode filter;
                    public {exported}(int size,FilterWithFuzzyMode filter) {{
                        super(size, {iface}::getTransferQuota,
                            RefinedStorageApi.INSTANCE.getItemResourceFactory(),
                            RefinedStorageApi.INSTANCE.getAlternativeResourceFactories());
                        this.filter = filter;
                    }}
                    public int getSlots() {{ return size(); }}
                }}"""
        if resized:
            classes[l.SMART_INVENTORY] = classes[l.SMART_INVENTORY].replace(
                "this.wrapped = (SyncedStackHandler)inv;", "this.wrapped = (SyncedStackHandler)inv; wrapped.setSize(1);")
        self.compile_fixture(classes)

    def policy(self, variant):
        return {"constructor_widths": {
            "BASIN_SLOTS": dict(kind="smart_inventory_pair", owner=f"trial/{variant}Basin",
                                delegate=f"trial/{variant}BasinInventory",
                                fields=["inputInventory", "outputInventory"]),
            "TROUGH_SLOTS": dict(kind="logical_empty_list", field=[f"trial/{variant}Trough", "stacks"]),
            "INTERFACE_SLOTS": dict(kind="resource_array_pair", owner=f"trial/{variant}Interface",
                                    delegate=f"trial/{variant}Exported", container="trial/Resources"),
        }}

    def jar(self, variant, *, shadow=False):
        jar = self.root / (variant + ("-shadow" if shadow else "") + ".jar")
        policy = self.policy(variant)
        owners = {owner for rule in policy["constructor_widths"].values()
                  for owner in port_layouts.width_sources(rule)}
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            for owner in sorted(owners | ({port_layouts.MC_ITEM} if shadow else set())):
                path = owner + ".class"
                archive.write(self.root / path, path)
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def test_real_paired_logical_and_forwarded_capacity_values_are_not_hardcoded(self):
        self.sources()
        jar, digest = self.jar("Good")
        chosen = port_layouts.select(jar, self.policy("Good"), expected=digest)
        self.assertEqual(chosen["constructor_widths"],
                         dict(BASIN_SLOTS=6, TROUGH_SLOTS=7, INTERFACE_SLOTS=8))
        generated = port_layouts.module(chosen)
        for name, width in chosen["constructor_widths"].items():
            self.assertIn(f"pub(crate) const {name}: usize = {width};".encode(), generated)
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_layouts.select(jar, self.policy("Good"), expected="0" * 64)

    def test_real_mismatched_allocations_and_dependency_shadow_fail_closed(self):
        self.sources()
        jar, digest = self.jar("Bad")
        for name, rule in self.policy("Bad")["constructor_widths"].items():
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "differ"):
                port_layouts.select(jar, {"constructor_widths": {name: rule}}, expected=digest)
        shadowed, pin = self.jar("Good", shadow=True)
        with self.assertRaisesRegex(ValueError, "shadows a selected inventory dependency"):
            port_layouts.select(shadowed, self.policy("Good"), expected=pin)
        self.sources(resized=True)
        resized, pin = self.jar("Good")
        basin = self.policy("Good")["constructor_widths"]["BASIN_SLOTS"]
        with self.assertRaisesRegex(ValueError, "without changing width"):
            port_layouts.select(resized, {"constructor_widths": {"BASIN_SLOTS": basin}}, expected=pin)

    def test_real_forge_srg_logical_banks_require_one_complete_alias_tuple(self):
        l = port_layouts
        classes = {
            l.MC_ITEM: """
                public class ItemStack {
                    public static final ItemStack EMPTY = new ItemStack();
                    public static final ItemStack f_41583_ = EMPTY;
                }""",
            l.MC_LIST: """
                public class NonNullList<T> {
                    public static <T> NonNullList<T> withSize(int size, T value) {
                        return new NonNullList<>();
                    }
                    public static <T> NonNullList<T> m_122780_(int size, T value) {
                        return new NonNullList<>();
                    }
                }""",
            l.MC_RANDOM_CONTAINER: "public class RandomizableContainerBlockEntity {}",
        }
        for name, allocated, logical, empty, allocate, extra in (
                ("Metal", 21, 21, "f_41583_", "m_122780_", ""),
                ("Ginger", 5, 5, "f_41583_", "m_122780_", ""),
                ("WrongWidth", 9, 10, "f_41583_", "m_122780_", ""),
                ("Mixed", 9, 9, "EMPTY", "withSize", ""),
                ("Ambiguous", 9, 9, "f_41583_", "m_122780_",
                 "public int getContainerSize() { return 9; }")):
            classes[f"trial/{name}"] = f"""
                import net.minecraft.core.NonNullList;
                import net.minecraft.world.item.ItemStack;
                import net.minecraft.world.level.block.entity.RandomizableContainerBlockEntity;
                public class {name} extends RandomizableContainerBlockEntity {{
                    private NonNullList<ItemStack> items = NonNullList.{allocate}({allocated}, ItemStack.{empty});
                    public {name}() {{}}
                    public int m_6643_() {{ return {logical}; }}
                    public void setItems(NonNullList<ItemStack> items) {{ this.items = items; }}
                    {extra}
                }}"""
        self.compile_fixture(classes)

        def run(names, shadow=False):
            policy = {"constructor_widths": {
                name.upper() + "_SLOTS": dict(kind="logical_empty_list", field=[f"trial/{name}", "items"])
                for name in names}}
            jar = self.root / ("legacy-" + "-".join(names) + ("-shadow" if shadow else "") + ".jar")
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
                owners = [f"trial/{name}" for name in names]
                if shadow:
                    owners.append(l.MC_LIST)
                for owner in owners:
                    path = owner + ".class"
                    archive.write(self.root / path, path)
            return l.select(jar, policy, expected=hashlib.sha256(jar.read_bytes()).hexdigest())

        chosen = run(["Metal", "Ginger"])
        self.assertEqual(chosen["constructor_widths"], dict(METAL_SLOTS=21, GINGER_SLOTS=5))
        for name, width in chosen["constructor_widths"].items():
            self.assertIn(f"pub(crate) const {name}: usize = {width};".encode(), l.module(chosen))
        for name, message in (("WrongWidth", "differ"), ("Mixed", "allocation or owning receiver"),
                              ("Ambiguous", "one literal logical container size")):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, message):
                run([name])
        with self.assertRaisesRegex(ValueError, "shadows a selected inventory dependency"):
            run(["Metal"], shadow=True)

