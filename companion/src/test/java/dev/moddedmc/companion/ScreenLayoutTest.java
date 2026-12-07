package dev.moddedmc.companion;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenLayoutTest {
    @Test
    void siegeReleaseWorkshopUsesSourceCoordinatesAndControlSlots() throws Exception {
        String json = Files.readString(Path.of("../mods/siege-weapons/resources/assets/"
                + "siegeweapons/moddedmc/screens.json"));
        var layout = ScreenLayout.parse(json, "release_workshop");
        assertNotNull(layout);
        assertEquals(176, layout.width());
        assertEquals(223, layout.height());
        assertEquals("textures/gui/siege_table.png", layout.texture());
        assertEquals(new ScreenLayout.Inventory(8, 84, 142), layout.inventory());
        assertEquals(List.of(16, 17, 6), layout.buttons().stream().map(ScreenLayout.Button::slot).toList());
        assertTrue(layout.buttons().stream().allMatch(ScreenLayout.Button::vanilla));
        assertEquals(List.of(9, 10, 11, 12, 13, 14, 15), layout.buttons().getLast().requiredSlots());
        assertEquals(110, layout.colorBars().getFirst().width());
        assertEquals(7, layout.rotatingPreview().slot());
        assertEquals(6, layout.rotatingPreview().choices().size());
        assertEquals("siegeweapons:siege_table_container", layout.menuId());
        assertEquals(layout.menuId(), ScreenLayout.parse(json, "workshop").menuId());
        assertEquals("siegeweapons:small_horse_cart_container", ScreenLayout.parse(json, "cart").menuId());
        assertNull(ScreenLayout.parse(json.replace("siegeweapons:siege_table_container", "Invalid ID"), "release_workshop"));
        assertEquals(6.25f, layout.rotatingPreview().choices().get("siegeweapons:catapult_item").scale());
        assertNull(ScreenLayout.parse(json.replace("\"degreesPerTick\": 1", "\"degreesPerTick\": 100"), "release_workshop"));
        assertNull(ScreenLayout.parse(json.replace("\"requiredSlots\": [9", "\"requiredSlots\": [8"), "release_workshop"));
        assertNotNull(ScreenLayout.parse(json, "workshop"));
    }
    @Test
    void ivyEquipmentAndStorageRetainNativeSlots() throws Exception {
        var layout = ScreenLayout.parse(crucible(), "ivy_inventory");
        assertNotNull(layout);
        assertEquals(36, layout.containerSlots());
        assertEquals(32, layout.slots().size());
        assertEquals(new ScreenLayout.Position(4, 77, 61, null), layout.slots().get(4));
        assertEquals(new ScreenLayout.Position(9, 8, 83, null), layout.slots().get(5));
        assertEquals(new ScreenLayout.Position(35, 152, 119, null), layout.slots().getLast());
        assertEquals(210, layout.inventory().hotbarY());
        assertEquals(5, layout.stateSlot());
        assertEquals(28, layout.preview().scale());
        assertEquals("health", layout.vitals().getFirst().kind());
        assertEquals("armor", layout.vitals().getLast().kind());
        assertNull(ScreenLayout.parse(crucible().replace("\"scale\": 28", "\"scale\": 0"), "ivy_inventory"));
    }

    @Test
    void cookingPotHintOnlyReferencesAVisibleContainerSlot() throws Exception {
        String json = Files.readString(Path.of("../mods/farmersdelight/resources/assets/"
                + "farmersdelight/moddedmc/screens.json"));
        var layout = ScreenLayout.parse(json, "cooking_pot");
        assertNotNull(layout);
        assertTrue(layout.layers().get(1).horizontal());
        assertEquals(7, layout.layers().getLast().emptySlot());
        assertNull(ScreenLayout.parse(json.replace("\"emptySlot\": 7", "\"emptySlot\": 9"), "cooking_pot"));
    }

    @Test
    void easyVillagersLayoutsKeepMachineAndControlSlots() throws Exception {
        String json = Files.readString(Path.of("../mods/easy-villagers/resources/assets/"
                + "easy_villagers/moddedmc/screens.json"));
        var trader = ScreenLayout.parse(json, "auto_trader");
        assertNotNull(trader);
        assertEquals(List.of(13, 17), trader.buttons().stream().map(ScreenLayout.Button::slot).toList());
        assertEquals("exhausted", trader.layers().getFirst().visibleWhen());
        assertEquals(64, trader.buttonAtlas(trader.buttons().getFirst()).width());
        assertNull(ScreenLayout.parse(json.replace("\"atlas\": \"arrows\"", "\"atlas\": \"unknown\""), "auto_trader"));
        var viewer = ScreenLayout.parse(json, "inventory_viewer");
        assertNotNull(viewer);
        assertEquals(List.of(11, 10, 9, 8), viewer.slots().subList(8, 12).stream()
                .map(ScreenLayout.Position::index).toList());
        for (String id : List.of("breeder", "incubator", "converter", "output")) {
            assertNotNull(ScreenLayout.parse(json, id), id);
        }
    }

    private static String crucible() throws Exception {
        return Files.readString(Path.of("../mods/saints-dragons/resources/assets/saintsdragons/moddedmc/screens.json"));
    }

    @Test
    void releaseLayoutPreservesServerSlotIds() throws Exception {
        var layout = ScreenLayout.parse(crucible(), "draconic_crucible");
        assertNotNull(layout);
        assertEquals(176, layout.width());
        assertEquals(208, layout.height());
        assertEquals(27, layout.containerSlots());
        assertEquals(15, layout.stateSlot());
        assertEquals(11, layout.slots().size());
        assertEquals(new ScreenLayout.Position(6, 80, 21, null), layout.slots().getFirst());
        assertEquals(new ScreenLayout.Position(20, 98, 96, "processing"), layout.slots().getLast());
        assertEquals(15, layout.buttons().getFirst().slot());
        assertEquals(56, layout.layers().get(1).height());
        assertTrue(layout.labels().isEmpty());
    }

    @Test
    void malformedOrIncompatibleLayoutsFailClosed() throws Exception {
        String json = crucible();
        assertNull(ScreenLayout.parse(json, "unknown"));
        assertNull(ScreenLayout.parse("{broken", "draconic_crucible"));
        assertNull(ScreenLayout.parse(json.replace("\"version\": 1", "\"version\": 2"), "draconic_crucible"));
        assertNull(ScreenLayout.parse(json.replace("\"index\": 4", "\"index\": 6"), "draconic_crucible"));
        assertNull(ScreenLayout.parse(json.replace("\"x\": 80", "\"x\": 999999"), "draconic_crucible"));
        assertNull(ScreenLayout.parse(json.replace("textures/gui/", "textures/../"), "draconic_crucible"));
        assertNull(ScreenLayout.parse(json.replace("\"slot\": 15", "\"slot\": 6"), "draconic_crucible"));
    }
}
