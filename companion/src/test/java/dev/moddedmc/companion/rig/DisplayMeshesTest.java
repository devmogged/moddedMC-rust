package dev.moddedmc.companion.rig;

import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class DisplayMeshesTest {
    private static final String QUAD = "[[0,0,0,0,0],[1,0,0,1,0],[1,1,0,0.75,1],[0,1,0,0,1]]";

    private static String mesh(String texture, String quad) {
        return """
                {"version":1,"layers":[{"texture":"%s","full_bright":true,"quads":[%s]}]}
                """.formatted(texture, quad);
    }

    @Test
    void preservesUvAndComputesNormal() {
        var layer = DisplayMeshes.parse(JsonParser.parseString(mesh("example:textures/cage.png", QUAD))
                .getAsJsonObject()).getFirst();
        assertTrue(layer.fullBright());
        assertEquals(DisplayMeshes.Blend.CUTOUT, layer.blend());
        assertNull(layer.rotation());
        assertNull(layer.scroll());
        var quad = layer.quads().getFirst();
        assertEquals(0.75f, quad.vertices().get(2).u());
        assertEquals(1f, quad.nz());
    }

    @Test
    void samplesLocalRotationAndScrollingAtFractionalTicks() {
        var json = JsonParser.parseString(mesh("example:textures/cage.png", QUAD)).getAsJsonObject();
        var descriptor = json.getAsJsonArray("layers").get(0).getAsJsonObject();
        descriptor.add("rotation", JsonParser.parseString(
                "{\"axis\":\"y\",\"pivot\":[0.5,0,0.5],\"degrees_per_tick\":-12}"));
        descriptor.add("uv_scroll", JsonParser.parseString("[0.125,-0.25]"));
        var layer = DisplayMeshes.parse(json).getFirst();
        assertEquals(0.5f, layer.rotation().x());
        assertEquals(-30f, layer.rotation().angle(32.5));
        assertEquals(0.0625f, layer.scroll().offsetU(8.5));
        assertEquals(0.875f, layer.scroll().offsetV(8.5));
        descriptor.add("uv_scroll", JsonParser.parseString("[2,0]"));
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(json));
        descriptor.remove("uv_scroll");
        descriptor.add("rotation", JsonParser.parseString(
                "{\"axis\":\"w\",\"pivot\":[0,0,0],\"degrees_per_tick\":1}"));
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(json));
    }

    @Test
    void acceptsExplicitBlendModesAndRejectsUnknownModes() {
        var json = JsonParser.parseString(mesh("example:textures/cage.png", QUAD)).getAsJsonObject();
        var descriptor = json.getAsJsonArray("layers").get(0).getAsJsonObject();
        for (var blend : DisplayMeshes.Blend.values()) {
            descriptor.addProperty("blend", blend.id());
            assertEquals(blend, DisplayMeshes.parse(json).getFirst().blend());
        }
        descriptor.addProperty("blend", "unknown");
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(json));
    }

    @Test
    void rejectsInvalidTexturesAndGeometry() {
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(JsonParser.parseString(
                mesh("example:textures/../cage.png", QUAD)).getAsJsonObject()));
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(JsonParser.parseString(
                mesh("example:textures/cage.png", "[[0,0,0,0,0],[0,0,0,0,0],[0,0,0,0,0],[0,0,0,0,0]]"))
                .getAsJsonObject()));
        assertThrows(IllegalArgumentException.class, () -> DisplayMeshes.parse(JsonParser.parseString(
                mesh("example:textures/cage.png", QUAD.replace("0.75", "1e100"))).getAsJsonObject()));
    }
}
