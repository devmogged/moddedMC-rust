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
        var quad = layer.quads().getFirst();
        assertEquals(0.75f, quad.vertices().get(2).u());
        assertEquals(1f, quad.nz());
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
