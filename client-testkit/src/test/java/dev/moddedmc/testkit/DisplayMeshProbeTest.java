package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class DisplayMeshProbeTest {
    private static JsonObject sample(String entity, int tick, double u, int light) {
        return JsonParser.parseString("""
            {"count":1,"carriers":1,"client_tick":%d,"meshes":{"%s":[
            {"texture":"test:textures/mesh.png","quads":24,"full_bright":true,"packed_light":%d,"uv":[%s,0]}]}}
            """.formatted(tick, entity, light, Double.toString(u))).getAsJsonObject();
    }

    @Test void checksActualLayersAndRejectsFallbackAndWrongLight() {
        var expected = JsonParser.parseString("""
            [{"texture":"test:textures/mesh.png","quads":24,"full_bright":true}]
            """).getAsJsonArray();
        assertTrue(Testkit.meshMatches(sample("a", 1, 0, 0xF000F0), 1, expected));
        assertFalse(Testkit.meshMatches(sample("a", 1, 0, 0), 1, expected));
        var fallback = JsonParser.parseString(
            "{\"count\":0,\"carriers\":1,\"meshes\":{}}").getAsJsonObject();
        assertFalse(Testkit.meshMatches(fallback, 1, expected));
        assertFalse(Testkit.meshMatches(fallback, 0, null));
        assertTrue(Testkit.meshMatches(fallback, 0, 1, null));
        assertFalse(Testkit.meshMatches(fallback, 0, 2, null));
        fallback.addProperty("carriers", 0);
        assertTrue(Testkit.meshMatches(fallback, 0, null));
    }

    @Test void requiresChangingUvOnSameLayerEntityAndDifferentClientTick() {
        var before = sample("a", 10, 0, 0xF000F0);
        assertFalse(DisplayMeshProbe.uvChanged(before, sample("a", 10, 0.2, 0xF000F0)));
        assertFalse(DisplayMeshProbe.uvChanged(before, sample("a", 11, 0, 0xF000F0)));
        assertFalse(DisplayMeshProbe.uvChanged(before, sample("b", 11, 0.2, 0xF000F0)));
        assertTrue(DisplayMeshProbe.uvChanged(before, sample("a", 11, 0.2, 0xF000F0)));
    }

    @Test void distinguishesLocalLightingFromFullBrightLayers() {
        var frame = JsonParser.parseString("""
            {"meshes":{"a":[{"full_bright":false,"packed_light":15728640}],
            "b":[{"full_bright":true,"packed_light":15728880}]}}
            """).getAsJsonObject();
        assertFalse(DisplayMeshProbe.varyingLight(frame));
        frame.getAsJsonObject("meshes").getAsJsonArray("b").get(0).getAsJsonObject()
            .addProperty("full_bright", false);
        assertTrue(DisplayMeshProbe.varyingLight(frame));
    }
}
