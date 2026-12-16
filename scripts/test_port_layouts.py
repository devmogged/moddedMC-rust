"""Exercise shared switch targets and screen bindings against real class files."""

import json
import struct
import zipfile

import port_layouts
import port_menu_slots
import port_modules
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

MENU = """
import net.minecraft.world.Container;
import net.minecraft.world.inventory.*;
import net.minecraft.world.entity.player.Inventory;
class Box extends AbstractContainerMenu {
    Box(int windowId, Container inventory, Inventory player) {
        super(null, windowId);
        for (int i = 0; i < 9; i++)
            addSlot(new Slot(inventory, i, 61 + 18 * (i % 3), 17 + 18 * (i / 3)));
        for (int i = 0; i < 27; i++)
            addSlot(new Slot(player, i + 9, 8 + 18 * (i % 9), 84 + 18 * (i / 9)));
        for (int i = 0; i < 9; i++)
            addSlot(new Slot(player, i, 8 + 18 * i, 142));
    }
}"""


class LayoutTest(JavaFixture):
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

    def test_fixed_inventory_slots_and_refused_geometry(self):
        screen = SCREEN.replace("Screen(AbstractContainerMenu", "Screen(Box").replace("176, 220", "176, 166")
        screen = screen.replace("class Screen extends Base {", """class Screen extends Base {
            final net.minecraft.resources.Identifier texture =
                net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "textures/gui/box.png");""")
        classes = {
            "demo/Base": SCREEN.split("class Screen extends")[0],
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
        }
        panel = screen.split("class Base {")[0] + screen[screen.index("class Screen extends"):]
        for name, menu in {"Box": MENU, "Shift": MENU.replace("61 +", "62 +"),
                           "Dynamic": MENU.replace("61 +", "windowId +"),
                           "Overlap": MENU.replace("61 +", "8 +").replace("17 +", "84 +")}.items():
            classes[f"demo/{name}"] = menu.replace("Box", name)
            classes[f"demo/{name}Screen"] = panel.replace("Box", name).replace("Screen", name + "Screen")
        self.compile_fixture(classes)
        archive = self.root / "slots.jar"
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            for path in (self.root / "demo").glob("*.class"):
                jar.write(path, path.relative_to(self.root))
            jar.writestr("assets/demo/textures/gui/box.png",
                         b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + struct.pack(">II", 256, 256))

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
