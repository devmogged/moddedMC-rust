package dev.moddedmc.companion.rig;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class DisplayMeshInventoryTest {
    private static final String FALLBACK = "demo:block/moddedmc/mesh_item/wheel";

    @Test
    void onlyAnExactVanillaFallbackOptsIntoItsMesh() {
        var root = JsonParser.parseString("""
                {"model":{"type":"minecraft:model","model":"demo:block/moddedmc/mesh_item/wheel"}}
                """).getAsJsonObject();
        assertTrue(DisplayMeshes.meshItemModel(root, FALLBACK));
        assertFalse(DisplayMeshes.meshItemModel(root, "demo:block/stone"));
        root.getAsJsonObject("model").add("tints", JsonParser.parseString("[]"));
        assertFalse(DisplayMeshes.meshItemModel(root, FALLBACK));
    }

    @Test
    void itemBoundsAreCenteredButDoNotClipOverhangingGeometry() {
        var layers = DisplayMeshes.parse(JsonParser.parseString("""
                {"version":1,"layers":[{"texture":"demo:textures/block/wheel.png","quads":[
                    [[-0.5,0,0,0,0],[1.5,0,0,1,0],[1.5,1,1,1,1],[-0.5,1,1,0,1]]
                ]}]}
                """).getAsJsonObject());
        var bounds = DisplayMeshes.itemBounds(layers);
        assertEquals(8, bounds.length);
        assertEquals(-1f, bounds[0].x());
        assertEquals(-0.5f, bounds[0].y());
        assertEquals(-0.5f, bounds[0].z());
        assertEquals(1f, bounds[7].x());
        assertEquals(0.5f, bounds[7].y());
        assertEquals(0.5f, bounds[7].z());
    }
}
