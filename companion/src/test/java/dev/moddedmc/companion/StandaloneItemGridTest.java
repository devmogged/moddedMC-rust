package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.util.HexFormat;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtIo;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

final class StandaloneItemGridTest {
    private static final String LEGACY = """
            {"stock":{"version":2,"title":"Stock","width":180,"height":90,
              "texture":"textures/gui/demo.png","textureWidth":256,"textureHeight":256,
              "atlases":{"confirm":{"texture":"textures/gui/demo.png","width":16,"height":16}},
              "tabs":[],"lists":[],"labels":[],"layers":[],
              "controls":[{"atlas":"confirm","x":160,"y":70,"label":"Confirm","action":"apply"}]}}
            """;

    private static JsonObject layoutWithGrid() {
        var root = JsonParser.parseString(LEGACY).getAsJsonObject();
        root.getAsJsonObject("stock").add("itemGrids", JsonParser.parseString("""
                [{"source":"stock_rows","x":10,"y":20,"columns":3,"rows":2,"wheelAdjust":true,
                  "search":{"x":10,"y":5,"width":80,"height":12}}]
                """));
        return root;
    }

    @Test
    void schemaIsAdditiveAndRejectsMalformedOrOverlappingGridGeometry() {
        var old = StandaloneLayout.parse(LEGACY, "stock");
        assertNotNull(old);
        assertTrue(old.grids().isEmpty());
        assertEquals("apply", old.controls().getFirst().action());

        var root = layoutWithGrid();
        var layout = StandaloneLayout.parse(root.toString(), "stock");
        assertNotNull(layout);
        assertEquals("stock_rows", layout.grids().getFirst().source());
        assertEquals(63, layout.grids().getFirst().totalWidth());

        var overflow = layoutWithGrid();
        overflow.getAsJsonObject("stock").getAsJsonArray("itemGrids").get(0).getAsJsonObject()
                .addProperty("columns", Integer.MAX_VALUE);
        assertNull(StandaloneLayout.parse(overflow.toString(), "stock"));

        var overlap = layoutWithGrid();
        overlap.getAsJsonObject("stock").getAsJsonArray("itemGrids").get(0).getAsJsonObject()
                .getAsJsonObject("search").addProperty("y", 22);
        assertNull(StandaloneLayout.parse(overlap.toString(), "stock"));

        var duplicate = layoutWithGrid();
        var grids = duplicate.getAsJsonObject("stock").getAsJsonArray("itemGrids");
        grids.add(grids.get(0).deepCopy());
        assertNull(StandaloneLayout.parse(duplicate.toString(), "stock"));

        var controlOverlap = layoutWithGrid();
        controlOverlap.getAsJsonObject("stock").getAsJsonArray("controls").get(0).getAsJsonObject()
                .addProperty("x", 20);
        controlOverlap.getAsJsonObject("stock").getAsJsonArray("controls").get(0).getAsJsonObject()
                .addProperty("y", 24);
        assertNull(StandaloneLayout.parse(controlOverlap.toString(), "stock"));
    }

    private static String stack(String item, int marker) throws IOException {
        var tag = new CompoundTag();
        tag.putString("id", item);
        tag.putInt("count", 7);
        var custom = new CompoundTag();
        custom.putInt("Probe", marker);
        var components = new CompoundTag();
        components.put("minecraft:custom_data", custom);
        tag.put("components", components);
        var bytes = new ByteArrayOutputStream();
        try (var output = new DataOutputStream(bytes)) {
            NbtIo.write(tag, output);
        }
        return HexFormat.of().formatHex(bytes.toByteArray());
    }

    private static JsonObject row(String action, int marker, long count) throws IOException {
        var row = new JsonObject();
        row.addProperty("item", "fixture:copper_panel");
        row.addProperty("carrier", "minecraft:paper");
        row.addProperty("model", "fixture:copper_panel");
        row.addProperty("action", action);
        row.addProperty("label", "Copper Panel");
        row.addProperty("category", "Building");
        row.addProperty("count", count);
        row.addProperty("stack", stack("fixture:copper_panel", marker));
        return row;
    }

    @Test
    void exactComponentDistinctRowsStaySeparateAndStockCountIsNotStackMutation() throws IOException {
        var payload = new JsonArray();
        payload.add(row("fixture:opaque/first", 41, Long.MAX_VALUE));
        payload.add(row("fixture:opaque/second", 42, 2));
        var rows = StandaloneItemGrid.parse(payload);
        assertNotNull(rows);
        assertEquals(2, rows.size());
        var first = rows.get(0);
        var second = rows.get(1);
        assertEquals(first.item(), second.item());
        assertNotEquals(first.action(), second.action());
        assertNotEquals(first.original(), second.original());
        assertEquals(Long.MAX_VALUE, first.count());
        assertEquals(7, first.original().getIntOr("count", 0));
        var visual = first.displayTag();
        assertEquals("minecraft:paper", visual.getStringOr("id", ""));
        assertEquals(1, visual.getIntOr("count", 0));
        assertEquals(first.original().getCompound("components"), visual.getCompound("components"));
        assertEquals("fixture:copper_panel", first.original().getStringOr("id", ""));
        assertTrue(StandaloneItemGrid.matches(first, "Metal Panel", "COPPER building"));
        assertTrue(StandaloneItemGrid.matches(first, "Blue Panel", "blue fixture"));
        assertFalse(StandaloneItemGrid.matches(first, "Metal Panel", "missing"));
    }

    @Test
    void invalidIdentityComponentsActionBytesAndCountsFailClosed() throws IOException {
        var duplicate = new JsonArray();
        duplicate.add(row("fixture:opaque/same", 1, 2));
        duplicate.add(row("fixture:opaque/same", 2, 2));
        assertNull(StandaloneItemGrid.parse(duplicate));

        for (String field : new String[]{"item", "carrier", "model", "action", "stack", "count"}) {
            var invalid = row("fixture:opaque/one", 1, 2);
            switch (field) {
                case "item" -> invalid.addProperty(field, "fixture:different");
                case "carrier" -> invalid.addProperty(field, "fixture:fake_carrier");
                case "model" -> invalid.addProperty(field, "fixture:../bad");
                case "action" -> invalid.addProperty(field, "fixture:../other");
                case "stack" -> invalid.addProperty(field, invalid.get(field).getAsString() + "00");
                case "count" -> invalid.addProperty(field, "-1");
                default -> throw new AssertionError();
            }
            var payload = new JsonArray();
            payload.add(invalid);
            assertNull(StandaloneItemGrid.parse(payload), field);
        }

        var enormous = new JsonArray();
        for (int i = 0; i <= StandaloneItemGrid.MAX_ROWS; i++) enormous.add(new JsonObject());
        assertNull(StandaloneItemGrid.parse(enormous));
        assertTrue(StandaloneItemGrid.parse(null).isEmpty());
    }

    @Test
    void serverGridActionAllowlistIsBoundedAndOldHostsHaveNoGridActions() throws IOException {
        assertTrue(StandaloneItemGrid.authorizedActions(null).isEmpty());
        assertEquals(java.util.Set.of("fixture:opaque/row"),
                StandaloneItemGrid.authorizedActions(JsonParser.parseString("[\"fixture:opaque/row\"]")));
        assertNull(StandaloneItemGrid.authorizedActions(JsonParser.parseString("[\"fixture:opaque/row\",\"fixture:opaque/row\"]")));
        assertNull(StandaloneItemGrid.authorizedActions(JsonParser.parseString("[\"fixture:../fake\"]")));
        assertNull(StandaloneItemGrid.authorizedActions(JsonParser.parseString("[7]")));
        var payload = new JsonArray();
        payload.add(row("fixture:opaque/row", 1, 1));
        var item = StandaloneItemGrid.parse(payload).getFirst();
        var seen = new java.util.HashSet<String>();
        assertFalse(StandaloneItemGrid.admitAction(item, java.util.Set.of(), seen));
        assertTrue(seen.isEmpty());
        assertTrue(StandaloneItemGrid.admitAction(item, java.util.Set.of("fixture:opaque/row"), seen));
        assertFalse(StandaloneItemGrid.admitAction(item, java.util.Set.of("fixture:opaque/row"), seen));
    }

    @Test
    void fixedRowCoordinatesAndGesturesDoNotCarryClientQuantities() {
        assertEquals(0, StandaloneItemGrid.maxOffset(4, 3, 2));
        assertEquals(2, StandaloneItemGrid.maxOffset(11, 3, 2));
        assertEquals(4, StandaloneItemGrid.indexAt(18, 0, 3, 2, 1));
        assertEquals(8, StandaloneItemGrid.indexAt(53, 35, 3, 2, 1));
        assertEquals(-1, StandaloneItemGrid.indexAt(54, 35, 3, 2, 1));
        assertEquals(-1, StandaloneItemGrid.indexAt(Double.NaN, 0, 3, 2, 1));
        assertEquals("click-left", StandaloneItemGrid.clickGesture(0, false));
        assertEquals("click-shift-right", StandaloneItemGrid.clickGesture(1, true));
        assertNull(StandaloneItemGrid.clickGesture(2, false));
        assertEquals("wheel-up", StandaloneItemGrid.wheelGesture(50, false));
        assertEquals("wheel-shift-down", StandaloneItemGrid.wheelGesture(-0.2, true));
        assertNull(StandaloneItemGrid.wheelGesture(0, false));
        assertNull(StandaloneItemGrid.wheelGesture(Double.POSITIVE_INFINITY, false));
    }
}
